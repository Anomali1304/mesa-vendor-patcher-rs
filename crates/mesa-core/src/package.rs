use crate::{parse_graphics_properties, verify_payload_tree, MesaError, PayloadManifest};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
};
use tempfile::TempDir;
use zip::ZipArchive;

const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PACKAGE_FILES: usize = 64;
const EXPECTED_PACKAGE_ID: &str = "com.mesa.patcher";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchPackageReport {
    pub package_id: String,
    pub name: String,
    pub version: String,
    pub device_count: usize,
    pub library_count: usize,
    pub verified_bytes: u64,
    pub abis: Vec<String>,
    pub drivers: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PackageManifest {
    schema_version: u32,
    package_id: String,
    name: String,
    version: String,
    target: PackageTarget,
    abis: Vec<String>,
    drivers: Vec<String>,
    system_prop_sha256: String,
}

#[derive(Debug, Deserialize)]
struct PackageTarget {
    devices: Vec<String>,
    soc: String,
    gpu: String,
}

/// Safely imports a standard versioned Mesa driver ZIP or a GitHub Actions artifact ZIP
/// containing exactly one versioned Mesa driver ZIP. No archive path is trusted.
pub fn import_patch_package(
    archive_path: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
    profile_path: impl AsRef<Path>,
) -> Result<PatchPackageReport, MesaError> {
    let archive_path = archive_path.as_ref();
    let output_dir = output_dir.as_ref();
    if !archive_path.is_file() {
        return Err(MesaError::Invalid("Patch archive does not exist.".into()));
    }
    let archive_size = fs::metadata(archive_path)?.len();
    if archive_size == 0 || archive_size > MAX_PACKAGE_BYTES {
        return Err(MesaError::Invalid("Patch archive is empty or exceeds the 256 MiB limit.".into()));
    }

    let output_parent = output_dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(output_parent)?;
    let staging = TempDir::new_in(output_parent)?;
    let mut archive = ZipArchive::new(File::open(archive_path)?)
        .map_err(|error| MesaError::Invalid(format!("Not a valid ZIP archive: {error}")))?;

    // Actions downloads are an outer ZIP wrapper. Accept a single nested package
    // and reject ambiguous archives containing multiple candidate packages.
    let package_names: Vec<String> = archive.file_names()
        .filter(|name| name.starts_with("mesa-drivers-") && name.ends_with("-android-universal.zip") && !name.ends_with('/'))
        .map(str::to_owned)
        .collect();
    let nested = if package_names.len() == 1 {
        let name = &package_names[0];
        let mut entry = archive.by_name(name)
            .map_err(|error| MesaError::Invalid(format!("Cannot open nested Mesa package: {error}")))?;
        if entry.size() > MAX_PACKAGE_BYTES {
            return Err(MesaError::Invalid("Nested Mesa package exceeds the 256 MiB limit.".into()));
        }
        let nested_path = staging.path().join("nested-mesa-drivers.zip");
        let mut target = OpenOptions::new().write(true).create_new(true).open(&nested_path)?;
        std::io::copy(&mut entry, &mut target)?;
        target.sync_all()?;
        Some(nested_path)
    } else if package_names.len() > 1 {
        return Err(MesaError::Invalid("Actions artifact contains multiple Mesa patch packages.".into()));
    } else {
        None
    };

    let package_file = nested.clone().unwrap_or_else(|| archive_path.to_path_buf());
    let package_archive_file = File::open(&package_file)?;
    let mut package = ZipArchive::new(package_archive_file)
        .map_err(|error| MesaError::Invalid(format!("Invalid Mesa driver package ZIP: {error}")))?;
    if package.len() > MAX_PACKAGE_FILES {
        return Err(MesaError::Invalid("Patch package contains too many entries.".into()));
    }

    let mut seen = HashSet::new();
    let mut total_uncompressed = 0u64;
    for index in 0..package.len() {
        let mut entry = package.by_index(index)
            .map_err(|error| MesaError::Invalid(format!("Cannot read ZIP entry: {error}")))?;
        let name = entry.name().to_owned();
        if entry.is_dir() {
            continue;
        }
        let relative = safe_archive_path(&name)?;
        if !seen.insert(name.clone()) {
            return Err(MesaError::Invalid(format!("Duplicate ZIP entry: {name}")));
        }
        if entry.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000) {
            return Err(MesaError::Invalid(format!("Symbolic links are not allowed in patch packages: {name}")));
        }
        let declared = entry.size();
        if declared > MAX_FILE_BYTES {
            return Err(MesaError::Invalid(format!("ZIP entry exceeds the per-file limit: {name}")));
        }
        total_uncompressed = total_uncompressed.checked_add(declared)
            .ok_or_else(|| MesaError::Invalid("ZIP uncompressed size overflow.".into()))?;
        if total_uncompressed > MAX_PACKAGE_BYTES {
            return Err(MesaError::Invalid("Patch package expands beyond the 256 MiB limit.".into()));
        }
        let destination = staging.path().join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut target = OpenOptions::new().write(true).create_new(true).open(&destination)?;
        let mut limited = (&mut entry).take(MAX_FILE_BYTES + 1);
        let copied = std::io::copy(&mut limited, &mut target)?;
        if copied != declared {
            return Err(MesaError::Integrity(format!("ZIP entry size mismatch: {name}")));
        }
        target.sync_all()?;
    }

    drop(package);
    if let Some(nested_path) = &nested {
        fs::remove_file(nested_path)?;
    }

    for required in ["mesa-patch.json", "library-manifest.json", "system.prop"] {
        if !seen.contains(required) {
            return Err(MesaError::Invalid(format!("Patch package is missing {required}.")));
        }
    }

    let package_meta: PackageManifest = serde_json::from_reader(File::open(staging.path().join("mesa-patch.json"))?)?;
    if package_meta.schema_version != 1
        || package_meta.package_id != EXPECTED_PACKAGE_ID
        || package_meta.package_id.trim().is_empty()
        || package_meta.name.trim().is_empty()
        || package_meta.version.trim().is_empty()
        || package_meta.target.devices.is_empty()
        || package_meta.abis.is_empty()
        || package_meta.drivers.is_empty()
    {
        return Err(MesaError::Invalid("Unsupported or incomplete mesa-patch.json metadata.".into()));
    }
    if !package_meta.abis.iter().any(|abi| abi == "arm64-v8a")
        || !package_meta.abis.iter().any(|abi| abi == "armeabi-v7a")
    {
        return Err(MesaError::Invalid("Mesa package must include both arm64-v8a and armeabi-v7a.".into()));
    }
    if !package_meta.drivers.iter().any(|driver| driver == "Panfrost")
        || !package_meta.drivers.iter().any(|driver| driver == "PanVK")
    {
        return Err(MesaError::Invalid("Mesa package must declare both Panfrost and PanVK.".into()));
    }

    let profile: serde_json::Value = serde_json::from_reader(File::open(profile_path)?)?;
    validate_package_target(&package_meta.target, &profile)?;

    let system_prop_path = staging.path().join("system.prop");
    let system_prop = fs::read(&system_prop_path)?;
    let digest = format!("{:x}", Sha256::digest(&system_prop));
    if digest != package_meta.system_prop_sha256.to_ascii_lowercase() {
        return Err(MesaError::Integrity("system.prop SHA-256 does not match mesa-patch.json.".into()));
    }
    let system_prop_text = std::str::from_utf8(&system_prop)
        .map_err(|_| MesaError::Invalid("system.prop is not valid UTF-8.".into()))?;
    parse_graphics_properties(system_prop_text)?;

    let manifest_path = staging.path().join("library-manifest.json");
    let manifest: PayloadManifest = serde_json::from_reader(File::open(&manifest_path)?)?;
    if manifest.schema_version != 1 || manifest.files.is_empty() {
        return Err(MesaError::Invalid("Unsupported library manifest or expected ten Mesa libraries.".into()));
    }
    validate_manifest_layout(&manifest, &package_meta.abis)?;
    let expected: HashSet<String> = manifest.files.iter()
        .map(|entry| entry.source_path.clone())
        .chain(["mesa-patch.json".into(), "library-manifest.json".into(), "system.prop".into()])
        .collect();
    if expected != seen {
        return Err(MesaError::Invalid("ZIP contents do not exactly match the package manifest.".into()));
    }
    let verified = verify_payload_tree(staging.path(), &manifest_path)?;
    if verified.verified_files != manifest.files.len() {
        return Err(MesaError::Integrity("Not all manifest-listed Mesa libraries passed verification.".into()));
    }

    let final_stage = staging.keep();
    install_staged_package(&final_stage, output_dir, output_parent)?;

    Ok(PatchPackageReport {
        package_id: package_meta.package_id,
        name: package_meta.name,
        version: package_meta.version,
        device_count: package_meta.target.devices.len(),
        library_count: verified.verified_files,
        verified_bytes: verified.verified_bytes,
        abis: package_meta.abis,
        drivers: package_meta.drivers,
    })
}



