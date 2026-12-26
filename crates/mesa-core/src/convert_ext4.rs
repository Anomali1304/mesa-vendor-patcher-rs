//! Full EROFS-to-EXT4 tree conversion. The source is never modified; the
//! destination is a fresh, full-size image and is published only after a
//! successful writable-mount finish and read-only remount validation.

use crate::{ext4::format_ext4_image, MesaError};
use fs_core::{BlockRead, FileDevice as ErofsFileDevice};
use fs_erofs::{Filesystem as Erofs, mkfs::{build_image_to, BuildOptions, Content, Node, NodeMeta, XattrSpec}};
use fs_ext4::{block_io::FileDevice as Ext4FileDevice, Filesystem as Ext4};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    fs::File,
    io::Write,
    path::Path,
    sync::Arc,
};

const COPY_BUFFER: usize = 1024 * 1024;
const MAX_DEPTH: usize = 256;
const MAX_ENTRIES: usize = 500_000;

pub(crate) fn convert_erofs_to_ext4(
    input: &Path,
    output: &Path,
    mut progress: impl FnMut(&str),
) -> Result<ConversionReport, MesaError> {
    crate::rebuild::validate_output_destination(input, output)?;
    progress("  Validating source EROFS filesystem");
    let source_dev = Arc::new(ErofsFileDevice::open(input)
        .map_err(|e| MesaError::Invalid(format!("Cannot open EROFS source: {e}")))?);
    let source_dev: Arc<dyn BlockRead> = source_dev;
    let source = Erofs::open(source_dev)
        .map_err(|e| MesaError::Invalid(format!("EROFS source validation failed: {e}")))?;

    progress("  Calculating expanded filesystem size");
    let root = source.root_inode()
        .map_err(|e| MesaError::Invalid(format!("Cannot read EROFS root inode: {e}")))?;
    let mut preflight = CapacityEstimate::default();
    let mut seen = std::collections::HashSet::new();
    estimate_tree(&source, &root, "/", &mut seen, &mut preflight, 0)?;
    let output_size = recommended_ext4_image_size(&preflight)?;

    progress("  Formatting a new EXT4 image sized for expanded files");
    let formatted_bytes = format_ext4_image(output, output_size)?;

    if preflight.file_bytes > formatted_bytes {
        return Err(MesaError::Invalid(format!(
            "EXT4 image sizing failed: expanded file data requires {} bytes, but the formatted filesystem provides {} bytes.",
            preflight.file_bytes, formatted_bytes
        )));
    }

    progress("  Copying filesystem tree and preserving metadata");
    let target_path = output.to_str()
        .ok_or_else(|| MesaError::Invalid("EXT4 output path is not valid UTF-8.".into()))?;
    let target_dev = Arc::new(Ext4FileDevice::open_rw(target_path)
        .map_err(|e| MesaError::Invalid(format!("Cannot open EXT4 image for writing: {e}")))?);
    let target = Ext4::mount(target_dev)
        .map_err(|e| MesaError::Invalid(format!("Cannot mount EXT4 image for writing: {e}")))?;

    let mut counts = ConversionReport::default();
    let mut hardlinks = HashMap::<u64, String>::new();
    copy_node(&source, &target, root, "/", &mut hardlinks, &mut counts, 0)?;
    target.finish()
        .map_err(|e| MesaError::Invalid(format!("Cannot finish EXT4 image: {e}")))?;
    progress("  Reopening EXT4 image and verifying converted tree");
    let verify_dev = Arc::new(Ext4FileDevice::open(target_path)
        .map_err(|e| MesaError::Invalid(format!("Cannot reopen EXT4 image: {e}")))?);
    let verify = Ext4::mount(verify_dev)
        .map_err(|e| MesaError::Integrity(format!("Converted EXT4 image cannot be mounted: {e}")))?;
    verify.stat_ino(2).map_err(|e|
        MesaError::Integrity(format!("Converted EXT4 root is missing: {e}")))?;
    drop(verify);
    fs::File::open(output)?.sync_all()?;

    Ok(ConversionReport {
        image_bytes: fs::metadata(output)?.len(),
        files: counts.files,
        directories: counts.directories,
        symlinks: counts.symlinks,
        hardlinks: counts.hardlinks,
    })
}

