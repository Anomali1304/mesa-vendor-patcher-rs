use crate::{inspect_elf, MesaError};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs::File, path::{Path, PathBuf}};

#[derive(Debug, Deserialize)]
pub struct PayloadManifest {
    pub schema_version: u32,
    pub files: Vec<PayloadEntry>,
}

#[derive(Debug, Deserialize)]
pub struct PayloadEntry {
    pub source_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub destination: String,
    pub elf_class: String,
    pub machine: String,
    pub soname: String,
    pub needed: Vec<String>,
    pub runpath: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadReport {
    pub verified_files: usize,
    pub verified_bytes: u64,
}

pub fn verify_payload_tree(root: impl AsRef<Path>, manifest_path: impl AsRef<Path>) -> Result<PayloadReport, MesaError> {
    let manifest: PayloadManifest = serde_json::from_reader(File::open(manifest_path)?)?;
    if manifest.schema_version != 1 || manifest.files.is_empty() {
        return Err(MesaError::Invalid("Unsupported or empty library manifest.".into()));
    }
    let root = root.as_ref().canonicalize()?;
    let mut bytes = 0u64;
    let mut sources = HashSet::new();
    let mut destinations = HashSet::new();
    for entry in &manifest.files {
        if !sources.insert(entry.source_path.as_str()) || !destinations.insert(entry.destination.as_str()) {
            return Err(MesaError::Invalid("Payload manifest contains duplicate paths.".into()));
        }
        let relative = safe_relative(&entry.source_path)?;
        let file_path = root.join(relative);
        let canonical = file_path.canonicalize()?;
        if !canonical.starts_with(&root) {
            return Err(MesaError::Integrity(format!("Payload path escapes root: {}", entry.source_path)));
        }
        let metadata = canonical.metadata()?;
        if !metadata.is_file() || metadata.len() != entry.size_bytes {
            return Err(MesaError::Integrity(format!("Payload size/type mismatch: {}", entry.source_path)));
        }
        let data = std::fs::read(&canonical)?;
        let digest = format!("{:x}", Sha256::digest(&data));
        if digest != entry.sha256.to_ascii_lowercase() {
            return Err(MesaError::Integrity(format!("Payload SHA-256 mismatch: {}", entry.source_path)));
        }
        let elf = inspect_elf(&data)?;
        if elf.elf_class != entry.elf_class || elf.machine != entry.machine {
            return Err(MesaError::Integrity(format!("Payload ELF ABI mismatch: {}", entry.source_path)));
        }
        if elf.soname.as_deref() != Some(entry.soname.as_str())
            || elf.needed != entry.needed
            || elf.runpath != entry.runpath
        {
            return Err(MesaError::Integrity(format!("Payload ELF dynamic metadata mismatch: {}", entry.source_path)));
        }
        safe_relative(&entry.destination)?;
        bytes = bytes.checked_add(metadata.len()).ok_or_else(|| MesaError::Invalid("Payload byte count overflow.".into()))?;
    }
    Ok(PayloadReport { verified_files: manifest.files.len(), verified_bytes: bytes })
}

fn safe_relative(value: &str) -> Result<PathBuf, MesaError> {
    let path = Path::new(value);
    if value.is_empty() || path.is_absolute() || path.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err(MesaError::Invalid(format!("Unsafe relative path: {value}")));
    }
    Ok(path.to_path_buf())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal() {
        assert!(safe_relative("../escape").is_err());
        assert!(safe_relative("/absolute").is_err());
    }
}