/// Installs a fully verified package without deleting the active package first.
///
/// The staging directory and destination share a parent filesystem, so rename
/// is atomic. If installing the new package fails after the old package has
/// been moved aside, the old package is restored before returning the error.
fn install_staged_package(
    staged: &Path,
    destination: &Path,
    parent: &Path,
) -> Result<(), MesaError> {
    let has_previous = match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err(MesaError::Invalid(
                    "Existing package destination is not a real directory.".into(),
                ));
            }
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };

    let backup = if has_previous {
        let backup_dir = TempDir::new_in(parent)?;
        let backup_path = backup_dir.path().join("previous-package");
        fs::rename(destination, &backup_path)?;
        Some((backup_dir, backup_path))
    } else {
        None
    };

    match fs::rename(staged, destination) {
        Ok(()) => {
            // Dropping the backup directory removes the superseded package
            // only after the new package has been installed successfully.
            drop(backup);
            Ok(())
        }
        Err(install_error) => {
            if let Some((backup_dir, backup_path)) = backup {
                if let Err(restore_error) = fs::rename(&backup_path, destination) {
                    // Keep the previous package recoverable if restoration
                    // itself fails; never let TempDir cleanup delete it.
                    let preserved_at = backup_dir.keep();
                    let _ = fs::remove_dir_all(staged);
                    return Err(MesaError::Invalid(format!(
                        "Could not install the new package ({install_error}) or restore the previous package ({restore_error}). The previous package was preserved at {}.",
                        preserved_at.join("previous-package").display()
                    )));
                }
                drop(backup_dir);
            }
            let _ = fs::remove_dir_all(staged);
            Err(MesaError::Io(install_error))
        }
    }
}


