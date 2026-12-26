use crate::{
    merge_graphics_properties, parse_graphics_properties,
    verify_imported_package, GraphicsProperties, MesaError, PayloadManifest,
};
use crate::rebuild::{read_node, validate_output_destination, TreeCounts};
use fs_core::{BlockRead, FileDevice};
use fs_ext4::{block_io::FileDevice as Ext4FileDevice, Filesystem as Ext4Filesystem};
use fs_erofs::{
    mkfs::{build_image_to, BuildOptions, Compression, Content, Node, NodeMeta, XattrSpec},
    Filesystem,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    path::Path,
    sync::Arc,
};
use tempfile::{NamedTempFile, TempDir};

const COPY_BUFFER_SIZE: usize = 1024 * 1024;
const MAX_BUILD_PROP_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchReport {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub overlaid_files: usize,
    pub properties: GraphicsProperties,
}

/// Apply the pinned Mesa payload to a raw EROFS vendor image.
///
/// Development patching does not require release-profile approval. It still
/// requires a matching target, verified package, valid raw EROFS, and explicit
/// metadata for every newly created vendor node.
pub fn patch_vendor_image(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    payload_root: impl AsRef<Path>,
    profile_path: impl AsRef<Path>,
) -> Result<PatchReport, MesaError> {
    patch_vendor_image_with_progress(input, output, payload_root, profile_path, |_| {})
}

/// Patch an image while reporting real pipeline milestones to the caller.
/// Messages are emitted only after the corresponding operation has completed
/// (or immediately before a long-running operation begins).
pub fn patch_vendor_image_with_progress(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    payload_root: impl AsRef<Path>,
    profile_path: impl AsRef<Path>,
    progress: impl FnMut(&str),
) -> Result<PatchReport, MesaError> {
    patch_vendor_image_with_options(input, output, payload_root, profile_path, "lz4hc", 9, None, progress)
}

/// Patch with user-selected LZ4HC level and an optional fixed UTC Unix timestamp.
pub fn patch_vendor_image_with_options(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    payload_root: impl AsRef<Path>,
    profile_path: impl AsRef<Path>,
    compression_name: &str,
    compression_level: u8,
    fixed_timestamp: Option<u64>,
    progress: impl FnMut(&str),
) -> Result<PatchReport, MesaError> {
    patch_vendor_image_with_target_options(input, output, payload_root, profile_path, compression_name, compression_level, fixed_timestamp, "erofs", progress)
}

/// Patch the vendor image and choose the output filesystem. EXT4 conversion
/// happens only after the Mesa overlay has passed EROFS validation.
pub fn patch_vendor_image_with_target_options(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    payload_root: impl AsRef<Path>,
    profile_path: impl AsRef<Path>,
    compression_name: &str,
    compression_level: u8,
    fixed_timestamp: Option<u64>,
    target_filesystem: &str,
    progress: impl FnMut(&str),
) -> Result<PatchReport, MesaError> {
    patch_vendor_image_with_output_options(input, output, payload_root, profile_path, compression_name, compression_level, fixed_timestamp, target_filesystem, "raw", progress)
}

