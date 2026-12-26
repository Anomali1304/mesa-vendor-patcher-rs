use crate::MesaError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsProperties {
    pub egl: String,
    pub vulkan: String,
}

pub fn parse_graphics_properties(input: &str) -> Result<GraphicsProperties, MesaError> {
    let mut egl = None;
    let mut vulkan = None;
    for (index, raw) in input.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let (key, value) = line.split_once('=').ok_or_else(|| MesaError::Invalid(format!("Malformed system.prop line {}.", index + 1)))?;
        let key = key.trim();
        let value = value.trim();
        match (key, value) {
            ("ro.hardware.egl", "mesa") if egl.replace(value.to_owned()).is_none() => {},
            ("ro.hardware.vulkan", "panvk") if vulkan.replace(value.to_owned()).is_none() => {},
            ("ro.hardware.egl", _) | ("ro.hardware.vulkan", _) => return Err(MesaError::Invalid(format!("Unsupported or duplicate graphics property on line {}.", index + 1))),
            _ => return Err(MesaError::Invalid(format!("Unexpected system property on line {}.", index + 1))),
        }
    }
    match (egl, vulkan) {
        (Some(egl), Some(vulkan)) => Ok(GraphicsProperties { egl, vulkan }),
        _ => Err(MesaError::Invalid("system.prop must define ro.hardware.egl=mesa and ro.hardware.vulkan=panvk exactly once.".into())),
    }
}

/// Merge the two supported Mesa graphics properties into a vendor build.prop.
/// Existing unrelated properties and comments are retained; duplicate graphics
/// keys are collapsed to one canonical entry.
pub fn merge_graphics_properties(
    original: &str,
    properties: &GraphicsProperties,
) -> Result<String, MesaError> {
    if properties.egl != "mesa" || properties.vulkan != "panvk" {
        return Err(MesaError::Invalid("Only Mesa EGL and PanVK Vulkan properties are supported.".into()));
    }

    let desired = [
        ("ro.hardware.egl", properties.egl.as_str()),
        ("ro.hardware.vulkan", properties.vulkan.as_str()),
    ];
    let mut seen = [false, false];
    let mut output = Vec::new();

    for line in original.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            output.push(line.to_owned());
            continue;
        }
        let Some((key, _)) = trimmed.split_once('=') else {
            output.push(line.to_owned());
            continue;
        };
        let key = key.trim();
        if let Some(index) = desired.iter().position(|(candidate, _)| *candidate == key) {
            if !seen[index] {
                output.push(format!("{}={}", desired[index].0, desired[index].1));
                seen[index] = true;
            }
        } else {
            output.push(line.to_owned());
        }
    }

    for (index, (key, value)) in desired.iter().enumerate() {
        if !seen[index] {
            output.push(format!("{key}={value}"));
        }
    }
    Ok(output.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_exact_mesa_properties() {
        let p = parse_graphics_properties("ro.hardware.egl=mesa\nro.hardware.vulkan=panvk\n").unwrap();
        assert_eq!(p.egl, "mesa");
        assert_eq!(p.vulkan, "panvk");
    }
    #[test]
    fn merges_properties_without_touching_unrelated_lines() {
        let input = "# vendor properties\nro.hardware.egl=mali\nro.debuggable=0\nro.hardware.egl=old\n";
        let properties = GraphicsProperties { egl: "mesa".into(), vulkan: "panvk".into() };
        let merged = merge_graphics_properties(input, &properties).unwrap();
        assert_eq!(merged.matches("ro.hardware.egl=").count(), 1);
        assert!(merged.contains("ro.hardware.egl=mesa"));
        assert!(merged.contains("ro.hardware.vulkan=panvk"));
        assert!(merged.contains("ro.debuggable=0"));
        assert!(merged.contains("# vendor properties"));
    }

    #[test]
    fn rejects_duplicate_keys() {
        assert!(parse_graphics_properties("ro.hardware.egl=mesa\nro.hardware.egl=mesa\nro.hardware.vulkan=panvk").is_err());
    }
}