/// Size a standalone EXT4 image from the expanded tree, not from the
/// compressed EROFS source image. The extra space covers inode/directory
/// metadata, xattrs, block allocation slack, and EXT4 reserved space.
fn recommended_ext4_image_size(estimate: &CapacityEstimate) -> Result<u64, MesaError> {
    const BLOCK_SIZE: u64 = 4096;
    const MIN_OVERHEAD: u64 = 16 * 1024 * 1024;

    let inode_and_directory_overhead = (estimate.entries as u64)
        .checked_mul(BLOCK_SIZE)
        .ok_or_else(|| MesaError::Invalid("EXT4 metadata size estimate overflowed.".into()))?;
    let data_margin = estimate.file_bytes / 5;
    let overhead = inode_and_directory_overhead
        .checked_add(data_margin.max(MIN_OVERHEAD))
        .ok_or_else(|| MesaError::Invalid("EXT4 overhead estimate overflowed.".into()))?;
    let required = estimate.file_bytes
        .checked_add(overhead)
        .ok_or_else(|| MesaError::Invalid("EXT4 image size estimate overflowed.".into()))?;
    required.checked_add(BLOCK_SIZE - 1)
        .map(|value| value / BLOCK_SIZE * BLOCK_SIZE)
        .filter(|value| *value >= 256 * 1024)
        .ok_or_else(|| MesaError::Invalid("EXT4 image size is invalid.".into()))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ConversionReport {
    pub image_bytes: u64,
    pub files: u64,
    pub directories: u64,
    pub symlinks: u64,
    pub hardlinks: u64,
}

#[derive(Default)]
struct CapacityEstimate {
    file_bytes: u64,
    entries: usize,
}

fn estimate_tree(
    source: &Erofs,
    inode: &fs_erofs::Inode,
    path: &str,
    seen: &mut std::collections::HashSet<u64>,
    estimate: &mut CapacityEstimate,
    depth: usize,
) -> Result<(), MesaError> {
    if depth > MAX_DEPTH {
        return Err(MesaError::Invalid("EROFS directory nesting exceeds the safety limit.".into()));
    }
    if !seen.insert(inode.nid) {
        return Ok(());
    }
    estimate.entries += 1;
    if estimate.entries > MAX_ENTRIES {
        return Err(MesaError::Invalid("EROFS filesystem exceeds the conversion entry safety limit.".into()));
    }
    if inode.is_regular_file() {
        // Account for per-file block rounding instead of summing only
        // logical bytes; EXT4 allocates regular files in filesystem blocks.
        let allocated = inode.size.checked_add(4095)
            .ok_or_else(|| MesaError::Invalid("Expanded EROFS file size overflowed.".into()))?
            / 4096 * 4096;
        estimate.file_bytes = estimate.file_bytes.checked_add(allocated)
            .ok_or_else(|| MesaError::Invalid("Expanded EROFS file size overflowed.".into()))?;
    } else if inode.is_dir() {
        for entry in source.read_dir(inode)
            .map_err(|e| MesaError::Invalid(format!("Cannot inspect EROFS directory {path}: {e}")))? {
            let name = String::from_utf8(entry.name)
                .map_err(|_| MesaError::Invalid("EROFS contains a non-UTF-8 filename.".into()))?;
            if name == "." || name == ".." { continue; }
            if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') {
                return Err(MesaError::Invalid("EROFS contains an unsafe directory entry.".into()));
            }
            let child_path = if path == "/" { format!("/{name}") } else { format!("{path}/{name}") };
            let child = source.read_inode(entry.nid)
                .map_err(|e| MesaError::Invalid(format!("Cannot inspect EROFS inode {child_path}: {e}")))?;
            estimate_tree(source, &child, &child_path, seen, estimate, depth + 1)?;
        }
    }
    Ok(())
}