fn validate_manifest_layout(manifest: &PayloadManifest, abis: &[String]) -> Result<(), MesaError> {
    if manifest.files.is_empty() {
        return Err(MesaError::Invalid("Mesa package manifest contains no libraries.".into()));
    }

    let mut has_32_bit = false;
    let mut has_64_bit = false;
    let mut destinations = HashSet::new();

    for entry in &manifest.files {
        if entry.destination != entry.source_path {
            return Err(MesaError::Invalid(format!(
                "Unexpected vendor destination in package manifest: {}",
                entry.destination
            )));
        }
        if !destinations.insert(entry.destination.as_str()) {
            return Err(MesaError::Invalid("Mesa package contains duplicate vendor destinations.".into()));
        }

        let relative = safe_archive_path(&entry.destination)?;
        let path = relative.to_string_lossy();
        let file_name = relative.file_name().and_then(|name| name.to_str()).unwrap_or("");
        if !file_name.ends_with(".so") || !file_name.starts_with("lib") && !file_name.starts_with("vulkan.") {
            return Err(MesaError::Invalid(format!("Unexpected Mesa shared-library name: {path}")));
        }

        if path.starts_with("lib64/") {
            if !path.starts_with("lib64/egl/") && !path.starts_with("lib64/hw/") {
                return Err(MesaError::Invalid(format!("Library is outside the vendor 64-bit graphics directories: {path}")));
            }
            if !abis.iter().any(|abi| abi == "arm64-v8a") || entry.elf_class != "ELF64" || entry.machine != "AArch64" {
                return Err(MesaError::Integrity(format!("64-bit ABI metadata mismatch: {path}")));
            }
            has_64_bit = true;
        } else if path.starts_with("lib/") {
            if !path.starts_with("lib/egl/") && !path.starts_with("lib/hw/") {
                return Err(MesaError::Invalid(format!("Library is outside the vendor 32-bit graphics directories: {path}")));
            }
            if !abis.iter().any(|abi| abi == "armeabi-v7a") || entry.elf_class != "ELF32" || entry.machine != "ARM" {
                return Err(MesaError::Integrity(format!("32-bit ABI metadata mismatch: {path}")));
            }
            has_32_bit = true;
        } else {
            return Err(MesaError::Invalid(format!("Library is outside the vendor graphics library directories: {path}")));
        }
    }

    if !has_32_bit || !has_64_bit {
        return Err(MesaError::Invalid("Mesa package must provide verified graphics libraries for both ARM32 and ARM64 under the vendor partition.".into()));
    }
    Ok(())
}