/// Patch a vendor image and select both its filesystem and container format.
pub fn patch_vendor_image_with_output_options(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    payload_root: impl AsRef<Path>,
    profile_path: impl AsRef<Path>,
    compression_name: &str,
    compression_level: u8,
    fixed_timestamp: Option<u64>,
    target_filesystem: &str,
    output_format: &str,
    mut progress: impl FnMut(&str),
) -> Result<PatchReport, MesaError> {
    if !matches!(target_filesystem, "erofs" | "ext4") {
        return Err(MesaError::Invalid("Unsupported output filesystem. Choose EROFS or EXT4.".into()));
    }
    if !matches!(output_format, "raw" | "sparse") {
        return Err(MesaError::Invalid("Unsupported output format. Choose raw or sparse.".into()));
    }
    if !matches!(compression_name, "none" | "lz4" | "lz4hc") {
        return Err(MesaError::Invalid("Unsupported EROFS compressor. Choose none, lz4, or lz4hc.".into()));
    }
    if compression_name == "lz4hc" && !(1..=12).contains(&compression_level) {
        return Err(MesaError::Invalid("LZ4HC compression level must be between 1 and 12.".into()));
    }
    let input = input.as_ref();
    let output = output.as_ref();
    let payload_root = payload_root.as_ref();
    let profile_path = profile_path.as_ref();

    let profile: Value = serde_json::from_reader(File::open(profile_path)?)?;
    if profile.get("image").and_then(|image| image.get("mount_point")).and_then(Value::as_str) != Some("/vendor") {
        return Err(MesaError::Invalid("Patching is restricted to a device profile explicitly targeting the /vendor partition.".into()));
    }

    let input_kind = crate::inspect_image(input)?;
    if input_kind.kind == crate::ImageKind::AndroidSparse {
        validate_output_destination(input, output)?;
        progress("  Expanding and validating Android sparse image");
        let sparse_dir = TempDir::new()?;
        let expanded_input = sparse_dir.path().join("vendor.raw.img");
        crate::expand_sparse_image(input, &expanded_input)?;
        let mut report = patch_vendor_image_with_target_options(
            &expanded_input,
            output,
            payload_root,
            profile_path,
            compression_name,
            compression_level,
            fixed_timestamp,
            target_filesystem,
            output_format,
            progress,
        )?;
        report.input_bytes = input_kind.size_bytes;
        return Ok(report);
    }
    if input_kind.kind == crate::ImageKind::RawExt4 {
        let original_input_bytes = input_kind.size_bytes;
        let bridge_dir = TempDir::new()
            .map_err(|e| MesaError::Io(e))?;
        let bridge_image = bridge_dir.path().join("source.erofs.img");
        crate::convert_ext4::convert_ext4_to_erofs(input, &bridge_image, |line| progress(line))?;
        let mut report = patch_vendor_image_with_target_options(
            &bridge_image,
            output,
            payload_root,
            profile_path,
            compression_name,
            compression_level,
            fixed_timestamp,
            target_filesystem,
            output_format,
            progress,
        )?;
        report.input_bytes = original_input_bytes;
        return Ok(report);
    }
    if input_kind.kind != crate::ImageKind::RawErofs {
        return Err(MesaError::Invalid("Unsupported input filesystem.".into()));
    }
    progress("  Rebuilding EROFS and verifying patched payload");
    validate_output_destination(input, output)?;

    // Development path: release-profile approval is intentionally bypassed.
    // Target matching, package integrity, raw EROFS validation, and explicit
    // metadata for every newly created node remain mandatory.

    let manifest_path = payload_root.join("library-manifest.json");
    let manifest_report = verify_imported_package(payload_root, &profile)?;
    let manifest: PayloadManifest = serde_json::from_reader(File::open(&manifest_path)?)?;

    let system_properties_text = fs::read_to_string(payload_root.join("system.prop"))?;
    let properties = parse_graphics_properties(&system_properties_text)?;

    let input_bytes = fs::metadata(input)?.len();
    progress("  Validating source EROFS filesystem");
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
    let build_time = fixed_timestamp.unwrap_or(superblock.build_time);
    let build_time_nsec = if fixed_timestamp.is_some() { 0 } else { superblock.build_time_nsec };
    let xattr_prefixes = source.xattr_prefix_dict()
        .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS xattr prefix dictionary: {error}")))?
        .to_vec();

    let scratch_parent = input.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let scratch = TempDir::new_in(scratch_parent).or_else(|_| TempDir::new())?;
    let mut hardlinks = HashMap::new();
    let mut counts = TreeCounts::default();
    let mut staged_files = HashMap::new();
    progress("  Reading filesystem tree and preserving metadata");
    let root_inode = source.root_inode()
        .map_err(|error| MesaError::Invalid(format!("Cannot read EROFS root inode: {error}")))?;
    let mut tree = read_node(
        &source,
        root_inode,
        scratch.path(),
        Path::new(""),
        &mut hardlinks,
        &mut counts,
        &mut staged_files,
        0,
        compression_name == "lz4",
    )?;

    let build_prop_relative = profile
        .get("build_properties_file")
        .and_then(Value::as_str)
        .unwrap_or("build.prop");
    let build_prop_parts = safe_path_parts(build_prop_relative)?;
    let build_prop_key = build_prop_parts.join("/");
    let build_prop_staged = staged_files.get(&build_prop_key)
        .ok_or_else(|| MesaError::Invalid(format!("Configured vendor build.prop is missing: {build_prop_relative}")))?;
    let build_prop_size = fs::metadata(build_prop_staged)?.len();
    if build_prop_size > MAX_BUILD_PROP_BYTES {
        return Err(MesaError::Invalid("Vendor build.prop exceeds the 4 MiB safety limit.".into()));
    }
    let original_build_prop = fs::read_to_string(build_prop_staged)?;
    let merged_build_prop = merge_graphics_properties(&original_build_prop, &properties)?;
    fs::write(build_prop_staged, merged_build_prop)?;
    refresh_streamed_file(&mut tree, &build_prop_parts, build_prop_staged)?;

    progress("  Overlaying verified Mesa libraries and graphics properties");
    for entry in &manifest.files {
        let source_parts = safe_path_parts(&entry.source_path)?;
        let destination_parts = safe_path_parts(&entry.destination)?;
        let source_file = source_parts.iter().fold(payload_root.to_path_buf(), |path, part| path.join(part.as_str()));
        let node_metadata = read_profile_node_metadata(
            &profile,
            "new_files",
            &entry.destination,
            false,
        )?;
        // The imported package has already been fully verified. Stream directly
        // from its immutable app-private location instead of making a second
        // full-size staging copy for every Mesa library.
        let content_path = source_file;
        let content = Content::new(entry.size_bytes, move || File::open(content_path));
        let node = Node::StreamedFile {
            mode: node_metadata.mode,
            content,
            meta: node_metadata.meta,
            xattrs: node_metadata.xattrs,
        };
        insert_overlay_file(&mut tree, &destination_parts, node, &profile)?;
    }

    let pcluster_bytes = block_size.max(32 * 1024).min(1024 * 1024) as u32;
    if u64::from(pcluster_bytes) % block_size != 0 {
        return Err(MesaError::Invalid("Unsupported EROFS block size for the Rust LZ4HC writer.".into()));
    }
    progress("  Rebuilding EROFS with selected compression settings");
    let options = BuildOptions {
        xattr_prefixes,
        uuid,
        build_time,
        build_time_nsec,
        share_xattrs: true,
        compression: if compression_name != "lz4hc" { None } else { Some(Compression {
            lz4hc_level: compression_level,
            max_pcluster_bytes: pcluster_bytes,
        }) },
        threads: std::thread::available_parallelism()
            .map(|count| count.get().clamp(2, 4))
            .unwrap_or(2),
        ..BuildOptions::default()
    };

    let staged_output = if target_filesystem == "ext4" {
        Some(NamedTempFile::new()?)
    } else {
        None
    };
    let staged_output_path = staged_output
        .as_ref()
        .map(|file| file.path().to_path_buf())
        .unwrap_or_else(|| output.to_path_buf());
    let mut output_file = match staged_output.as_ref() {
        Some(file) => file.reopen()?,
        None => File::create(output)?,
    };
    build_image_to(tree, block_size_bits, options, &mut output_file)
        .map_err(|error| MesaError::Invalid(format!("Rust EROFS patch build failed: {error}")))?;
    output_file.sync_all()?;
    drop(output_file);

    progress("  Checking rebuilt filesystem structure");
    let output_report = crate::inspect_erofs(&staged_output_path)?;
    if output_report.block_size != block_size {
        return Err(MesaError::Integrity("Patched EROFS block size changed unexpectedly.".into()));
    }
    let erofs_bytes = fs::metadata(&staged_output_path)?.len();
    if let Some(maximum) = profile
        .get("image")
        .and_then(|image| image.get("max_image_size_bytes"))
        .and_then(Value::as_u64)
    {
        if erofs_bytes > maximum {
            return Err(MesaError::Invalid(format!(
                "Patched image exceeds the verified partition size ({erofs_bytes} > {maximum} bytes)."
            )));
        }
    }

    progress("  Verifying Mesa payload hashes and graphics properties");
    verify_patched_output(
        &staged_output_path,
        &manifest,
        &build_prop_key,
        &properties,
        block_size,
    )?;

    let output_bytes = if target_filesystem == "ext4" {
        progress("  Converting verified Mesa image to EXT4");
        crate::convert_ext4::convert_erofs_to_ext4(&staged_output_path, output, |line| progress(line))?;
        verify_patched_ext4_output(output, &manifest, &build_prop_key, &properties)?;
        fs::metadata(output)?.len()
    } else {
        fs::metadata(output)?.len()
    };

    let output_bytes = if output_format == "sparse" {
        progress("  Encoding Android sparse output");
        let parent = output.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let sparse_dir = TempDir::new_in(parent)?;
        let sparse_path = sparse_dir.path().join("vendor.sparse.img");
        let sparse_bytes = crate::create_sparse_image(output, &sparse_path)?;
        fs::rename(&sparse_path, output)?;
        sparse_bytes
    } else {
        output_bytes
    };

    Ok(PatchReport {
        input_bytes,
        output_bytes,
        overlaid_files: manifest.files.len(),
        properties,
    })
}

