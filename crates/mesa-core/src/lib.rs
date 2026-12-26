//! Independent Rust foundation for Mesa Vendor Patcher.
//!
//! This crate owns input inspection, payload integrity checks, and graphics
//! property validation. Android integration and EROFS transformation are
//! deliberately separate layers.

mod image;
mod erofs;
mod ext4;
mod convert_ext4;
mod elf;
mod manifest;
mod rebuild;
mod properties;
mod profile;
mod patch;
mod package;

pub use image::{create_sparse_image, expand_sparse_image, inspect_image, ImageKind, ImageReport};
pub use erofs::{inspect_erofs, ErofsReport};
pub use elf::{inspect_elf, ElfInfo};
pub use manifest::{verify_payload_tree, PayloadEntry, PayloadManifest, PayloadReport};
pub use rebuild::{rebuild_erofs, RebuildReport};
pub use properties::{merge_graphics_properties, parse_graphics_properties, GraphicsProperties};
pub use profile::require_activated_profile;
pub use patch::{patch_vendor_image, patch_vendor_image_with_options, patch_vendor_image_with_progress, patch_vendor_image_with_target_options, patch_vendor_image_with_output_options, PatchReport};
pub use package::{import_patch_package, verify_imported_package, PatchPackageReport};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MesaError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Manifest error: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("Invalid input: {0}")]
    Invalid(String),
    #[error("Payload integrity failure: {0}")]
    Integrity(String),
}
