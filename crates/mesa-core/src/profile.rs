use crate::MesaError;
use serde_json::Value;

/// Refuse device-specific image changes until firmware paths, loader behavior,
/// filesystem metadata, and SELinux labels have all been verified.
pub fn require_activated_profile(profile: &Value) -> Result<(), MesaError> {
    let mut missing = Vec::new();

    let allowed = profile.get("activation_allowed").and_then(Value::as_bool).unwrap_or(false);
    let status = profile.get("status").and_then(Value::as_str).unwrap_or("draft");
    if !allowed || status != "verified" {
        missing.push("profile approval/status");
    }

    let target = profile.get("target");
    let target_verified = ["device", "soc", "gpu"].iter().all(|key| {
        target.and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    });
    if !target_verified {
        missing.push("device/SoC/GPU identity");
    }
    let codenames_verified = target.and_then(|value| value.get("codenames"))
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty() && values.iter().all(|value| value.as_str().is_some_and(|name| !name.trim().is_empty())));
    if !codenames_verified {
        missing.push("device codenames");
    }

    if profile.get("image")
        .and_then(|value| value.get("mount_point"))
        .and_then(Value::as_str) != Some("/vendor")
    {
        missing.push("vendor partition mount point (/vendor)");
    }

    let image = profile.get("image");
    let firmware = image
        .and_then(|value| value.get("verified_firmware"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    if firmware.is_none() {
        missing.push("exact vendor firmware identity");
    }
    if image.and_then(|value| value.get("verified_filesystem")).and_then(Value::as_str) != Some("erofs") {
        missing.push("vendor filesystem verification (raw EROFS)");
    }

    let loader = profile.get("graphics_loader");
    for (key, label) in [
        ("egl_status", "EGL loader registration"),
        ("gles_status", "GLES loader registration"),
        ("vulkan_hal_status", "Vulkan HAL registration"),
    ] {
        if loader.and_then(|value| value.get(key)).and_then(Value::as_str) != Some("verified") {
            missing.push(label);
        }
    }

    let metadata = profile.get("metadata");
    for (key, label) in [
        ("fs_config_status", "fs_config metadata"),
        ("file_contexts_status", "SELinux file contexts"),
        ("selinux_status", "SELinux labels"),
        ("owner_mode_status", "file ownership and modes"),
    ] {
        if metadata.and_then(|value| value.get(key)).and_then(Value::as_str) != Some("verified") {
            missing.push(label);
        }
    }

    let gates_clear = profile
        .get("release_gates")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    if !gates_clear {
        missing.push("remaining device validation gates");
    }

    if !missing.is_empty() {
        return Err(MesaError::Invalid(format!(
            "Device profile is not fully verified. Patching remains locked; missing evidence: {}.",
            missing.join(", ")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verified_profile() -> Value {
        serde_json::json!({
            "status": "verified",
            "activation_allowed": true,
            "target": {
                "device": "POCO M5",
                "codenames": ["stone", "rock"],
                "soc": "Any supported SoC",
                "gpu": "Any supported GPU"
            },
            "image": {
                "verified_firmware": "poco-m5-vendor-firmware",
                "verified_filesystem": "erofs",
                "mount_point": "/vendor"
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
                "owner_mode_status": "verified"
            },
            "release_gates": []
        })
    }

    #[test]
    fn draft_poco_profile_cannot_enable_patching() {
        let profile: Value = serde_json::from_str(r#"{"status":"draft","activation_allowed":false}"#).unwrap();
        assert!(require_activated_profile(&profile).is_err());
    }

    #[test]
    fn activation_requires_every_firmware_and_metadata_gate() {
        assert!(require_activated_profile(&verified_profile()).is_ok());

        let mut inactive = verified_profile();
        inactive["activation_allowed"] = Value::Bool(false);
        assert!(require_activated_profile(&inactive).is_err());

        let mut incomplete = verified_profile();
        incomplete["release_gates"] = serde_json::json!(["Verify SELinux labels"]);
        assert!(require_activated_profile(&incomplete).is_err());
    }
}