struct ProfileNodeMetadata {
    mode: u16,
    meta: NodeMeta,
    xattrs: Vec<XattrSpec>,
}

fn read_profile_node_metadata(
    profile: &Value,
    section: &str,
    relative_path: &str,
    directory: bool,
) -> Result<ProfileNodeMetadata, MesaError> {
    let value = profile
        .get("metadata")
        .and_then(|metadata| metadata.get(section))
        .and_then(|entries| entries.get(relative_path));
    let Some(value) = value else {
        if profile.get("status").and_then(Value::as_str) != Some("development") {
            return Err(MesaError::Invalid(format!(
                "Device profile is missing {section} metadata for {relative_path}."
            )));
        }

        // Explicitly unverified development defaults: suitable only for
        // synthetic/integration testing. Never treat these as firmware data.
        let permissions = if directory { 0o755 } else { 0o644 };
        let selinux = XattrSpec::from_full_name(
            &b"security.selinux"[..],
            b"u:object_r:vendor_file:s0".to_vec(),
        ).map_err(|error| MesaError::Invalid(format!(
            "Cannot construct development SELinux xattr for {relative_path}: {error}"
        )))?;
        return Ok(ProfileNodeMetadata {
            mode: (if directory { 0o040000 } else { 0o100000 }) | permissions,
            meta: NodeMeta { uid: 0, gid: 0, mtime: 0, mtime_nsec: 0 },
            xattrs: vec![selinux],
        });
    };

    let number = |key: &str| -> Result<u64, MesaError> {
        value.get(key).and_then(Value::as_u64)
            .ok_or_else(|| MesaError::Invalid(format!("Missing numeric metadata {key} for {relative_path}.")))
    };
    let uid = u32::try_from(number("uid")?)
        .map_err(|_| MesaError::Invalid(format!("UID is out of range for {relative_path}.")))?;
    let gid = u32::try_from(number("gid")?)
        .map_err(|_| MesaError::Invalid(format!("GID is out of range for {relative_path}.")))?;
    let mtime = number("mtime")?;
    let mtime_nsec = u32::try_from(number("mtime_nsec")?)
        .map_err(|_| MesaError::Invalid(format!("mtime_nsec is out of range for {relative_path}.")))?;
    if mtime_nsec >= 1_000_000_000 {
        return Err(MesaError::Invalid(format!("mtime_nsec is invalid for {relative_path}.")));
    }

    let mode_text = value.get("mode").and_then(Value::as_str)
        .ok_or_else(|| MesaError::Invalid(format!("Missing octal mode for {relative_path}.")))?;
    let permissions = u16::from_str_radix(mode_text.trim_start_matches("0o"), 8)
        .map_err(|_| MesaError::Invalid(format!("Invalid octal mode for {relative_path}.")))?;
    if permissions & !0o7777 != 0 {
        return Err(MesaError::Invalid(format!("Unsafe mode bits for {relative_path}.")));
    }
    let file_type = if directory { 0o040000 } else { 0o100000 };
    let selinux = value.get("selinux").and_then(Value::as_str)
        .filter(|label| !label.trim().is_empty())
        .ok_or_else(|| MesaError::Invalid(format!("Missing SELinux label for {relative_path}.")))?;

    let mut xattrs = vec![
        XattrSpec::from_full_name(&b"security.selinux"[..], selinux.as_bytes().to_vec())
            .map_err(|error| MesaError::Invalid(format!("Invalid SELinux xattr for {relative_path}: {error}")))?,
    ];
    if let Some(extra) = value.get("xattrs").and_then(Value::as_object) {
        for (name, value) in extra {
            if name == "security.selinux" {
                continue;
            }
            let value = value.as_str()
                .ok_or_else(|| MesaError::Invalid(format!("Xattr {name} for {relative_path} must be a string.")))?;
            xattrs.push(
                XattrSpec::from_full_name(name.as_bytes(), value.as_bytes().to_vec())
                    .map_err(|error| MesaError::Invalid(format!("Invalid xattr {name} for {relative_path}: {error}")))?,
            );
        }
    }

    Ok(ProfileNodeMetadata {
        mode: file_type | permissions,
        meta: NodeMeta { uid, gid, mtime, mtime_nsec },
        xattrs,
    })
}

