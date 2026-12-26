//! Raw EXT4 image formatting and validation primitives.
//!
//! This module deliberately builds into an app-private scratch image. It never
//! formats the selected source image and does not publish partially built data.

use crate::MesaError;
use fs_ext4::{
    block_io::FileDevice,
    mkfs::{self, DEFAULT_BLOCK_SIZE},
    Filesystem,
};
use std::{
    fs::{self, OpenOptions},
    path::Path,
    sync::Arc,
};

/// Create a fresh, full-size EXT4 filesystem image and reopen it for structural
/// validation. Tree population is layered on this primitive by the converter.
pub(crate) fn format_ext4_image(
    output: impl AsRef<Path>,
    size_bytes: u64,
) -> Result<u64, MesaError> {
    let output = output.as_ref();
    if size_bytes < 256 * 1024 {
        return Err(MesaError::Invalid(
            "EXT4 output partition is too small to format safely.".into(),
        ));
    }
    let file = if output.exists() {
        let existing = fs::metadata(output)?;
        if !existing.is_file() || existing.len() != 0 {
            return Err(MesaError::Invalid(
                "Refusing to format a non-empty existing output image.".into(),
            ));
        }
        OpenOptions::new().read(true).write(true).open(output)?
    } else {
        OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(output)?
    };
    file.set_len(size_bytes)?;
    file.sync_all()?;
    drop(file);

    let path = output
        .to_str()
        .ok_or_else(|| MesaError::Invalid("EXT4 output path is not valid UTF-8.".into()))?;
    let device = FileDevice::open_rw(path)
        .map_err(|error| MesaError::Invalid(format!("Cannot open EXT4 output for writing: {error}")))?;
    mkfs::format_filesystem(&device, None, None, size_bytes, DEFAULT_BLOCK_SIZE)
        .map_err(|error| MesaError::Invalid(format!("EXT4 format failed: {error}")))?;
    drop(device);

    let read_device = Arc::new(
        FileDevice::open(path)
            .map_err(|error| MesaError::Invalid(format!("Cannot reopen formatted EXT4: {error}")))?,
    );
    let filesystem = Filesystem::mount(read_device)
        .map_err(|error| MesaError::Integrity(format!("Formatted EXT4 failed mount validation: {error}")))?;
    let formatted_bytes = u64::from(filesystem.sb.blocks_count) * u64::from(filesystem.sb.block_size());
    if formatted_bytes == 0 || formatted_bytes > size_bytes {
        return Err(MesaError::Integrity(
            "EXT4 formatter reported an invalid filesystem size.".into(),
        ));
    }
    drop(filesystem);
    fs::File::open(output)?.sync_all()?;
    Ok(formatted_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_reopens_a_fresh_ext4_image() {
        let directory = tempfile::tempdir().expect("scratch directory");
        let output = directory.path().join("vendor.ext4.img");
        let bytes = 16 * 1024 * 1024;
        let formatted = format_ext4_image(&output, bytes).expect("format EXT4");
        assert!(formatted > 0);
        assert!(formatted <= bytes);
        assert_eq!(fs::metadata(output).expect("output metadata").len(), bytes);
    }

    #[test]
    fn refuses_to_overwrite_an_existing_image() {
        let directory = tempfile::tempdir().expect("scratch directory");
        let output = directory.path().join("existing.img");
        fs::write(&output, b"keep").expect("fixture");
        assert!(format_ext4_image(&output, 16 * 1024 * 1024).is_err());
        assert_eq!(fs::read(output).expect("read fixture"), b"keep");
    }
}