fn safe_archive_path(value: &str) -> Result<PathBuf, MesaError> {
    let path = Path::new(value);
    if value.is_empty()
        || value.contains('\\')
        || path.is_absolute()
        || path.components().any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(MesaError::Invalid(format!("Unsafe ZIP path: {value}")));
    }
    Ok(path.to_path_buf())
}

fn normalize(value: &str) -> String {
    value.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn validate_package_target(target: &PackageTarget, profile: &serde_json::Value) -> Result<(), MesaError> {
    if profile.get("image").and_then(|v| v.get("mount_point")).and_then(serde_json::Value::as_str) != Some("/vendor") {
        return Err(MesaError::Invalid("Device profile must target the /vendor partition.".into()));
    }
    let device = profile.get("target").and_then(|v| v.get("device")).and_then(serde_json::Value::as_str)
        .ok_or_else(|| MesaError::Invalid("Device profile has no target device.".into()))?;
    let soc = profile.get("target").and_then(|v| v.get("soc")).and_then(serde_json::Value::as_str)
        .ok_or_else(|| MesaError::Invalid("Device profile has no target SoC.".into()))?;
    let gpu = profile.get("target").and_then(|v| v.get("gpu")).and_then(serde_json::Value::as_str)
        .ok_or_else(|| MesaError::Invalid("Device profile has no target GPU.".into()))?;
    let codenames = profile.get("target").and_then(|v| v.get("codenames"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| MesaError::Invalid("Device profile has no supported device codenames.".into()))?;
    let matches_device = target.devices.iter().any(|candidate| {
        normalize(candidate) == normalize(device)
            || codenames.iter().filter_map(serde_json::Value::as_str)
                .any(|codename| normalize(candidate) == normalize(codename))
    });
    if !matches_device {
        return Err(MesaError::Invalid(format!(
            "Mesa package does not target {device} or its declared device codenames."
        )));
    }
    if !normalize(&target.soc).contains(&normalize(soc).chars().filter(|c| c.is_ascii_digit()).collect::<String>())
        && !normalize(soc).contains(&normalize(&target.soc))
    {
        return Err(MesaError::Invalid(format!("Mesa package SoC {} does not match {soc}.", target.soc)));
    }
    if !normalize(gpu).contains(&normalize(&target.gpu)) && !normalize(&target.gpu).contains(&normalize(gpu)) {
        return Err(MesaError::Invalid(format!("Mesa package GPU {} does not match {gpu}.", target.gpu)));
    }
    Ok(())
}


#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn put16(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    fn put32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn put64(bytes: &mut [u8], offset: usize, value: u64) {
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    // Tiny synthetic shared object used only by importer tests. It contains
    // a valid PT_LOAD/PT_DYNAMIC pair and a SONAME string, not Mesa code.
    fn synthetic_elf(is_64: bool) -> Vec<u8> {
        let strings = b"\0libmesa_fixture.so\0";
        let header_size = if is_64 { 64 } else { 52 };
        let ph_size = if is_64 { 56 } else { 32 };
        let dyn_entry_size = if is_64 { 16 } else { 8 };
        let ph_offset = header_size;
        let dynamic_offset = ph_offset + ph_size * 2;
        let dynamic_size = dyn_entry_size * 4;
        let strings_offset = dynamic_offset + dynamic_size;
        let total_size = strings_offset + strings.len();
        let mut bytes = vec![0u8; total_size];

        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = if is_64 { 2 } else { 1 };
        bytes[5] = 1;
        bytes[6] = 1;
        put16(&mut bytes, 16, 3); // ET_DYN
        put16(&mut bytes, 18, if is_64 { 183 } else { 40 });
        put32(&mut bytes, 20, 1);

        if is_64 {
            put64(&mut bytes, 32, ph_offset as u64);
            put16(&mut bytes, 52, 64);
            put16(&mut bytes, 54, ph_size as u16);
            put16(&mut bytes, 56, 2);
        } else {
            put32(&mut bytes, 28, ph_offset as u32);
            put16(&mut bytes, 40, 52);
            put16(&mut bytes, 42, ph_size as u16);
            put16(&mut bytes, 44, 2);
        }

        let load = ph_offset;
        let dynamic = ph_offset + ph_size;
        if is_64 {
            put32(&mut bytes, load, 1);
            put32(&mut bytes, load + 4, 5);
            put64(&mut bytes, load + 8, 0);
            put64(&mut bytes, load + 16, 0);
            put64(&mut bytes, load + 32, total_size as u64);
            put64(&mut bytes, load + 40, total_size as u64);
            put64(&mut bytes, dynamic, 2);
            put64(&mut bytes, dynamic + 8, dynamic_offset as u64);
            put64(&mut bytes, dynamic + 16, dynamic_offset as u64);
            put64(&mut bytes, dynamic + 32, dynamic_size as u64);
            put64(&mut bytes, dynamic + 40, dynamic_size as u64);
            let entries = [
                (5u64, strings_offset as u64),
                (10, strings.len() as u64),
                (14, 1),
                (0, 0),
            ];
            for (index, (tag, value)) in entries.into_iter().enumerate() {
                let offset = dynamic_offset + index * 16;
                put64(&mut bytes, offset, tag);
                put64(&mut bytes, offset + 8, value);
            }
        } else {
            put32(&mut bytes, load, 1);
            put32(&mut bytes, load + 4, 0);
            put32(&mut bytes, load + 8, 0);
            put32(&mut bytes, load + 16, total_size as u32);
            put32(&mut bytes, load + 20, total_size as u32);
            put32(&mut bytes, dynamic, 2);
            put32(&mut bytes, dynamic + 4, dynamic_offset as u32);
            put32(&mut bytes, dynamic + 8, dynamic_offset as u32);
            put32(&mut bytes, dynamic + 16, dynamic_size as u32);
            put32(&mut bytes, dynamic + 20, dynamic_size as u32);
            let entries = [
                (5u32, strings_offset as u32),
                (10, strings.len() as u32),
                (14, 1),
                (0, 0),
            ];
            for (index, (tag, value)) in entries.into_iter().enumerate() {
                let offset = dynamic_offset + index * 8;
                put32(&mut bytes, offset, tag);
                put32(&mut bytes, offset + 4, value);
            }
        }
        bytes[strings_offset..].copy_from_slice(strings);
        bytes
    }

    pub(crate) fn create_package_archive(path: &Path) {
        let system_prop = b"ro.hardware.egl=mesa\nro.hardware.vulkan=panvk\n";
        let paths = [
            "lib/egl/libEGL_mesa.so",
            "lib/egl/libGLESv1_CM_mesa.so",
            "lib/egl/libGLESv2_mesa.so",
            "lib/egl/libgallium_dri.so",
            "lib/hw/vulkan.panvk.so",
            "lib64/egl/libEGL_mesa.so",
            "lib64/egl/libGLESv1_CM_mesa.so",
            "lib64/egl/libGLESv2_mesa.so",
            "lib64/egl/libgallium_dri.so",
            "lib64/hw/vulkan.panvk.so",
        ];
        let files: Vec<_> = paths.iter().map(|name| {
            let is_64 = name.starts_with("lib64/");
            let data = synthetic_elf(is_64);
            serde_json::json!({
                "source_path": name,
                "destination": name,
                "size_bytes": data.len(),
                "sha256": format!("{:x}", Sha256::digest(&data)),
                "elf_class": if is_64 { "ELF64" } else { "ELF32" },
                "machine": if is_64 { "AArch64" } else { "ARM" },
                "soname": "libmesa_fixture.so",
                "needed": [],
                "runpath": null
            })
        }).collect();
        let metadata = serde_json::json!({
            "schema_version": 1,
            "package_id": "com.mesa.patcher",
            "name": "Synthetic Mesa package fixture",
            "version": "test",
            "target": {
                "devices": ["redmi-11-prime-4g", "poco-m5"],
                "soc": "MT6789",
                "gpu": "Mali-G57 MC2"
            },
            "abis": ["armeabi-v7a", "arm64-v8a"],
            "drivers": ["Panfrost", "PanVK"],
            "system_prop_sha256": format!("{:x}", Sha256::digest(system_prop))
        });
        let manifest = serde_json::json!({"schema_version": 1, "files": files});

        let output = File::create(path).unwrap();
        let mut zip = ZipWriter::new(output);
        let options = SimpleFileOptions::default();
        zip.start_file("mesa-patch.json", options).unwrap();
        zip.write_all(&serde_json::to_vec(&metadata).unwrap()).unwrap();
        zip.start_file("library-manifest.json", options).unwrap();
        zip.write_all(&serde_json::to_vec(&manifest).unwrap()).unwrap();
        zip.start_file("system.prop", options).unwrap();
        zip.write_all(system_prop).unwrap();
        for name in paths {
            zip.start_file(name, options).unwrap();
            zip.write_all(&synthetic_elf(name.starts_with("lib64/"))).unwrap();
        }
        zip.finish().unwrap();
    }

    fn write_profile(path: &Path) {
        let profile = serde_json::json!({
            "target": {
                "device": "POCO M5",
                "codenames": ["stone", "rock"],
                "soc": "MediaTek MT6789 / Helio G99",
                "gpu": "Arm Mali-G57 MC2"
            },
            "image": { "mount_point": "/vendor" }
        });
        fs::write(path, serde_json::to_vec(&profile).unwrap()).unwrap();
    }

    #[test]
    fn package_target_accepts_both_declared_device_codenames() {
        let profile = serde_json::json!({
            "target": {
                "device": "POCO M5",
                "codenames": ["stone", "rock"],
                "soc": "MediaTek MT6789 / Helio G99",
                "gpu": "Arm Mali-G57 MC2"
            },
            "image": { "mount_point": "/vendor" }
        });
        for codename in ["stone", "rock"] {
            let target = PackageTarget {
                devices: vec![codename.to_string()],
                soc: "MT6789".into(),
                gpu: "Mali-G57 MC2".into()
            };
            assert!(validate_package_target(&target, &profile).is_ok(), "{codename} should match");
        }
        let unsupported = PackageTarget {
            devices: vec!["unknown".into()],
            soc: "MT6789".into(),
            gpu: "Mali-G57 MC2".into()
        };
        assert!(validate_package_target(&unsupported, &profile).is_err());
    }

    #[test]
    fn imports_standard_package_and_github_actions_wrapper() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile.json");
        write_profile(&profile);

        let standard = temp.path().join("mesa-drivers-27.0.0-devel-android-universal.zip");
        create_package_archive(&standard);
        let output = temp.path().join("imported-standard");
        let report = import_patch_package(&standard, &output, &profile).unwrap();
        assert_eq!(report.library_count, 10);
        assert_eq!(report.package_id, "com.mesa.patcher");
        assert!(output.join("system.prop").is_file());

        let wrapper = temp.path().join("actions-artifact.zip");
        let mut outer = ZipWriter::new(File::create(&wrapper).unwrap());
        outer.start_file("mesa-drivers-27.0.0-devel-android-universal.zip", SimpleFileOptions::default()).unwrap();
        let mut inner = File::open(&standard).unwrap();
        std::io::copy(&mut inner, &mut outer).unwrap();
        outer.finish().unwrap();

        let wrapped_output = temp.path().join("imported-actions");
        let wrapped = import_patch_package(&wrapper, &wrapped_output, &profile).unwrap();
        assert_eq!(wrapped.library_count, 10);
        assert!(wrapped_output.join("library-manifest.json").is_file());
    }

    #[test]
    fn replaces_existing_package_only_after_new_package_is_verified() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile.json");
        write_profile(&profile);
        let package = temp.path().join("mesa-drivers-27.0.0-devel-android-universal.zip");
        create_package_archive(&package);
        let output = temp.path().join("active-package");

        import_patch_package(&package, &output, &profile).unwrap();
        fs::write(output.join("stale-marker"), b"old package").unwrap();

        import_patch_package(&package, &output, &profile).unwrap();

        assert!(output.join("system.prop").is_file());
        assert!(!output.join("stale-marker").exists());
    }

    #[test]
    fn refuses_to_replace_a_non_directory_package_destination() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile.json");
        write_profile(&profile);
        let package = temp.path().join("mesa-drivers-27.0.0-devel-android-universal.zip");
        create_package_archive(&package);
        let output = temp.path().join("active-package-file");
        fs::write(&output, b"keep me").unwrap();

        assert!(import_patch_package(&package, &output, &profile).is_err());
        assert_eq!(fs::read(&output).unwrap(), b"keep me");
    }

    #[test]
    fn rejects_package_for_another_device() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile.json");
        write_profile(&profile);
        let package = temp.path().join("mesa-drivers-27.0.0-devel-android-universal.zip");
        create_package_archive(&package);
        let wrong_profile = serde_json::json!({
            "target": {
                "device": "Other Phone",
                "soc": "Other SoC",
                "gpu": "Other GPU"
            }
        });
        let wrong = temp.path().join("wrong-profile.json");
        fs::write(&wrong, serde_json::to_vec(&wrong_profile).unwrap()).unwrap();
        assert!(import_patch_package(&package, temp.path().join("wrong-output"), &wrong).is_err());
    }
}