fn safe_path_parts(path: &str) -> Result<Vec<String>, MesaError> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return Err(MesaError::Invalid(format!("Unsafe relative vendor path: {path}")));
    }
    let parts: Vec<String> = path.split('/').map(str::to_owned).collect();
    if parts.iter().any(|part| part.is_empty() || part == "." || part == ".." || part.contains('\0')) {
        return Err(MesaError::Invalid(format!("Unsafe relative vendor path: {path}")));
    }
    Ok(parts)
}

fn refresh_streamed_file(
    root: &mut Node<'static>,
    path_parts: &[String],
    staged_path: &Path,
) -> Result<(), MesaError> {
    if path_parts.is_empty() {
        return Err(MesaError::Invalid("Cannot refresh an empty file path.".into()));
    }
    let mut current = root;
    for part in &path_parts[..path_parts.len() - 1] {
        let Node::Dir { entries, .. } = current else {
            return Err(MesaError::Invalid("build.prop path traverses a non-directory node.".into()));
        };
        current = entries.get_mut(part)
            .ok_or_else(|| MesaError::Invalid(format!("build.prop parent directory is missing: {part}")))?;
    }
    let Node::Dir { entries, .. } = current else {
        return Err(MesaError::Invalid("build.prop parent is not a directory.".into()));
    };
    let name = path_parts.last().unwrap();
    let target = entries.get_mut(name)
        .ok_or_else(|| MesaError::Invalid("build.prop node is missing from the EROFS tree.".into()))?;
    let (mode, meta, xattrs) = match target {
        Node::StreamedFile { mode, meta, xattrs, .. } => (*mode, *meta, xattrs.clone()),
        _ => return Err(MesaError::Invalid("Configured build.prop is not a regular staged file.".into())),
    };
    let size = fs::metadata(staged_path)?.len();
    let content_path = staged_path.to_path_buf();
    let content = Content::new(size, move || File::open(content_path));
    *target = Node::StreamedFile { mode, content, meta, xattrs };
    Ok(())
}

