use crate::MesaError;
use std::{fs::File, io::{Read, Seek, SeekFrom}, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    RawErofs,
    RawExt4,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageReport {
    pub kind: ImageKind,
    pub size_bytes: u64,
}

/// Inspect raw filesystem images by their on-disk superblock signatures.
/// Android sparse containers and unknown formats are intentionally rejected.
pub fn inspect_image(path: impl AsRef<Path>) -> Result<ImageReport, MesaError> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size < 2048 {
        return Err(MesaError::Invalid(
            "Image is too small to contain a supported filesystem superblock.".into(),
        ));
    }

    // EROFS superblock magic is at byte 1024. EXT4 magic is at byte
    // 1024 + 0x38. These signatures identify candidates; the filesystem-
    // specific inspectors still perform full structural validation.
    let mut erofs_magic = [0u8; 4];
    file.seek(SeekFrom::Start(1024))?;
    file.read_exact(&mut erofs_magic)?;
    if erofs_magic == [0xe2, 0xe1, 0xf5, 0xe0] {
        return Ok(ImageReport { kind: ImageKind::RawErofs, size_bytes: size });
    }

    let mut ext4_magic = [0u8; 2];
    file.seek(SeekFrom::Start(1024 + 0x38))?;
    file.read_exact(&mut ext4_magic)?;
    if ext4_magic == [0x53, 0xef] {
        return Ok(ImageReport { kind: ImageKind::RawExt4, size_bytes: size });
    }

    Err(MesaError::Invalid(
        "Unsupported image format. Only raw EROFS and raw EXT4 images are recognized; Android sparse images are not accepted.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn accepts_raw_erofs_superblock() {
        let mut image = tempfile::NamedTempFile::new().unwrap();
        image.as_file_mut().set_len(2048).unwrap();
        image.as_file_mut().seek(SeekFrom::Start(1024)).unwrap();
        image.write_all(&[0xe2, 0xe1, 0xf5, 0xe0]).unwrap();

        let report = inspect_image(image.path()).unwrap();
        assert_eq!(report.kind, ImageKind::RawErofs);
        assert_eq!(report.size_bytes, 2048);
    }

    #[test]
    fn recognizes_raw_ext4_superblock_signature() {
        let mut image = tempfile::NamedTempFile::new().unwrap();
        image.as_file_mut().set_len(2048).unwrap();
        image.as_file_mut().seek(SeekFrom::Start(1024 + 0x38)).unwrap();
        image.write_all(&[0x53, 0xef]).unwrap();

        let report = inspect_image(image.path()).unwrap();
        assert_eq!(report.kind, ImageKind::RawExt4);
    }

    #[test]
    fn rejects_non_erofs_ext4_and_sparse_inputs() {
        let mut sparse = tempfile::NamedTempFile::new().unwrap();
        sparse.as_file_mut().set_len(2048).unwrap();
        sparse.write_all(&[0x3a, 0xff, 0x26, 0xed]).unwrap();
        assert!(inspect_image(sparse.path()).is_err());

        let mut unknown = tempfile::NamedTempFile::new().unwrap();
        unknown.as_file_mut().set_len(2048).unwrap();
        assert!(inspect_image(unknown.path()).is_err());
    }
}