pub fn verify_imported_package(
    package_root: &Path,
    profile: &serde_json::Value,
) -> Result<PatchPackageReport, MesaError> {
    let metadata: PackageManifest =
        serde_json::from_reader(File::open(package_root.join("mesa-patch.json"))?)?;
    if metadata.schema_version != 1
        || metadata.package_id != EXPECTED_PACKAGE_ID
        || metadata.package_id.trim().is_empty()
        || metadata.name.trim().is_empty()
        || metadata.version.trim().is_empty()
    {
        return Err(MesaError::Invalid("Imported Mesa package metadata is invalid.".into()));
    }
    validate_package_target(&metadata.target, profile)?;

    if !metadata.abis.iter().any(|abi| abi == "arm64-v8a")
        || !metadata.abis.iter().any(|abi| abi == "armeabi-v7a")
        || !metadata.drivers.iter().any(|driver| driver == "Panfrost")
        || !metadata.drivers.iter().any(|driver| driver == "PanVK")
    {
        return Err(MesaError::Invalid("Imported Mesa package ABI or driver declarations are incomplete.".into()));
    }

    let properties = fs::read(package_root.join("system.prop"))?;
    if format!("{:x}", Sha256::digest(&properties)) != metadata.system_prop_sha256.to_ascii_lowercase() {
        return Err(MesaError::Integrity("Imported system.prop no longer matches its package hash.".into()));
    }
    let properties = std::str::from_utf8(&properties)
        .map_err(|_| MesaError::Invalid("Imported system.prop is not valid UTF-8.".into()))?;
    parse_graphics_properties(properties)?;

    let manifest_path = package_root.join("library-manifest.json");
    let manifest: PayloadManifest = serde_json::from_reader(File::open(&manifest_path)?)?;
    if manifest.schema_version != 1 || manifest.files.is_empty() {
        return Err(MesaError::Invalid("Imported payload manifest is invalid.".into()));
    }
    validate_manifest_layout(&manifest, &metadata.abis)?;
    let report = verify_payload_tree(package_root, &manifest_path)?;
    if report.verified_files != manifest.files.len() {
        return Err(MesaError::Integrity("Imported Mesa package did not pass full file verification.".into()));
    }
    Ok(PatchPackageReport {
        package_id: metadata.package_id,
        name: metadata.name,
        version: metadata.version,
        device_count: metadata.target.devices.len(),
        library_count: report.verified_files,
        verified_bytes: report.verified_bytes,
        abis: metadata.abis,
        drivers: metadata.drivers,
    })
}