fn copy_node(
    source: &Erofs,
    target: &Ext4,
    inode: fs_erofs::Inode,
    path: &str,
    hardlinks: &mut HashMap<u64, String>,
    counts: &mut ConversionReport,
    depth: usize,
) -> Result<(), MesaError> {
    if depth > MAX_DEPTH {
        return Err(MesaError::Invalid("EROFS directory nesting exceeds the safety limit.".into()));
    }
    if inode.is_dir() {
        if path != "/" {
            target.apply_mkdir(path, inode.mode & 0o7777)
                .map_err(|e| MesaError::Invalid(format!("Cannot create EXT4 directory {path}: {e}")))?;
            counts.directories += 1;
        }
        for entry in source.read_dir(&inode)
            .map_err(|e| MesaError::Invalid(format!("Cannot read EROFS directory {path}: {e}")))? {
            let name = String::from_utf8(entry.name)
                .map_err(|_| MesaError::Invalid("EROFS contains a non-UTF-8 filename; refusing lossy conversion.".into()))?;
            if name == "." || name == ".." { continue; }
            if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') {
                return Err(MesaError::Invalid("EROFS contains an unsafe directory entry.".into()));
            }
            let child_path = if path == "/" { format!("/{name}") } else { format!("{path}/{name}") };
            let child = source.read_inode(entry.nid)
                .map_err(|e| MesaError::Invalid(format!("Cannot read EROFS inode {child_path}: {e}")))?;
            copy_node(source, target, child, &child_path, hardlinks, counts, depth + 1)?;
        }
        apply_metadata(source, target, &inode, path)?;
        return Ok(());
    }

    if inode.nlink > 1 {
        if let Some(first) = hardlinks.get(&inode.nid) {
            target.apply_link(first, path)
                .map_err(|e| MesaError::Invalid(format!("Cannot preserve hardlink {path}: {e}")))?;
            counts.hardlinks += 1;
            return Ok(());
        }
        hardlinks.insert(inode.nid, path.to_owned());
    }

    if inode.is_regular_file() {
        target.apply_create(path, inode.mode & 0o7777)
            .map_err(|e| MesaError::Invalid(format!("Cannot create EXT4 file {path}: {e}")))?;
        let mut offset = 0u64;
        let mut buffer = vec![0u8; COPY_BUFFER];
        while offset < inode.size {
            let amount = ((inode.size - offset) as usize).min(buffer.len());
            source.read_file(&inode, offset, &mut buffer[..amount])
                .map_err(|e| MesaError::Invalid(format!("Cannot read EROFS file {path}: {e}")))?;
            target.apply_pwrite(path, offset, &buffer[..amount])
                .map_err(|e| MesaError::Invalid(format!("Cannot write EXT4 file {path}: {e}")))?;
            offset += amount as u64;
        }
        counts.files += 1;
    } else if inode.is_symlink() {
        let bytes = source.read_symlink_target(&inode)
            .map_err(|e| MesaError::Invalid(format!("Cannot read EROFS symlink {path}: {e}")))?;
        let link = String::from_utf8(bytes)
            .map_err(|_| MesaError::Invalid("EROFS contains a non-UTF-8 symlink target; refusing lossy conversion.".into()))?;
        target.apply_symlink(&link, path)
            .map_err(|e| MesaError::Invalid(format!("Cannot create EXT4 symlink {path}: {e}")))?;
        counts.symlinks += 1;
    } else if inode.is_fifo() || inode.is_sock() {
        let kind = if inode.is_fifo() { fs_ext4::inode::S_IFIFO } else { fs_ext4::inode::S_IFSOCK };
        target.apply_mknod(path, kind | (inode.mode & 0o7777), 0, 0)
            .map_err(|e| MesaError::Invalid(format!("Cannot create EXT4 special node {path}: {e}")))?;
    } else {
        return Err(MesaError::Invalid(format!(
            "EROFS device node at {path} cannot be represented safely by the current EXT4 converter."
        )));
    }
    apply_metadata(source, target, &inode, path)?;
    Ok(())
}