fn insert_overlay_file(
    root: &mut Node<'static>,
    path_parts: &[String],
    file_node: Node<'static>,
    profile: &Value,
) -> Result<(), MesaError> {
    if path_parts.is_empty() {
        return Err(MesaError::Invalid("Overlay destination cannot be the vendor root.".into()));
    }
    let parent_parts = &path_parts[..path_parts.len() - 1];
    let file_name = path_parts.last().unwrap().clone();
    let mut prefix = Vec::new();
    let entries = ensure_directory_entries(root, parent_parts, profile, &mut prefix)?;
    if let Some(existing) = entries.get(&file_name) {
        if matches!(existing, Node::Dir { .. } | Node::Symlink { .. } | Node::Device { .. } | Node::Special { .. }) {
            return Err(MesaError::Invalid(format!("Refusing to replace a non-regular vendor node: {}", path_parts.join("/"))));
        }
    }
    entries.insert(file_name, file_node);
    Ok(())
}

fn ensure_directory_entries<'a>(
    node: &'a mut Node<'static>,
    parts: &[String],
    profile: &Value,
    prefix: &mut Vec<String>,
) -> Result<&'a mut BTreeMap<String, Node<'static>>, MesaError> {
    let Node::Dir { entries, .. } = node else {
        return Err(MesaError::Invalid("Overlay path traverses a non-directory vendor node.".into()));
    };
    if parts.is_empty() {
        return Ok(entries);
    }

    let name = parts[0].clone();
    prefix.push(name.clone());
    if !entries.contains_key(&name) {
        let path = prefix.join("/");
        let metadata = read_profile_node_metadata(profile, "new_directories", &path, true)?;
        entries.insert(
            name.clone(),
            Node::Dir {
                mode: metadata.mode,
                entries: BTreeMap::new(),
                meta: metadata.meta,
                xattrs: metadata.xattrs,
            },
        );
    }
    let child = entries.get_mut(&name).expect("directory was inserted or already existed");
    ensure_directory_entries(child, &parts[1..], profile, prefix)
}


