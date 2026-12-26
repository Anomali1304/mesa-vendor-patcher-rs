# Supported platform

## Product

This repository ships one product: the Mesa Vendor Patcher Android APK. The Android interface is Kotlin, while image inspection, package validation, and image transformation are implemented in Rust. Gradle handles Android packaging.

## Current image compatibility

The current implementation recognizes raw and Android sparse EROFS/EXT4 images. EXT4 input is converted to a temporary EROFS bridge for the common patch pipeline; output can be rebuilt as EROFS or converted to a new EXT4 image. Android sparse containers containing EROFS or EXT4 are detected, validated, and expanded automatically; F2FS and unknown formats are rejected. Generic EXT4 conversion does not certify a device profile for EXT4 firmware.

## Android workflow

- Uses Android's Storage Access Framework to select a vendor image and export the result.
- Copies the selected source into app-private temporary storage.
- Inspects and patches raw or Android sparse EROFS/EXT4 images using `mesa-core`; EXT4 input uses an internal EROFS bridge.
- Imports Mesa packages separately from user-selected ZIP files.
- Checks package/device profile data; final profile activation is bypassed by the current development patch path, so generated images remain unapproved candidates.
- Rebuilds and verifies a separate output image.
- Never modifies the selected source image and never flashes partitions.

## Package boundary

Mesa libraries, manifests, and `system.prop` are not embedded in the APK or stored in this repository. The user imports the canonical Mesa patch ZIP or a GitHub Actions artifact ZIP produced by the companion Mesa build repository.

## Build pipeline

GitHub Actions runs workspace tests, cross-compiles the Android JNI library for `arm64-v8a`, stages the device integration profile as an Android asset, builds a Release APK, checks package separation, signs the APK with an ephemeral key, verifies the signature, and uploads the APK artifact.

## Current limitations

The device profile remains draft. The development patch path currently allows candidate output generation without final profile approval; candidate images are not firmware-certified. Exact firmware destinations, loader behavior, linker namespaces, ownership/modes, xattrs, SELinux labels, and partition size still require verification. Synthetic fixtures do not replace testing against a real target vendor image or a controlled device boot/rollback test.