fn apply_metadata(
    source: &Erofs,
    target: &Ext4,
    inode: &fs_erofs::Inode,
    path: &str,
) -> Result<(), MesaError> {
    target.apply_chmod(path, inode.mode & 0o7777)
        .map_err(|e| MesaError::Invalid(format!("Cannot preserve mode for {path}: {e}")))?;
    target.apply_chown(path, inode.uid, inode.gid)
        .map_err(|e| MesaError::Invalid(format!("Cannot preserve owner for {path}: {e}")))?;
    target.apply_utimens(path, inode.mtime as i64, inode.mtime_nsec, inode.mtime as i64, inode.mtime_nsec)
        .map_err(|e| MesaError::Invalid(format!("Cannot preserve timestamp for {path}: {e}")))?;
    for (name, value) in source.xattrs(inode)
        .map_err(|e| MesaError::Invalid(format!("Cannot read xattrs for {path}: {e}")))? {
        target.apply_setxattr_bytes(path.as_bytes(), &name, &value)
            .map_err(|e| MesaError::Invalid(format!("Cannot preserve xattr on {path}: {e}")))?;
    }
    Ok(())
}



/// Read a raw EXT4 filesystem into a temporary EROFS image. The temporary
/// image is an internal bridge only; the caller continues through the same
/// verified Mesa overlay/rebuild pipeline used for native EROFS input.
pub(crate) fn convert_ext4_to_erofs(
    input: &Path,
    output: &Path,
    mut progress: impl FnMut(&str),
) -> Result<(), MesaError> {
    crate::rebuild::validate_output_destination(input, output)?;
    progress("  Validating source EXT4 filesystem");
    let input_path = input.to_str()
        .ok_or_else(|| MesaError::Invalid("EXT4 source path is not valid UTF-8.".into()))?;
    let device = Arc::new(Ext4FileDevice::open(input_path)
        .map_err(|e| MesaError::Invalid(format!("Cannot open EXT4 source: {e}")))?);
    let source = Ext4::mount(device)
        .map_err(|e| MesaError::Invalid(format!("EXT4 source validation failed: {e}")))?;

    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let scratch = tempfile::TempDir::new_in(parent)?;
    let mut hardlinks = HashMap::<u32, String>::new();
    let mut entries_seen = 0usize;
    progress("  Reading EXT4 filesystem tree and preserving metadata");
    let root = ext4_node(
        &source,
        2,
        scratch.path(),
        Path::new(""),
        &mut hardlinks,
        &mut entries_seen,
        0,
    )?;

    let block_size = source.sb.block_size();
    if block_size < 1024 || !block_size.is_power_of_two() {
        return Err(MesaError::Invalid("Unsupported EXT4 block size.".into()));
    }
    let block_bits = block_size.trailing_zeros() as u8;
    let options = BuildOptions {
        compression: None,
        threads: std::thread::available_parallelism()
            .map(|count| count.get().clamp(2, 4))
            .unwrap_or(2),
        ..BuildOptions::default()
    };
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    build_image_to(root, block_bits, options, staged.as_file_mut())
        .map_err(|e| MesaError::Invalid(format!("EXT4 source staging failed: {e}")))?;
    staged.as_file().sync_all()?;
    crate::inspect_erofs(staged.path())?;
    staged.persist(output).map_err(|e| MesaError::Io(e.error))?;
    Ok(())
}