fn lookup_ext4_path(filesystem: &Ext4Filesystem, path: &str) -> Result<u32, MesaError> {
    let mut inode = 2u32;
    for component in path.trim_start_matches('/').split('/').filter(|part| !part.is_empty()) {
        inode = filesystem.lookup_at(inode, component.as_bytes())
            .map_err(|e| MesaError::Integrity(format!("Cannot resolve EXT4 path {path}: {e}")))?;
    }
    Ok(inode)
}

fn verify_patched_ext4_output(
    output: &Path,
    manifest: &PayloadManifest,
    build_prop_path: &str,
    properties: &GraphicsProperties,
) -> Result<(), MesaError> {
    let path = output.to_str().ok_or_else(|| MesaError::Invalid("EXT4 output path is not valid UTF-8.".into()))?;
    let device = Arc::new(Ext4FileDevice::open(path)
        .map_err(|e| MesaError::Invalid(format!("Cannot reopen patched EXT4: {e}")))?);
    let filesystem = Ext4Filesystem::mount(device)
        .map_err(|e| MesaError::Integrity(format!("Patched EXT4 cannot be reopened: {e}")))?;
    let mut buffer = vec![0u8; COPY_BUFFER_SIZE];
    for entry in &manifest.files {
        let ino = lookup_ext4_path(&filesystem, &entry.destination)
            .map_err(|e| MesaError::Integrity(format!("Patched EXT4 payload is missing: {} ({e})", entry.destination)))?;
        let inode = filesystem.stat_ino(ino)
            .map_err(|e| MesaError::Integrity(format!("Cannot stat patched EXT4 payload: {e}")))?;
        if !inode.is_file() || inode.size != entry.size_bytes {
            return Err(MesaError::Integrity(format!("Patched EXT4 payload size/type mismatch: {}", entry.destination)));
        }
        let mut digest = Sha256::new();
        let mut offset = 0u64;
        while offset < inode.size {
            let count = ((inode.size - offset) as usize).min(buffer.len());
            let read = filesystem.read_ino(ino, offset, &mut buffer[..count])
                .map_err(|e| MesaError::Integrity(format!("Cannot verify patched EXT4 payload {}: {e}", entry.destination)))?;
            if read != count {
                return Err(MesaError::Integrity(format!("Short read while verifying EXT4 payload: {}", entry.destination)));
            }
            digest.update(&buffer[..count]);
            offset += read as u64;
        }
        if format!("{:x}", digest.finalize()) != entry.sha256 {
            return Err(MesaError::Integrity(format!("Patched EXT4 payload hash mismatch: {}", entry.destination)));
        }
    }
    let ino = lookup_ext4_path(&filesystem, build_prop_path)
        .map_err(|e| MesaError::Integrity(format!("Patched EXT4 build.prop is missing: {e}")))?;
    let inode = filesystem.stat_ino(ino)
        .map_err(|e| MesaError::Integrity(format!("Cannot stat patched EXT4 build.prop: {e}")))?;
    if !inode.is_file() || inode.size > MAX_BUILD_PROP_BYTES {
        return Err(MesaError::Integrity("Patched EXT4 build.prop is invalid or unexpectedly large.".into()));
    }
    let mut bytes = vec![0u8; inode.size as usize];
    filesystem.read_ino(ino, 0, &mut bytes)
        .map_err(|e| MesaError::Integrity(format!("Cannot read patched EXT4 build.prop: {e}")))?;
    let contents = String::from_utf8(bytes)
        .map_err(|_| MesaError::Integrity("Patched EXT4 build.prop is not valid UTF-8.".into()))?;
    let mut actual = HashMap::new();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') { continue; }
        if let Some((key, value)) = trimmed.split_once('=') {
            actual.insert(key.trim().to_owned(), value.trim().to_owned());
        }
    }
    if actual.get("ro.hardware.egl").map(String::as_str) != Some(properties.egl.as_str())
        || actual.get("ro.hardware.vulkan").map(String::as_str) != Some(properties.vulkan.as_str()) {
        return Err(MesaError::Integrity("Patched EXT4 graphics properties failed verification.".into()));
    }
    Ok(())
}

