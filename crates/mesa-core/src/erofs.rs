use crate::MesaError;
use fs_core::{BlockRead, FileDevice};
use fs_erofs::Filesystem;
use std::{path::Path, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErofsReport {
    pub block_size: u64,
    pub blocks: u64,
    pub root_nid: u64,
}

pub fn inspect_erofs(path: impl AsRef<Path>) -> Result<ErofsReport, MesaError> {
    let device = Arc::new(
        FileDevice::open(path.as_ref())
            .map_err(|error| MesaError::Invalid(format!("Cannot open EROFS image: {error}")))?,
    );
    let device: Arc<dyn BlockRead> = device;
    let filesystem = Filesystem::open(device)
        .map_err(|error| MesaError::Invalid(format!("EROFS validation failed: {error}")))?;
    let superblock = filesystem.superblock();
    let root = filesystem.root_inode()
        .map_err(|error| MesaError::Invalid(format!("EROFS root inode is invalid: {error}")))?;
    if !root.is_dir() {
        return Err(MesaError::Invalid("EROFS root inode is not a directory.".into()));
    }
    Ok(ErofsReport {
        block_size: superblock.block_size(),
        blocks: u64::from(superblock.blocks),
        root_nid: u64::from(superblock.root_nid),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs_erofs::mkfs::{build_image, Node, NodeMeta};
    use std::{collections::BTreeMap, io::Write};

    #[test]
    fn reads_a_rust_generated_erofs_image() {
        let root = Node::Dir {
            mode: 0o040755,
            entries: BTreeMap::new(),
            meta: NodeMeta::default(),
            xattrs: Vec::new(),
        };
        let image = build_image(root, 12).expect("fixture EROFS image should build");
        let mut file = tempfile::NamedTempFile::new().expect("temporary image file");
        file.write_all(&image).expect("write fixture image");
        let report = inspect_erofs(file.path()).expect("fixture should pass EROFS validation");
        assert_eq!(report.block_size, 4096);
        assert!(report.blocks > 0);
    }
}