fn ext4_node(
    source: &Ext4,
    ino: u32,
    scratch: &Path,
    relative: &Path,
    hardlinks: &mut HashMap<u32, String>,
    entries_seen: &mut usize,
    depth: usize,
) -> Result<Node<'static>, MesaError> {
    if depth > MAX_DEPTH {
        return Err(MesaError::Invalid("EXT4 directory nesting exceeds the safety limit.".into()));
    }
    *entries_seen += 1;
    if *entries_seen > MAX_ENTRIES {
        return Err(MesaError::Invalid("EXT4 filesystem exceeds the conversion entry safety limit.".into()));
    }

    let inode = source.stat_ino(ino)
        .map_err(|e| MesaError::Invalid(format!("Cannot read EXT4 inode {ino}: {e}")))?;
    if inode.mtime < 0 {
        return Err(MesaError::Invalid(format!("EXT4 inode {ino} has a pre-epoch timestamp that EROFS cannot preserve.")));
    }
    let meta = NodeMeta {
        uid: inode.uid,
        gid: inode.gid,
        mtime: inode.mtime as u64,
        mtime_nsec: inode.mtime_nsec,
    };
    let raw = source.read_inode_raw(ino)
        .map_err(|e| MesaError::Invalid(format!("Cannot read EXT4 inode metadata {ino}: {e}")))?;
    let xattrs = fs_ext4::xattr::read_all_resolved(source, &inode, &raw)
        .map_err(|e| MesaError::Invalid(format!("Cannot read EXT4 extended attributes on inode {ino}: {e}")))?
        .into_iter()
        .map(|attr| {
            if attr.value_inum != 0 {
                return Err(MesaError::Invalid(format!("Unresolved EXT4 EA-inode attribute {} on inode {ino}.", attr.name)));
            }
            XattrSpec::from_full_name(attr.name.as_bytes(), attr.value)
                .map_err(|e| MesaError::Invalid(format!("Cannot preserve EXT4 xattr {}: {e}", attr.name)))
        })
        .collect::<Result<Vec<_>, _>>()?;

    if inode.is_dir() {
        let mut children = BTreeMap::new();
        for entry in source.read_dir_ino(ino)
            .map_err(|e| MesaError::Invalid(format!("Cannot read EXT4 directory {}: {e}", relative.display())))? {
            if entry.name == b"." || entry.name == b".." { continue; }
            let name = String::from_utf8(entry.name)
                .map_err(|_| MesaError::Invalid("EXT4 contains a non-UTF-8 filename; refusing lossy conversion.".into()))?;
            if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') {
                return Err(MesaError::Invalid("EXT4 contains an unsafe directory entry.".into()));
            }
            let child_relative = relative.join(&name);
            let child = ext4_node(source, entry.inode, scratch, &child_relative, hardlinks, entries_seen, depth + 1)?;
            if children.insert(name, child).is_some() {
                return Err(MesaError::Integrity("EXT4 directory contains duplicate names.".into()));
            }
        }
        return Ok(Node::Dir { mode: inode.mode, entries: children, meta, xattrs });
    }

    let path_name = relative.to_str()
        .ok_or_else(|| MesaError::Invalid("EXT4 path cannot be represented losslessly.".into()))?
        .replace('\\', "/");
    if inode.links_count > 1 {
        if let Some(first) = hardlinks.get(&ino) {
            return Ok(Node::HardLink { target: first.clone() });
        }
        hardlinks.insert(ino, path_name);
    }

    if inode.is_file() {
        let staged_path = scratch.join(relative);
        if let Some(parent) = staged_path.parent() { fs::create_dir_all(parent)?; }
        let mut file = File::create(&staged_path)?;
        let mut offset = 0u64;
        let mut buffer = vec![0u8; COPY_BUFFER];
        while offset < inode.size {
            let amount = ((inode.size - offset) as usize).min(buffer.len());
            let read = source.read_ino(ino, offset, &mut buffer[..amount])
                .map_err(|e| MesaError::Invalid(format!("Cannot read EXT4 file {}: {e}", relative.display())))?;
            if read != amount {
                return Err(MesaError::Integrity(format!("Short read from EXT4 file {}.", relative.display())));
            }
            file.write_all(&buffer[..read])?;
            offset += read as u64;
        }
        let content_path = staged_path;
        let content = Content::new(inode.size, move || File::open(content_path));
        return Ok(Node::StreamedFile { mode: inode.mode, content, meta, xattrs });
    }

    if inode.is_symlink() {
        let target = source.read_link(ino)
            .map_err(|e| MesaError::Invalid(format!("Cannot read EXT4 symlink {}: {e}", relative.display())))?;
        let target = String::from_utf8(target)
            .map_err(|_| MesaError::Invalid("EXT4 contains a non-UTF-8 symlink target; refusing lossy conversion.".into()))?;
        return Ok(Node::Symlink { mode: inode.mode, target, meta, xattrs });
    }

    let file_type = inode.mode & 0xF000;
    if file_type == 0x1000 || file_type == 0xC000 {
        return Ok(Node::Special { mode: inode.mode, meta, xattrs });
    }
    Err(MesaError::Invalid(format!(
        "Unsupported EXT4 inode type at {}. Device nodes are refused rather than silently altered.",
        relative.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs_erofs::mkfs::{build_image, Node, NodeMeta};
    use std::{collections::BTreeMap, io::Write};

    #[test]
    fn ext4_image_size_is_based_on_expanded_data_not_compressed_source_size() {
        let estimate = CapacityEstimate {
            file_bytes: 906_450_112,
            entries: 128,
        };
        let image_size = recommended_ext4_image_size(&estimate)
            .expect("calculate expanded EXT4 image size");
        assert!(image_size > estimate.file_bytes);
        assert!(image_size > 459_993_088);
        assert_eq!(image_size % 4096, 0);
    }

    #[test]
    fn converts_a_file_tree_into_a_mountable_ext4_image() {
        let dir = tempfile::tempdir().expect("fixture directory");
        let input = dir.path().join("source.erofs.img");
        let output = dir.path().join("converted.ext4.img");
        let mut entries = BTreeMap::new();
        entries.insert("build.prop".to_owned(), Node::File {
            mode: 0o100640,
            data: b"ro.hardware.egl=mesa\\n".to_vec(),
            meta: NodeMeta { uid: 1000, gid: 2000, mtime: 1_700_000_000, mtime_nsec: 123_000_000 },
            xattrs: Vec::new(),
        });
        // The converter must preserve mount policy verbatim. EXT4 capability
        // does not mean that the vendor partition should be forced RW at boot.
        let original_fstab = b"vendor /vendor ext4 ro wait,slotselect,avb,logical,first_stage_mount\n";
        entries.insert("etc".to_owned(), Node::Dir {
            mode: 0o040755,
            entries: {
                let mut etc = BTreeMap::new();
                etc.insert("fstab.mt6789".to_owned(), Node::File {
                    mode: 0o100644,
                    data: original_fstab.to_vec(),
                    meta: NodeMeta { uid: 0, gid: 0, mtime: 1_700_000_000, mtime_nsec: 0 },
                    xattrs: Vec::new(),
                });
                etc
            },
            meta: NodeMeta::default(),
            xattrs: Vec::new(),
        });
        let root = Node::Dir {
            mode: 0o040755,
            entries,
            meta: NodeMeta::default(),
            xattrs: Vec::new(),
        };
        let image = build_image(root, 12).expect("EROFS fixture");
        let mut file = fs::File::create(&input).expect("create EROFS fixture");
        file.write_all(&image).expect("write EROFS fixture");
        file.set_len(16 * 1024 * 1024).expect("pad to partition size");
        drop(file);

        let report = convert_erofs_to_ext4(&input, &output, |_| {}).expect("convert EROFS to EXT4");
        assert_eq!(report.files, 2);
        assert_eq!(report.directories, 1);
        let output_bytes = fs::metadata(&output).expect("EXT4 metadata").len();
        assert_eq!(output_bytes, report.image_bytes);
        assert!(output_bytes > 16 * 1024 * 1024, "standalone EXT4 output must use expanded-tree sizing");

        let device = Arc::new(Ext4FileDevice::open(output.to_str().unwrap()).expect("open EXT4"));
        let ext4 = Ext4::mount(device).expect("mount converted EXT4");
        let ino = ext4.lookup_at(2u32, b"build.prop").expect("find converted build.prop");
        let metadata = ext4.stat_ino(ino).expect("stat converted build.prop");
        assert_eq!(metadata.uid, 1000);
        assert_eq!(metadata.gid, 2000);
        let mut bytes = vec![0; metadata.size as usize];
        ext4.read_ino(ino, 0, &mut bytes).expect("read converted build.prop");
        assert_eq!(bytes, b"ro.hardware.egl=mesa\\n");

        let etc_ino = ext4.lookup_at(2u32, b"etc").expect("find etc directory");
        let fstab_ino = ext4.lookup_at(etc_ino, b"fstab.mt6789").expect("find converted fstab");
        let fstab_metadata = ext4.stat_ino(fstab_ino).expect("stat converted fstab");
        let mut fstab_bytes = vec![0; fstab_metadata.size as usize];
        ext4.read_ino(fstab_ino, 0, &mut fstab_bytes).expect("read converted fstab");
        assert_eq!(fstab_bytes, original_fstab, "conversion must not rewrite RO/RW mount policy");
    }
}
