use crate::{inspect_erofs, MesaError};
use fs_core::{BlockRead, FileDevice};
use fs_erofs::{
    mkfs::{build_image_to, BuildOptions, Compression, Content, Node, NodeMeta, XattrSpec},
    xattr::{resolve_full_name, EROFS_XATTR_LONG_PREFIX},
    Filesystem,
};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::{NamedTempFile, TempDir};

const COPY_BUFFER_SIZE: usize = 1024 * 1024;
const MAX_TREE_DEPTH: usize = 256;
const MAX_TREE_ENTRIES: usize = 500_000;

/// Permit a pre-created empty staging file (used by the Android worker), but
/// never replace a non-empty file, directory, or symlink at the destination.
pub(crate) fn validate_output_destination(
    input: &Path,
    output: &Path,
) -> Result<(), MesaError> {
    use std::os::unix::fs::MetadataExt;

    let input_metadata = fs::metadata(input)?;
    // SAF output descriptors are exposed through /proc/self/fd. Resolve metadata
    // through the descriptor itself; canonicalize() may be denied by document
    // providers even when the already-open descriptor is fully writable.
    // Ordinary output symlinks remain rejected.
    let output_metadata = if output.starts_with("/proc/self/fd/") {
        fs::metadata(output)
    } else {
        output.symlink_metadata()
    };
    match output_metadata {
        Ok(metadata) => {
            if !metadata.file_type().is_file() || metadata.len() != 0 {
                return Err(MesaError::Invalid(
                    "Output destination already exists and is not an empty staging file.".into(),
                ));
            }
            if metadata.dev() == input_metadata.dev() && metadata.ino() == input_metadata.ino() {
                return Err(MesaError::Invalid(
                    "Source and output image must be different files.".into(),
                ));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebuildReport {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub files: u64,
    pub directories: u64,
    pub symlinks: u64,
    pub special_nodes: u64,
}

#[derive(Default)]
pub(crate) struct TreeCounts {
    pub(crate) files: u64,
    pub(crate) directories: u64,
    pub(crate) symlinks: u64,
    pub(crate) special_nodes: u64,
    entries: usize,
}

/// Rebuild an EROFS image through the independent Rust reader and writer.
/// This is a round-trip primitive; device-specific payload overlay remains a
/// separate, explicitly gated operation.
pub fn rebuild_erofs(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
) -> Result<RebuildReport, MesaError> {
    let input = input.as_ref();
    let output = output.as_ref();
    validate_output_destination(input, output)?;

    let input_bytes = fs::metadata(input)?.len();
    let device = Arc::new(
        FileDevice::open(input)
            .map_err(|error| MesaError::Invalid(format!("Cannot open EROFS source: {error}")))?,
    );
    let device: Arc<dyn BlockRead> = device;
    let source = Filesystem::open(device)
        .map_err(|error| MesaError::Invalid(format!("EROFS source validation failed: {error}")))?;
    let superblock = source.superblock();
    let block_size = superblock.block_size();
    let block_size_bits = superblock.blkszbits;
    let uuid = superblock.uuid;
    let build_time = superblock.build_time;
    let build_time_nsec = superblock.build_time_nsec;
    let xattr_prefixes = source.xattr_prefix_dict()
        .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS xattr prefix dictionary: {error}")))?
        .to_vec();

    let scratch_parent = input.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let scratch = TempDir::new_in(scratch_parent).or_else(|_| TempDir::new())?;
    let mut hardlinks = HashMap::new();
    let mut counts = TreeCounts::default();
    let mut staged_files = HashMap::new();
    let root = source.root_inode()
        .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS root inode: {error}")))?;
    let tree = read_node(
        &source,
        root,
        scratch.path(),
        Path::new(""),
        &mut hardlinks,
        &mut counts,
        &mut staged_files,
        0,
        false,
    )?;

    let pcluster_bytes = block_size.max(32 * 1024).min(1024 * 1024) as u32;
    if u64::from(pcluster_bytes) % block_size != 0 {
        return Err(MesaError::Invalid("Unsupported EROFS block size for the Rust LZ4HC writer.".into()));
    }
    let options = BuildOptions {
        xattr_prefixes,
        uuid,
        build_time,
        build_time_nsec,
        share_xattrs: true,
        compression: Some(Compression {
            lz4hc_level: 9,
            max_pcluster_bytes: pcluster_bytes,
        }),
        threads: std::thread::available_parallelism()
            .map(|count| count.get().clamp(2, 4))
            .unwrap_or(2),
        ..BuildOptions::default()
    };

    let output_parent = output.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(output_parent)?;
    let mut staged_output = NamedTempFile::new_in(output_parent)?;
    build_image_to(tree, block_size_bits, options, staged_output.as_file_mut())
        .map_err(|error| MesaError::Invalid(format!("Rust EROFS rebuild failed: {error}")))?;
    staged_output.as_file().sync_all()?;

    let output_report = inspect_erofs(staged_output.path())?;
    if output_report.block_size != block_size {
        return Err(MesaError::Integrity("Rebuilt EROFS block size changed unexpectedly.".into()));
    }
    let output_bytes = staged_output.as_file().metadata()?.len();
    staged_output.persist(output).map_err(|error| MesaError::Io(error.error))?;

    Ok(RebuildReport {
        input_bytes,
        output_bytes,
        files: counts.files,
        directories: counts.directories,
        symlinks: counts.symlinks,
        special_nodes: counts.special_nodes,
    })
}

pub(crate) fn read_node(
    source: &Filesystem,
    inode: fs_erofs::Inode,
    scratch: &Path,
    relative: &Path,
    hardlinks: &mut HashMap<u64, String>,
    counts: &mut TreeCounts,
    staged_files: &mut HashMap<String, PathBuf>,
    depth: usize,
    legacy_lz4: bool,
) -> Result<Node<'static>, MesaError> {
    if depth > MAX_TREE_DEPTH {
        return Err(MesaError::Invalid("EROFS directory nesting exceeds the safety limit.".into()));
    }
    counts.entries += 1;
    if counts.entries > MAX_TREE_ENTRIES {
        return Err(MesaError::Invalid("EROFS image contains too many directory entries.".into()));
    }

    let meta = NodeMeta {
        uid: inode.uid,
        gid: inode.gid,
        mtime: inode.mtime,
        mtime_nsec: inode.mtime_nsec,
    };
    let xattrs = read_xattrs(source, &inode)?;

    if inode.is_dir() {
        counts.directories += 1;
        let mut entries = BTreeMap::new();
        let dirents = source.read_dir(&inode)
            .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS directory: {error}")))?;
        for entry in dirents {
            let name = String::from_utf8(entry.name)
                .map_err(|_| MesaError::Invalid("EROFS contains a non-UTF-8 path; refusing lossy rebuild.".into()))?;
            if name == "." || name == ".." {
                continue;
            }
            if name.is_empty() || name.contains('/') || name.contains('\0') {
                return Err(MesaError::Invalid("EROFS contains an unsafe directory entry name.".into()));
            }
            let child_path = relative.join(&name);
            let child_inode = source.read_inode(entry.nid)
                .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS inode for {name}: {error}")))?;
            let child = read_node(
                source,
                child_inode,
                scratch,
                &child_path,
                hardlinks,
                counts,
                staged_files,
                depth + 1,
                legacy_lz4,
            )?;
            if entries.insert(name, child).is_some() {
                return Err(MesaError::Integrity("EROFS directory contains duplicate names.".into()));
            }
        }
        return Ok(Node::Dir { mode: inode.mode, entries, meta, xattrs });
    }

    let path_name = relative.to_str()
        .ok_or_else(|| MesaError::Invalid("EROFS path cannot be represented losslessly.".into()))?
        .replace('\\', "/");
    if inode.nlink > 1 {
        if let Some(target) = hardlinks.get(&inode.nid) {
            return Ok(Node::HardLink { target: target.clone() });
        }
        hardlinks.insert(inode.nid, path_name);
    }

    if inode.is_regular_file() {
        counts.files += 1;
        let staged = scratch.join(relative);
        if let Some(parent) = staged.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = File::create(&staged)?;
        let mut offset = 0u64;
        let mut buffer = vec![0u8; COPY_BUFFER_SIZE];
        while offset < inode.size {
            let amount = ((inode.size - offset) as usize).min(buffer.len());
            source.read_file(&inode, offset, &mut buffer[..amount])
                .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS file {}: {error}", relative.display())))?;
            file.write_all(&buffer[..amount])?;
            offset += amount as u64;
        }
        let size = inode.size;
        let relative_key = relative.to_str()
            .ok_or_else(|| MesaError::Invalid("EROFS path cannot be represented losslessly.".into()))?
            .replace('\\', "/");
        staged_files.insert(relative_key, staged.clone());
        let content_path: PathBuf = staged;
        let content = Content::new(size, move || File::open(content_path));
        let content = if legacy_lz4 { content.with_legacy_lz4() } else { content };
        return Ok(Node::StreamedFile { mode: inode.mode, content, meta, xattrs });
    }

    if inode.is_symlink() {
        counts.symlinks += 1;
        let target = source.read_symlink_target(&inode)
            .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS symlink: {error}")))?;
        let target = String::from_utf8(target)
            .map_err(|_| MesaError::Invalid("EROFS contains a non-UTF-8 symlink target; refusing lossy rebuild.".into()))?;
        return Ok(Node::Symlink { mode: inode.mode, target, meta, xattrs });
    }

    if inode.is_chrdev() || inode.is_blkdev() {
        counts.special_nodes += 1;
        return Ok(Node::Device { mode: inode.mode, rdev: inode.raw_u, meta, xattrs });
    }

    if inode.is_fifo() || inode.is_sock() {
        counts.special_nodes += 1;
        return Ok(Node::Special { mode: inode.mode, meta, xattrs });
    }

    Err(MesaError::Invalid(format!("Unsupported EROFS inode type at {}.", relative.display())))
}

fn read_xattrs(source: &Filesystem, inode: &fs_erofs::Inode) -> Result<Vec<XattrSpec>, MesaError> {
    let dictionary = source.xattr_prefix_dict()
        .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS xattr prefix dictionary: {error}")))?;
    let attributes = source.xattrs(inode)
        .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS extended attributes: {error}")))?;
    let mut result = Vec::with_capacity(attributes.len());

    for (full_name, value) in attributes {
        if let Ok(attribute) = XattrSpec::from_full_name(&full_name, value.clone()) {
            result.push(attribute);
            continue;
        }

        let mut resolved = None;
        for (index, prefix) in dictionary.iter().enumerate() {
            if index >= 0x80 {
                break;
            }
            let mut base = resolve_full_name(prefix.base_index, &[]);
            base.extend_from_slice(&prefix.infix);
            if full_name.starts_with(&base) {
                resolved = Some(XattrSpec::new(
                    EROFS_XATTR_LONG_PREFIX | index as u8,
                    full_name[base.len()..].to_vec(),
                    value.clone(),
                ));
                break;
            }
        }
        result.push(resolved.ok_or_else(|| {
            MesaError::Invalid("EROFS contains an xattr namespace the Rust writer cannot preserve.".into())
        })?);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs_erofs::mkfs::build_image;

    #[test]
    fn round_trip_preserves_file_bytes_and_tree_shape() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "build.prop".to_owned(),
            Node::File {
                mode: 0o100640,
                data: b"ro.hardware.egl=mesa\\nro.hardware.vulkan=panvk\\n".to_vec(),
                meta: NodeMeta {
                    uid: 1000,
                    gid: 2000,
                    mtime: 1_700_000_123,
                    mtime_nsec: 456_789_000,
                },
                xattrs: vec![
                    XattrSpec::from_full_name(
                        &b"security.selinux"[..],
                        b"u:object_r:vendor_configs_file:s0".to_vec(),
                    )
                    .expect("valid SELinux xattr"),
                ],
            },
        );
        let root = Node::Dir {
            mode: 0o040755,
            entries,
            meta: NodeMeta::default(),
            xattrs: Vec::new(),
        };
        let image = build_image(root, 12).expect("fixture image");
        let mut input = tempfile::NamedTempFile::new().expect("input fixture");
        input.write_all(&image).expect("write input fixture");
        let output = tempfile::NamedTempFile::new().expect("output fixture");

        let report = rebuild_erofs(input.path(), output.path()).expect("Rust round-trip rebuild");
        assert_eq!(report.files, 1);
        assert_eq!(report.directories, 1);

        let device = Arc::new(FileDevice::open(output.path()).expect("open rebuilt image"));
        let device: Arc<dyn BlockRead> = device;
        let rebuilt = Filesystem::open(device).expect("open rebuilt EROFS");
        let inode = rebuilt.lookup_path("build.prop").expect("find build.prop");
        let mut bytes = vec![0u8; inode.size as usize];
        rebuilt.read_file(&inode, 0, &mut bytes).expect("read build.prop");
        assert_eq!(bytes, b"ro.hardware.egl=mesa\\nro.hardware.vulkan=panvk\\n");
        assert_eq!(inode.mode, 0o100640);
        assert_eq!(inode.uid, 1000);
        assert_eq!(inode.gid, 2000);
        assert_eq!(inode.mtime, 1_700_000_123);
        assert_eq!(inode.mtime_nsec, 456_789_000);
        assert_eq!(
            rebuilt.xattrs(&inode).expect("read rebuilt xattrs"),
            vec![(
                b"security.selinux".to_vec(),
                b"u:object_r:vendor_configs_file:s0".to_vec(),
            )]
        );
    }
    #[test]
    fn refuses_to_replace_nonempty_output_destination() {
        let mut input = tempfile::NamedTempFile::new().expect("input path");
        input.write_all(b"source image").expect("write input");
        let mut output = tempfile::NamedTempFile::new().expect("output path");
        output.write_all(b"keep existing data").expect("write output");

        assert!(validate_output_destination(input.path(), output.path()).is_err());
        assert_eq!(fs::read(output.path()).expect("read output"), b"keep existing data");
    }

}
