# Architecture

## Product boundary

The APK contains the Kotlin Android interface, Rust JNI engine, and device-profile data required for firmware compatibility and safety checks. Mesa shared libraries and graphics properties are not bundled into the APK.

Mesa is distributed separately as `mesa-drivers-<Mesa-version>-android-universal.zip`. A GitHub Actions artifact ZIP may wrap exactly one canonical package; the importer validates and extracts the same package format in either case.

## Image compatibility

The current implementation accepts raw EROFS images. The inspector validates the EROFS superblock and filesystem before processing. EXT4, F2FS, Android sparse containers, and other formats are currently unsupported and rejected. This describes the present input-format boundary; the application's purpose is vendor-image patching.

## Development without a target vendor image

The generic Rust EROFS reader, inspector, and round-trip rebuild are developed and tested independently of the POCO M5 device profile. Unit tests generate small EROFS fixtures, so a real `vendor.img` is not required to compile the workspace, run the generic engine tests, or improve filesystem handling.

Device-specific Mesa overlay remains separately gated. The POCO M5 profile must not be marked verified, and patching must not be enabled, merely because synthetic fixtures pass. A real target image is needed only for final firmware-specific integration checks such as destination layout, loader registration, filesystem metadata, SELinux labels, and partition-size validation.

## Workspace

- `crates/mesa-core`: image inspection/transformation, package ZIP import, archive safety, JSON validation, SHA-256 and ELF verification, graphics-property parsing, device-profile validation, and post-build verification.
- `crates/mesa-android`: JNI bridge for image inspection, package import, and vendor-image patching.
- `android/app`: Kotlin Android UI, SAF file selection/export, background operations, and system colors.
- `device_profiles/`: firmware-specific vendor-image integration metadata.
- Mesa patch packages are external inputs imported by the user; no Mesa payload is stored in this repository or bundled into the APK.

## Package format

```text
mesa-drivers-<Mesa-version>-android-universal.zip
├── mesa-patch.json
├── library-manifest.json
├── system.prop
├── lib/
└── lib64/
```

The package manifest declares package version, upstream Mesa version and exact Git commit/ref, target devices, SoC, GPU, ABIs, drivers, provenance, and the SHA-256 of `system.prop`. The library manifest declares each shared library's source path, destination, size, SHA-256, ELF class, machine, SONAME, DT_NEEDED entries, and RUNPATH.

The importer accepts the versioned `mesa-drivers-<Mesa-version>-android-universal.zip` package or a GitHub Actions artifact ZIP containing exactly one such package. It extracts to a temporary app-private directory, rejects unsafe paths/symlinks/duplicates/oversized entries, validates package compatibility against the device profile, verifies all required ELF libraries, and only then replaces the active imported package.

## Image patching pipeline

1. Copy the selected source image into app-private temporary storage.
2. Reject the input unless it is a raw EROFS image and its superblock/filesystem structure validates.
3. Import a patch ZIP and verify package metadata, device target, ABI coverage, property hash, library hashes, and ELF metadata.
4. Load the device profile and require its activation and firmware/metadata gates to pass.
5. Read the EROFS tree, preserve source metadata, merge graphics properties, and overlay profile-approved files.
6. Rebuild to a separate temporary EROFS image, reopen it, and verify the output.
7. Export the completed image to a user-selected document URI.

The source image and device partitions are never modified. No partition flashing is implemented.
