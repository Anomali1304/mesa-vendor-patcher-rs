//! Android JNI bridge. Android lifecycle and UI are owned by the Kotlin Activity;
//! all image inspection, package validation and EROFS patching logic remains in Rust.

#[cfg(target_os = "android")]
use jni::{
    objects::{JObject, JString, JValue},
    sys::jstring,
    JNIEnv,
};

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mesa_patcher_MainActivity_nativeInspectImage(
    mut env: JNIEnv,
    _activity: JObject,
    image_path: JString,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let path: String = env
            .get_string(&image_path)
            .map_err(|error| format!("JNI string error: {error}"))?
            .into();
        inspect_image_at(&path)
    }))
    .unwrap_or_else(|_| Err("Rust image inspector panicked.".to_owned()));

    let message = result.unwrap_or_else(|error| format!("Image inspection failed: {error}"));
    env.new_string(message)
        .map(|value| value.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mesa_patcher_MainActivity_nativePatchImage(
    mut env: JNIEnv,
    _activity: JObject,
    input_path: JString,
    output_path: JString,
    package_root: JString,
    profile_path: JString,
    target_filesystem: JString,
    output_format: JString,
    compression: JString,
    compression_level: jni::sys::jint,
    fixed_timestamp: JString,
    progress_listener: JObject,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let input: String = env.get_string(&input_path).map_err(|error| format!("JNI input path error: {error}"))?.into();
        let output: String = env.get_string(&output_path).map_err(|error| format!("JNI output path error: {error}"))?.into();
        let payload: String = env.get_string(&package_root).map_err(|error| format!("JNI patch package path error: {error}"))?.into();
        let profile: String = env.get_string(&profile_path).map_err(|error| format!("JNI profile path error: {error}"))?.into();
        let target_filesystem: String = env.get_string(&target_filesystem).map_err(|error| format!("JNI output filesystem error: {error}"))?.into();
        let output_format: String = env.get_string(&output_format).map_err(|error| format!("JNI output format error: {error}"))?.into();
        if output_format != "raw" && output_format != "sparse" { return Err("Unsupported output format.".to_owned()); }
        let compression_name: String = env.get_string(&compression).map_err(|error| format!("JNI compression error: {error}"))?.into();
        if compression_name != "lz4hc" && compression_name != "lz4" && compression_name != "none" {
            return Err("Unsupported EROFS compression method.".to_owned());
        }
        let fixed_timestamp_text: String = env.get_string(&fixed_timestamp).map_err(|error| format!("JNI timestamp error: {error}"))?.into();
        let fixed_timestamp = if fixed_timestamp_text.trim().is_empty() {
            None
        } else {
            let value = fixed_timestamp_text.parse::<u64>().map_err(|_| "Fixed UTC timestamp must be Unix seconds.".to_owned())?;
            if value > 253_402_300_799 {
                return Err("Fixed UTC timestamp is outside the supported range (year 9999).".to_owned());
            }
            Some(value)
        };
        let compression_level = if compression_name == "lz4hc" {
            let level = u8::try_from(compression_level).map_err(|_| "LZ4HC compression level must be between 1 and 12.".to_owned())?;
            if !(1..=12).contains(&level) { return Err("LZ4HC compression level must be between 1 and 12.".to_owned()); }
            level
        } else { 0 };
        let mut emit = |line: &str| {
            if let Ok(message) = env.new_string(line) {
                let _ = env.call_method(
                    &progress_listener,
                    "onProgress",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&message)],
                );
            }
        };
        let report = mesa_core::patch_vendor_image_with_output_options(&input, &output, &payload, &profile, &compression_name, compression_level, fixed_timestamp, &target_filesystem, &output_format, &mut emit)
            .map_err(|error| error.to_string())?;
        Ok::<String, String>(format!("Patched successfully · {} Mesa files · {} bytes written · EGL {} / Vulkan {}", report.overlaid_files, report.output_bytes, report.properties.egl, report.properties.vulkan))
    })).unwrap_or_else(|_| Err("Rust patch engine panicked; no output was exported.".to_owned()));
    let message = result.unwrap_or_else(|error| format!("Patch failed: {error}"));
    env.new_string(message).map(|value| value.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mesa_patcher_MainActivity_nativeImportPatch(
    mut env: JNIEnv,
    _activity: JObject,
    archive_path: JString,
    output_dir: JString,
    profile_path: JString,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let archive: String = env.get_string(&archive_path).map_err(|error| format!("JNI archive path error: {error}"))?.into();
        let output: String = env.get_string(&output_dir).map_err(|error| format!("JNI package directory error: {error}"))?.into();
        let profile: String = env.get_string(&profile_path).map_err(|error| format!("JNI profile path error: {error}"))?.into();
        let report = mesa_core::import_patch_package(&archive, &output, &profile).map_err(|error| error.to_string())?;
        Ok::<String, String>(format!("Imported · {} {} · {} libraries · {} MiB verified · {}", report.name, report.version, report.library_count, report.verified_bytes / (1024 * 1024), report.abis.join(" + ")))
    })).unwrap_or_else(|_| Err("Rust package importer panicked; no package was installed.".to_owned()));
    let message = result.unwrap_or_else(|error| format!("Import failed: {error}"));
    env.new_string(message).map(|value| value.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mesa_patcher_MainActivity_nativeVerifyImportedPatch(
    mut env: JNIEnv,
    _activity: JObject,
    package_root: JString,
    profile_path: JString,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let root: String = env.get_string(&package_root).map_err(|error| format!("JNI package path error: {error}"))?.into();
        let profile: String = env.get_string(&profile_path).map_err(|error| format!("JNI profile path error: {error}"))?.into();
        let profile: serde_json::Value = serde_json::from_reader(std::fs::File::open(profile).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
        let report = mesa_core::verify_imported_package(std::path::Path::new(&root), &profile).map_err(|error| error.to_string())?;
        Ok::<String, String>(format!("Imported · {} {} · {} libraries · {} MiB verified · {}", report.name, report.version, report.library_count, report.verified_bytes / (1024 * 1024), report.abis.join(" + ")))
    })).unwrap_or_else(|_| Err("Rust package verifier panicked.".to_owned()));
    let message = result.unwrap_or_else(|error| format!("Package verification failed: {error}"));
    env.new_string(message).map(|value| value.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[cfg(target_os = "android")]
fn inspect_image_at(path: &str) -> Result<String, String> {
    let report = mesa_core::inspect_image(path).map_err(|error| error.to_string())?;
    let size_mib = report.size_bytes as f64 / (1024.0 * 1024.0);
    if report.kind == mesa_core::ImageKind::AndroidSparse {
        return Ok(format!(
            "Android sparse image recognized · {:.2} MiB · filesystem detection and expansion will run during patching.",
            size_mib
        ));
    }
    match report.kind {
        mesa_core::ImageKind::RawErofs => {
            let erofs = mesa_core::inspect_erofs(path).map_err(|error| error.to_string())?;
            Ok(format!(
                "EROFS validated · {:.2} MiB · block size {} · {} blocks · root NID {}.",
                size_mib, erofs.block_size, erofs.blocks, erofs.root_nid
            ))
        }
        mesa_core::ImageKind::RawExt4 => Ok(format!(
            "EXT4 signature recognized · {:.2} MiB · full filesystem validation is not enabled yet.",
            size_mib
        )),
        mesa_core::ImageKind::AndroidSparse => Ok(format!(
            "Android sparse image recognized · {:.2} MiB.",
            size_mib
        )),
    }
}

/// Kept available to host-side tests and tools without loading Android APIs.
#[cfg(not(target_os = "android"))]
pub fn migration_preview() -> &'static str {
    "Mesa Vendor Patcher · Kotlin Android UI + Rust JNI core"
}

#[cfg(test)]
mod tests {
    #[test]
    fn android_bridge_crate_is_buildable_on_host() {
        assert!(super::migration_preview().contains("Rust JNI"));
    }
}
