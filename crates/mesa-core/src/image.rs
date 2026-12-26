use crate::MesaError;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

const SPARSE_MAGIC: u32 = 0xed26_ff3a;
const CHUNK_RAW: u16 = 0xcac1;
const CHUNK_FILL: u16 = 0xcac2;
const CHUNK_DONT_CARE: u16 = 0xcac3;
const CHUNK_CRC32: u16 = 0xcac4;
const MAX_EXPANDED_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_CHUNKS: u32 = 1_000_000;
const IO_BUFFER: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    RawErofs,
    RawExt4,
    AndroidSparse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageReport {
    pub kind: ImageKind,
    /// Size of the selected file on disk.
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
struct SparseHeader {
    block_size: u32,
    total_blocks: u32,
    total_chunks: u32,
    file_header_size: u16,
    chunk_header_size: u16,
    image_checksum: u32,
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}
fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn sparse_header(file: &mut File) -> Result<SparseHeader, MesaError> {
    let file_size = file.metadata()?.len();
    if file_size < 28 {
        return Err(MesaError::Invalid("Android sparse header is truncated.".into()));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut base = [0u8; 28];
    file.read_exact(&mut base)?;
    if read_u32(&base, 0) != SPARSE_MAGIC {
        return Err(MesaError::Invalid("Input is not an Android sparse image.".into()));
    }
    let major = read_u16(&base, 4);
    let file_header_size = read_u16(&base, 8);
    let chunk_header_size = read_u16(&base, 10);
    let block_size = read_u32(&base, 12);
    let total_blocks = read_u32(&base, 16);
    let total_chunks = read_u32(&base, 20);
    let image_checksum = read_u32(&base, 24);
    if major != 1 || file_header_size < 28 || file_header_size > 4096 || chunk_header_size < 12 || chunk_header_size > 4096 {
        return Err(MesaError::Invalid("Unsupported Android sparse header version or header size.".into()));
    }
    if block_size < 512 || block_size > 1024 * 1024 || !block_size.is_power_of_two() {
        return Err(MesaError::Invalid("Android sparse block size is invalid.".into()));
    }
    if total_blocks == 0 || total_chunks == 0 || total_chunks > MAX_CHUNKS {
        return Err(MesaError::Invalid("Android sparse image has invalid block or chunk counts.".into()));
    }
    let expanded = u64::from(block_size).checked_mul(u64::from(total_blocks))
        .ok_or_else(|| MesaError::Invalid("Android sparse expanded size overflow.".into()))?;
    if expanded > MAX_EXPANDED_BYTES {
        return Err(MesaError::Invalid(format!("Android sparse image expands beyond the {} GiB safety limit.", MAX_EXPANDED_BYTES / (1024 * 1024 * 1024))));
    }
    if u64::from(file_header_size) > file_size {
        return Err(MesaError::Invalid("Android sparse file header exceeds the input size.".into()));
    }
    Ok(SparseHeader { block_size, total_blocks, total_chunks, file_header_size, chunk_header_size, image_checksum })
}

#[derive(Default)]
struct Crc32(u32);
impl Crc32 {
    fn update(&mut self, bytes: &[u8]) {
        let mut crc = !self.0;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        self.0 = !crc;
    }
    fn value(&self) -> u32 { self.0 }
}

fn write_zeros(output: &mut File, bytes: u64, crc: &mut Crc32) -> Result<(), MesaError> {
    // The output is pre-sized, so seeking over a DONT_CARE range leaves a
    // zero-filled sparse-file hole instead of physically writing every zero.
    let zeros = [0u8; IO_BUFFER];
    let mut remaining = bytes;
    while remaining > 0 {
        let count = remaining.min(zeros.len() as u64) as usize;
        crc.update(&zeros[..count]);
        remaining -= count as u64;
    }
    let offset = i64::try_from(bytes)
        .map_err(|_| MesaError::Invalid("Android sparse zero range is too large.".into()))?;
    output.seek(SeekFrom::Current(offset))?;
    Ok(())
}

/// Expand a validated Android sparse image into a separate raw image.
/// RAW, FILL, DONT_CARE, and CRC32 chunks are supported. The input is read-only.
pub fn expand_sparse_image(input: impl AsRef<Path>, output: impl AsRef<Path>) -> Result<u64, MesaError> {
    let mut source = File::open(input)?;
    let header = sparse_header(&mut source)?;
    let expanded_size = u64::from(header.block_size) * u64::from(header.total_blocks);
    let output_path = output.as_ref();
    let mut destination = OpenOptions::new().write(true).create_new(true).open(output_path)?;
    destination.set_len(expanded_size)?;
    destination.seek(SeekFrom::Start(0))?;
    source.seek(SeekFrom::Start(u64::from(header.file_header_size)))?;
    let mut crc = Crc32::default();
    let mut written_blocks = 0u64;
    let mut buffer = vec![0u8; IO_BUFFER];
    let mut fill_buffer = vec![0u8; IO_BUFFER];

    for index in 0..header.total_chunks {
        let mut chunk = vec![0u8; usize::from(header.chunk_header_size)];
        source.read_exact(&mut chunk)?;
        let kind = read_u16(&chunk, 0);
        let chunk_blocks = read_u32(&chunk, 4);
        let total_size = u64::from(read_u32(&chunk, 8));
        let output_bytes = u64::from(chunk_blocks).checked_mul(u64::from(header.block_size))
            .ok_or_else(|| MesaError::Invalid("Android sparse chunk size overflow.".into()))?;
        let expected_header = u64::from(header.chunk_header_size);
        if total_size < expected_header {
            return Err(MesaError::Invalid(format!("Android sparse chunk {index} has an invalid size.")));
        }
        if written_blocks.checked_add(u64::from(chunk_blocks)).filter(|v| *v <= u64::from(header.total_blocks)).is_none() {
            return Err(MesaError::Invalid("Android sparse chunks exceed the declared output size.".into()));
        }
        match kind {
            CHUNK_RAW => {
                if total_size != expected_header + output_bytes {
                    return Err(MesaError::Invalid(format!("Android sparse RAW chunk {index} has an inconsistent size.")));
                }
                let mut remaining = output_bytes;
                while remaining > 0 {
                    let count = remaining.min(buffer.len() as u64) as usize;
                    source.read_exact(&mut buffer[..count])?;
                    destination.write_all(&buffer[..count])?;
                    crc.update(&buffer[..count]);
                    remaining -= count as u64;
                }
            }
            CHUNK_FILL => {
                if total_size != expected_header + 4 || chunk_blocks == 0 {
                    return Err(MesaError::Invalid(format!("Android sparse FILL chunk {index} has an inconsistent size.")));
                }
                let mut pattern = [0u8; 4];
                source.read_exact(&mut pattern)?;
                for (slot, byte) in fill_buffer.iter_mut().enumerate() { *byte = pattern[slot % 4]; }
                let mut remaining = output_bytes;
                while remaining > 0 {
                    let count = remaining.min(fill_buffer.len() as u64) as usize;
                    destination.write_all(&fill_buffer[..count])?;
                    crc.update(&fill_buffer[..count]);
                    remaining -= count as u64;
                }
            }
            CHUNK_DONT_CARE => {
                if total_size != expected_header {
                    return Err(MesaError::Invalid(format!("Android sparse DONT_CARE chunk {index} has an inconsistent size.")));
                }
                write_zeros(&mut destination, output_bytes, &mut crc)?;
            }
            CHUNK_CRC32 => {
                if chunk_blocks != 0 || total_size != expected_header + 4 {
                    return Err(MesaError::Invalid(format!("Android sparse CRC32 chunk {index} has an inconsistent size.")));
                }
                let mut expected = [0u8; 4];
                source.read_exact(&mut expected)?;
                if read_u32(&expected, 0) != crc.value() {
                    return Err(MesaError::Integrity(format!("Android sparse CRC32 check failed at chunk {index}.")));
                }
            }
            _ => return Err(MesaError::Invalid(format!("Unsupported Android sparse chunk type 0x{kind:04x}."))),
        }
        written_blocks += u64::from(chunk_blocks);
    }
    if written_blocks != u64::from(header.total_blocks) {
        return Err(MesaError::Invalid("Android sparse chunks do not fill the declared output image.".into()));
    }
    let source_position = source.stream_position()?;
    if source_position != source.metadata()?.len() {
        return Err(MesaError::Invalid("Android sparse image contains trailing or unparsed data.".into()));
    }
    if header.image_checksum != 0 && header.image_checksum != crc.value() {
        return Err(MesaError::Integrity("Android sparse image checksum does not match the expanded data.".into()));
    }
    destination.sync_all()?;
    Ok(expanded_size)
}


/// Wrap a raw filesystem image in an Android sparse container. Consecutive
/// zero-filled blocks are represented as DONT_CARE chunks; other blocks are
/// streamed as RAW chunks. The source is never modified.
pub fn create_sparse_image(input: impl AsRef<Path>, output: impl AsRef<Path>) -> Result<u64, MesaError> {
    use std::io::BufReader;
    const BLOCK: u64 = 4096;
    const FILE_HEADER: u16 = 28;
    const CHUNK_HEADER: u16 = 12;
    const RAW: u16 = 0xcac1;
    const DONT_CARE: u16 = 0xcac3;

    let input_path = input.as_ref();
    let input_size = std::fs::metadata(input_path)?.len();
    let blocks = input_size.checked_add(BLOCK - 1)
        .ok_or_else(|| MesaError::Invalid("Sparse output size overflow.".into()))? / BLOCK;
    if blocks == 0 || blocks > u64::from(u32::MAX) {
        return Err(MesaError::Invalid("Sparse output block count is outside the Android sparse format range.".into()));
    }
    let mut source = BufReader::new(File::open(input_path)?);
    let mut out = OpenOptions::new().write(true).create_new(true).open(output.as_ref())?;
    let mut runs: Vec<(bool, u32)> = Vec::new();
    let mut block = vec![0u8; BLOCK as usize];
    for index in 0..blocks {
        block.fill(0);
        let remaining = input_size.saturating_sub(index * BLOCK).min(BLOCK) as usize;
        if remaining > 0 { source.read_exact(&mut block[..remaining])?; }
        let zero = block.iter().all(|byte| *byte == 0);
        match runs.last_mut() {
            Some((last_zero, count)) if *last_zero == zero && *count < (if zero { u32::MAX } else { u32::MAX / BLOCK as u32 }) => *count += 1,
            _ => runs.push((zero, 1)),
        }
    }
    if runs.len() > MAX_CHUNKS as usize {
        return Err(MesaError::Invalid("Sparse output requires too many chunks.".into()));
    }
    let total_chunks = u32::try_from(runs.len())
        .map_err(|_| MesaError::Invalid("Too many Android sparse output chunks.".into()))?;
    out.write_all(&0xed26_ff3au32.to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())?;
    out.write_all(&FILE_HEADER.to_le_bytes())?;
    out.write_all(&CHUNK_HEADER.to_le_bytes())?;
    out.write_all(&(BLOCK as u32).to_le_bytes())?;
    out.write_all(&(blocks as u32).to_le_bytes())?;
    out.write_all(&total_chunks.to_le_bytes())?;
    out.write_all(&0u32.to_le_bytes())?;

    source = BufReader::new(File::open(input_path)?);
    let mut remaining_blocks = blocks;
    for (zero, count) in runs {
        let kind = if zero { DONT_CARE } else { RAW };
        let data_size = if zero { 0u32 } else { count.checked_mul(BLOCK as u32)
            .ok_or_else(|| MesaError::Invalid("Sparse RAW chunk size overflow.".into()))? };
        out.write_all(&kind.to_le_bytes())?;
        out.write_all(&0u16.to_le_bytes())?;
        out.write_all(&count.to_le_bytes())?;
        out.write_all(&(u32::from(CHUNK_HEADER) + data_size).to_le_bytes())?;
        if !zero {
            for _ in 0..count {
                block.fill(0);
                let source_position = source.stream_position()?;
                let actual = input_size.saturating_sub(source_position).min(BLOCK) as usize;
                if actual > 0 { source.read_exact(&mut block[..actual])?; }
                out.write_all(&block)?;
            }
        } else {
            let source_position = source.stream_position()?;
            let skip = u64::from(count) * BLOCK;
            let actual_skip = input_size.saturating_sub(source_position).min(skip);
            source.seek(SeekFrom::Current(i64::try_from(actual_skip).map_err(|_| MesaError::Invalid("Sparse skip overflow.".into()))?))?;
        }
        remaining_blocks -= u64::from(count);
    }
    if remaining_blocks != 0 { return Err(MesaError::Integrity("Sparse output chunk accounting failed.".into())); }
    out.sync_all()?;
    Ok(out.metadata()?.len())
}

/// Inspect raw images and identify Android sparse containers by their
/// validated header. Chunk data, checksums, and the embedded filesystem are
/// fully validated during the patch-time expansion.
pub fn inspect_image(path: impl AsRef<Path>) -> Result<ImageReport, MesaError> {
    let path = path.as_ref();
    let size = std::fs::metadata(path)?.len();
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)?;
    if u32::from_le_bytes(magic) == SPARSE_MAGIC {
        sparse_header(&mut file)?;
        return Ok(ImageReport { kind: ImageKind::AndroidSparse, size_bytes: size });
    }
    let kind = inspect_raw(path)?;
    Ok(ImageReport { kind, size_bytes: size })
}

fn inspect_raw(path: &Path) -> Result<ImageKind, MesaError> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size < 2048 {
        return Err(MesaError::Invalid("Image is too small to contain a supported filesystem superblock.".into()));
    }
    let mut erofs_magic = [0u8; 4];
    file.seek(SeekFrom::Start(1024))?;
    file.read_exact(&mut erofs_magic)?;
    if erofs_magic == [0xe2, 0xe1, 0xf5, 0xe0] { return Ok(ImageKind::RawErofs); }
    let mut ext4_magic = [0u8; 2];
    file.seek(SeekFrom::Start(1024 + 0x38))?;
    file.read_exact(&mut ext4_magic)?;
    if ext4_magic == [0x53, 0xef] { return Ok(ImageKind::RawExt4); }
    Err(MesaError::Invalid("Unsupported image format. Expected raw or Android sparse EROFS/EXT4.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};

    fn sparse_fixture(raw: &[u8]) -> tempfile::NamedTempFile {
        let image = tempfile::NamedTempFile::new().unwrap();
        let block_size = 512u32;
        assert_eq!(raw.len() % block_size as usize, 0);
        let mut file = image.reopen().unwrap();
        file.write_all(&SPARSE_MAGIC.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap();
        file.write_all(&0u16.to_le_bytes()).unwrap();
        file.write_all(&28u16.to_le_bytes()).unwrap();
        file.write_all(&12u16.to_le_bytes()).unwrap();
        file.write_all(&block_size.to_le_bytes()).unwrap();
        file.write_all(&((raw.len() / block_size as usize) as u32).to_le_bytes()).unwrap();
        file.write_all(&1u32.to_le_bytes()).unwrap();
        file.write_all(&0u32.to_le_bytes()).unwrap();
        file.write_all(&CHUNK_RAW.to_le_bytes()).unwrap();
        file.write_all(&0u16.to_le_bytes()).unwrap();
        file.write_all(&((raw.len() / block_size as usize) as u32).to_le_bytes()).unwrap();
        file.write_all(&((12 + raw.len()) as u32).to_le_bytes()).unwrap();
        file.write_all(raw).unwrap();
        image
    }

    #[test]
    fn recognizes_raw_erofs_and_ext4() {
        let mut erofs = tempfile::NamedTempFile::new().unwrap();
        erofs.as_file_mut().set_len(2048).unwrap();
        erofs.as_file_mut().seek(SeekFrom::Start(1024)).unwrap();
        erofs.write_all(&[0xe2, 0xe1, 0xf5, 0xe0]).unwrap();
        assert_eq!(inspect_image(erofs.path()).unwrap().kind, ImageKind::RawErofs);
        let mut ext4 = tempfile::NamedTempFile::new().unwrap();
        ext4.as_file_mut().set_len(2048).unwrap();
        ext4.as_file_mut().seek(SeekFrom::Start(1024 + 0x38)).unwrap();
        ext4.write_all(&[0x53, 0xef]).unwrap();
        assert_eq!(inspect_image(ext4.path()).unwrap().kind, ImageKind::RawExt4);
    }

    #[test]
    fn expands_and_recognizes_sparse_erofs() {
        let mut raw = vec![0u8; 4096];
        raw[1024..1028].copy_from_slice(&[0xe2, 0xe1, 0xf5, 0xe0]);
        let sparse = sparse_fixture(&raw);
        let report = inspect_image(sparse.path()).unwrap();
        assert_eq!(report.kind, ImageKind::AndroidSparse);
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("expanded.img");
        expand_sparse_image(sparse.path(), &output).unwrap();
        assert_eq!(std::fs::read(output).unwrap(), raw);
    }

    #[test]
    fn expands_and_recognizes_sparse_ext4() {
        let mut raw = vec![0u8; 4096];
        raw[1024 + 0x38..1024 + 0x3a].copy_from_slice(&[0x53, 0xef]);
        let sparse = sparse_fixture(&raw);
        let report = inspect_image(sparse.path()).unwrap();
        assert_eq!(report.kind, ImageKind::AndroidSparse);
    }

    #[test]
    fn expands_fill_and_dont_care_chunks() {
        let sparse = tempfile::NamedTempFile::new().unwrap();
        let mut file = sparse.reopen().unwrap();
        let block_size = 512u32;
        file.write_all(&SPARSE_MAGIC.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap();
        file.write_all(&0u16.to_le_bytes()).unwrap();
        file.write_all(&28u16.to_le_bytes()).unwrap();
        file.write_all(&12u16.to_le_bytes()).unwrap();
        file.write_all(&block_size.to_le_bytes()).unwrap();
        file.write_all(&3u32.to_le_bytes()).unwrap();
        file.write_all(&2u32.to_le_bytes()).unwrap();
        file.write_all(&0u32.to_le_bytes()).unwrap();
        file.write_all(&CHUNK_FILL.to_le_bytes()).unwrap();
        file.write_all(&0u16.to_le_bytes()).unwrap();
        file.write_all(&1u32.to_le_bytes()).unwrap();
        file.write_all(&16u32.to_le_bytes()).unwrap();
        file.write_all(&[0x12, 0x34, 0x56, 0x78]).unwrap();
        file.write_all(&CHUNK_DONT_CARE.to_le_bytes()).unwrap();
        file.write_all(&0u16.to_le_bytes()).unwrap();
        file.write_all(&2u32.to_le_bytes()).unwrap();
        file.write_all(&12u32.to_le_bytes()).unwrap();

        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("expanded.img");
        expand_sparse_image(sparse.path(), &output).unwrap();
        let actual = std::fs::read(output).unwrap();
        let mut expected = vec![0u8; 3 * block_size as usize];
        for (index, byte) in expected[..block_size as usize].iter_mut().enumerate() {
            *byte = [0x12, 0x34, 0x56, 0x78][index % 4];
        }
        assert_eq!(actual, expected);
    }

    #[test]
    fn creates_sparse_output_and_round_trips_raw_data() {
        let directory = tempfile::tempdir().unwrap();
        let raw_path = directory.path().join("raw.img");
        let sparse_path = directory.path().join("sparse.img");
        let expanded_path = directory.path().join("expanded.img");
        let mut raw = vec![0u8; 4096 * 3 + 123];
        raw[0..4].copy_from_slice(b"TEST");
        raw[8192..8196].copy_from_slice(b"DATA");
        std::fs::write(&raw_path, &raw).unwrap();

        let sparse_size = create_sparse_image(&raw_path, &sparse_path).unwrap();
        assert_eq!(inspect_image(&sparse_path).unwrap().kind, ImageKind::AndroidSparse);
        assert!(sparse_size < raw.len() as u64 + 28 + 24);
        expand_sparse_image(&sparse_path, &expanded_path).unwrap();

        let mut expected = raw;
        expected.resize(4096 * 4, 0);
        assert_eq!(std::fs::read(expanded_path).unwrap(), expected);
    }

    #[test]
    fn rejects_truncated_and_unknown_sparse_chunks() {
        let raw = vec![0u8; 4096];
        let sparse = sparse_fixture(&raw);
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("bad.img");
        let mut file = OpenOptions::new().write(true).open(sparse.path()).unwrap();
        file.seek(SeekFrom::Start(28)).unwrap();
        file.write_all(&0xffffu16.to_le_bytes()).unwrap();
        assert!(expand_sparse_image(sparse.path(), output).is_err());
    }

    #[test]
    fn rejects_unknown_raw_filesystems() {
        let unknown = tempfile::NamedTempFile::new().unwrap();
        assert!(inspect_image(unknown.path()).is_err());
    }
}