fn verify_patched_output(
    output: &Path,
    manifest: &PayloadManifest,
    build_prop_path: &str,
    properties: &GraphicsProperties,
    expected_block_size: u64,
) -> Result<(), MesaError> {
    let device = Arc::new(
        FileDevice::open(output)
            .map_err(|error| MesaError::Invalid(format!("Cannot reopen patched EROFS: {error}")))?,
    );
    let device: Arc<dyn BlockRead> = device;
    let filesystem = Filesystem::open(device)
        .map_err(|error| MesaError::Integrity(format!("Patched EROFS cannot be reopened: {error}")))?;
    if filesystem.superblock().block_size() != expected_block_size {
        return Err(MesaError::Integrity("Patched EROFS block size verification failed.".into()));
    }

    let mut buffer = vec![0u8; COPY_BUFFER_SIZE];
    for entry in &manifest.files {
        let inode = filesystem.lookup_path(&entry.destination)
            .map_err(|error| MesaError::Integrity(format!("Patched payload file is missing: {} ({error})", entry.destination)))?;
        if !inode.is_regular_file() || inode.size != entry.size_bytes {
            return Err(MesaError::Integrity(format!("Patched payload size/type mismatch: {}", entry.destination)));
        }
        let mut digest = Sha256::new();
        let mut offset = 0u64;
        while offset < inode.size {
            let count = ((inode.size - offset) as usize).min(buffer.len());
            filesystem.read_file(&inode, offset, &mut buffer[..count])
                .map_err(|error| MesaError::Integrity(format!("Cannot verify patched payload {}: {error}", entry.destination)))?;
            digest.update(&buffer[..count]);
            offset += count as u64;
        }
        if format!("{:x}", digest.finalize()) != entry.sha256 {
            return Err(MesaError::Integrity(format!("Patched payload hash mismatch: {}", entry.destination)));
        }
    }

    let build_prop = filesystem.lookup_path(build_prop_path)
        .map_err(|error| MesaError::Integrity(format!("Patched build.prop is missing: {error}")))?;
    if !build_prop.is_regular_file() || build_prop.size > MAX_BUILD_PROP_BYTES {
        return Err(MesaError::Integrity("Patched build.prop is invalid or unexpectedly large.".into()));
    }
    let mut contents = vec![0u8; build_prop.size as usize];
    filesystem.read_file(&build_prop, 0, &mut contents)
        .map_err(|error| MesaError::Integrity(format!("Cannot verify patched build.prop: {error}")))?;
    let contents = String::from_utf8(contents)
        .map_err(|_| MesaError::Integrity("Patched build.prop is not valid UTF-8.".into()))?;
    let mut actual = HashMap::new();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = trimmed.split_once('=') {
            actual.insert(key.trim().to_owned(), value.trim().to_owned());
        }
    }
    if actual.get("ro.hardware.egl").map(String::as_str) != Some(properties.egl.as_str())
        || actual.get("ro.hardware.vulkan").map(String::as_str) != Some(properties.vulkan.as_str())
    {
        return Err(MesaError::Integrity("Patched build.prop graphics properties failed verification.".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs_erofs::mkfs::build_image;
    use serde_json::{json, Map};
    use std::io::Write;

    fn node_metadata(directory: bool) -> Value {
        json!({
            "uid": 0,
            "gid": if directory { 2000 } else { 0 },
            "mode": if directory { "0755" } else { "0644" },
            "mtime": 1_700_000_000u64,
            "mtime_nsec": 0,
            "selinux": "u:object_r:vendor_file:s0"
        })
    }

    #[test]
    fn poco_m5_profile_uses_device_tested_metadata_for_all_mesa_libraries() {
        let profile: Value = serde_json::from_str(include_str!("../../../device_profiles/poco-m5.json"))
            .expect("valid POCO M5 profile");
        let files = [
            "lib64/egl/libEGL_mesa.so",
            "lib64/egl/libGLESv1_CM_mesa.so",
            "lib64/egl/libGLESv2_mesa.so",
            "lib64/egl/libgallium_dri.so",
            "lib64/hw/vulkan.panvk.so",
            "lib/egl/libEGL_mesa.so",
            "lib/egl/libGLESv1_CM_mesa.so",
            "lib/egl/libGLESv2_mesa.so",
            "lib/egl/libgallium_dri.so",
            "lib/hw/vulkan.panvk.so",
        ];

        for path in files {
            let metadata = read_profile_node_metadata(&profile, "new_files", path, false)
                .expect("device-tested Mesa file metadata");
            assert_eq!(metadata.mode, 0o100644, "{path}");
            assert_eq!(metadata.meta.uid, 0, "{path}");
            assert_eq!(metadata.meta.gid, 0, "{path}");
            assert_eq!(metadata.xattrs.len(), 1, "{path}");
        }
    }

    #[test]
    fn patches_fixture_erofs_with_verified_profile_and_imported_package() {
        let temp = TempDir::new().unwrap();
        let archive = temp.path().join("mesa-patch.zip");
        crate::package::tests::create_package_archive(&archive);

        let import_profile = temp.path().join("import-profile.json");
        fs::write(
            &import_profile,
            serde_json::to_vec(&json!({
                "target": {
                    "device": "POCO M5",
                    "codenames": ["stone", "rock"],
                    "soc": "MediaTek MT6789 / Helio G99",
                    "gpu": "Arm Mali-G57 MC2"
                },
                "image": { "mount_point": "/vendor" }
            })).unwrap(),
        ).unwrap();
        let package_root = temp.path().join("imported-package");
        crate::import_patch_package(&archive, &package_root, &import_profile)
            .expect("synthetic external package import");

        let manifest_path = package_root.join("library-manifest.json");
        let manifest: PayloadManifest =
            serde_json::from_reader(File::open(&manifest_path).unwrap()).unwrap();

        let mut new_files = Map::new();
        for entry in &manifest.files {
            new_files.insert(entry.destination.clone(), node_metadata(false));
        }
        let mut new_directories = Map::new();
        for path in ["lib", "lib/egl", "lib/hw", "lib64", "lib64/egl", "lib64/hw"] {
            new_directories.insert(path.to_owned(), node_metadata(true));
        }

        let profile = json!({
            "status": "verified",
            "activation_allowed": true,
            "target": {
                "device": "POCO M5",
                "codenames": ["stone", "rock"],
                "soc": "MediaTek MT6789 / Helio G99",
                "gpu": "Arm Mali-G57 MC2"
            },
            "build_properties_file": "build.prop",
            "image": {
                "verified_firmware": "synthetic-test-fixture",
                "verified_filesystem": "erofs",
                "mount_point": "/vendor",
                "max_image_size_bytes": null
            },
            "graphics_loader": {
                "egl_status": "verified",
                "gles_status": "verified",
                "vulkan_hal_status": "verified"
            },
            "metadata": {
                "fs_config_status": "verified",
                "file_contexts_status": "verified",
                "selinux_status": "verified",
                "owner_mode_status": "verified",
                "new_files": new_files,
                "new_directories": new_directories
            },
            "release_gates": []
        });
        let profile_path = temp.path().join("test-profile.json");
        fs::write(&profile_path, serde_json::to_vec_pretty(&profile).unwrap()).unwrap();

        let mut entries = BTreeMap::new();
        entries.insert(
            "build.prop".to_owned(),
            Node::File {
                mode: 0o100644,
                data: b"# fixture\nro.hardware.egl=mali\nro.hardware.vulkan=mali\nro.debuggable=0\n".to_vec(),
                meta: NodeMeta::default(),
                xattrs: Vec::new(),
            },
        );
        let root = Node::Dir {
            mode: 0o040755,
            entries,
            meta: NodeMeta::default(),
            xattrs: Vec::new(),
        };
        let image = build_image(root, 12).expect("fixture EROFS image");
        let mut input = tempfile::NamedTempFile::new().unwrap();
        input.write_all(&image).unwrap();
        let output = tempfile::NamedTempFile::new().unwrap();

        let report = patch_vendor_image(
            input.path(),
            output.path(),
            &package_root,
            &profile_path,
        ).expect("profile-gated patch fixture");
        assert_eq!(report.overlaid_files, 10);
        assert!(report.output_bytes > 0);
    }
}
