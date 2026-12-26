# Supported platform

## Product

This repository ships one product: the Mesa Vendor Patcher Android APK. The Android interface is Kotlin, while image inspection, package validation, and image transformation are implemented in Rust. Gradle handles Android packaging.

## Current image compatibility

The current implementation accepts raw EROFS images and validates the filesystem before allowing the patch workflow to continue. The following formats are currently unsupported and rejected:

- EXT4 images.
- F2FS images.
- Android sparse image containers.
- Other filesystem formats or image wrappers.

There is no sparse conversion, alternate filesystem backend, or fallback patcher.

## Android workflow

- Uses Android's Storage Access Framework to select a vendor image and export the result.
- Copies the selected source into app-private temporary storage.
- Inspects and patches supported vendor images using `mesa-core`.
- Imports Mesa packages separately from user-selected ZIP files.
- Applies the device profile's firmware integration gates.
- Rebuilds and verifies a separate output image.
- Never modifies the selected source image and never flashes partitions.

## Package boundary

Mesa libraries, manifests, and `system.prop` are not embedded in the APK or stored in this repository. The user imports the canonical Mesa patch ZIP or a GitHub Actions artifact ZIP produced by the companion Mesa build repository.

## Build pipeline

GitHub Actions runs workspace tests, cross-compiles the Android JNI library for `arm64-v8a`, stages the device integration profile as an Android asset, builds a Release APK, checks package separation, signs the APK with an ephemeral key, verifies the signature, and uploads the APK artifact.

## Current limitations

The device profile remains draft until exact firmware destinations, loader behavior, linker namespaces, ownership/modes, xattrs, SELinux labels, and partition size are verified. Synthetic EROFS fixtures do not replace testing against a real target vendor image or a controlled device boot/rollback test.
