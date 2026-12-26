# Mesa Vendor Patcher

A standalone Android application for applying imported Mesa Panfrost / PanVK driver packages to supported vendor images. It provides a guided workflow to inspect an image, validate a Mesa package, apply the selected integration, rebuild the image, verify the result, and export a separate output file.

The Android application layer is Kotlin; image processing, package validation, and patch operations are implemented in Rust. Mesa libraries and graphics properties are supplied separately by the user and are not bundled into the APK.

## Documentation

Start with the guides below. The [documentation index](docs/README.md) contains short descriptions and direct links to every guide.

- [Architecture](docs/ARCHITECTURE.md) — application structure and component responsibilities.
- [Build guide](docs/BUILD.md) — build requirements and APK workflow.
- [Device compatibility](docs/DEVICE.md) — POCO M5 runtime verification and firmware-specific integration status.
- [Implementation notes](docs/IMPLEMENTATION.md) — implementation details and current capabilities.
- [Supported platforms](docs/PLATFORMS.md) — platform and image-format support.
- [Safety](docs/SAFETY.md) — image handling, validation, and flashing precautions.
- [Online Driver Repository](docs/driver-repository.md) — catalog manifest and package publication.

## What it does

1. Select a vendor image through Android's Storage Access Framework.
2. Inspect the image and validate its filesystem structure.
3. Import a Mesa patch package from a ZIP file or GitHub Actions artifact ZIP.
4. Validate package identity, target, ABI coverage, hashes, ELF metadata, and graphics properties.
5. Check the device profile and firmware-specific integration requirements.
6. Apply the approved files and properties, rebuild the image, and verify the result.
7. Export the patched image as a separate file.

The source image is never modified, and the application does not flash device partitions. Importing a package does not by itself authorize patching an arbitrary image.

## Mesa patch package

The canonical package follows `mesa-drivers-<Mesa-version>-android-universal.zip` (package ID: `com.mesa.patcher`).

```text
mesa-drivers-<Mesa-version>-android-universal.zip
├── mesa-patch.json
├── library-manifest.json
├── system.prop
├── lib/
└── lib64/
```

- `mesa-patch.json`: package identity/version, Mesa source revision, target devices, SoC, GPU, ABIs, provenance, and system-property hash.
- `library-manifest.json`: library destinations, sizes, SHA-256 hashes, and ELF metadata.
- `system.prop`: graphics properties supplied by the package.
- `lib/` and `lib64/`: ARM32 and ARM64 Android driver libraries.

The importer accepts the canonical package ZIP and an outer ZIP wrapper containing that package, such as a downloaded GitHub Actions artifact. It validates the contents before making the package available to the patch workflow.

## Graphics version information

The imported package contains build-version metadata in `mesa-patch.json`. Version labels have different meanings:

| Version | Meaning |
|---|---|
| Mesa | Mesa release/development version read from the source tree's `VERSION` file |
| Panfrost | OpenGL driver built from that Mesa version and source commit |
| PanVK | Vulkan driver built from that same Mesa version and source commit |
| Mesa commit | Full Git commit identifying the exact Mesa source snapshot |
| Package | Version of the versioned Mesa driver package; independent of Mesa and driver versions |
| OpenGL ES | **3.2** on the tested POCO M5 runtime |
| Vulkan API | **1.4.368** on the tested POCO M5 runtime |
| OpenGL driver | **Panfrost** |
| Vulkan driver | **PanVK** |
| Runtime Mesa build | **27.0.0-devel** |
| Runtime Mesa Git ID | `7b19d79da8` (abbreviated ID reported by the runtime) |
| Vulkan `driverVersion` field | Not separately captured; do not infer it from API or Mesa version |

Panfrost and PanVK are Mesa drivers built from the same Mesa source tree. On the tested device, SurfaceFlinger reports **OpenGL ES 3.2 — Mesa 27.0.0-devel (git-7b19d79da8)** with the **Mali-G57 MC2 (Panfrost)** renderer. The device's Vulkan information page reports **Vulkan API 1.4.368**, and the configured Vulkan driver is **PanVK** (`ro.hardware.vulkan=panvk`).

The Vulkan API version is distinct from the Vulkan driver's `driverVersion` property. That property has not been separately captured, so the application and documentation must not present a guessed value. These runtime values describe the tested device configuration; package build provenance must still come from the imported package's `mesa-patch.json`.

For a complete build identity, use Mesa version + Panfrost version + PanVK version + full Mesa commit + package version. For runtime capability information, report the actual OpenGL ES API version, Vulkan API version, and driver identities observed on the device.

## Image compatibility

The engine recognizes **raw and Android sparse EROFS/EXT4 inputs**. EXT4 input is converted through a temporary EROFS bridge, and output can be built as EROFS or EXT4. Export supports both **Android sparse** (default) and **raw** containers, with filenames ending in `_sparse.img` or `_raw.img`. Sparse output uses Android sparse RAW and DONT_CARE chunks, preserving filesystem data while representing zero-filled blocks efficiently. Sparse input is validated and expanded automatically (maximum expanded size: 16 GiB). F2FS and unknown formats are rejected. Generic EXT4 support does not certify a device profile for EXT4 firmware.

## Development without vendor.img

A real target `vendor.img` is not required for generic Rust development or automated tests. The EROFS inspector and round-trip rebuild use generated filesystem fixtures, including checks for file contents, ownership, mode, timestamps, and SELinux xattrs.

This does not certify POCO M5 firmware compatibility. The current development patch path can generate candidate output images before final profile approval; those images are not firmware-certified and must not be treated as safe to flash. Exact vendor layout, graphics-loader integration, and required metadata still need validation against the target firmware. Synthetic tests are engine tests, not device-compatibility evidence.

## Device compatibility and safety

Device profiles describe firmware-specific integration requirements, including loader behavior, file destinations, ownership, modes, xattrs, SELinux labels, and partition constraints. The POCO M5 device runtime is verified (`status: verified`) based on repeated on-device tests of Mesa EGL/GLES, Gallium, Panfrost, and PanVK. Vendor-image integration approval remains separate and `activation_allowed=false` until the exact firmware-specific safety gates are complete.

A profile is an integration safety contract, not a substitute for testing the exact target firmware. SoC or GPU identity alone does not establish compatibility.

## Validation

The Rust package importer checks archive safety, path traversal, duplicate paths, symlinks, archive limits, required files, target/ABI declarations, SHA-256 integrity, and ELF metadata. Graphics properties are parsed and checked against the package contract.

SHA-256 verifies consistency against the included manifest; it does not establish publisher identity or cryptographic authenticity. Package-signature verification is not currently implemented. Obtain packages from a trusted project source.

## Architecture

| Component | Responsibility |
|---|---|
| `mesa-core` | Image inspection and transformation, package import, manifest/ELF validation, property parsing, device-profile gates, and output verification |
| `mesa-android` | JNI bridge between Android and Rust |
| `android/app` | Kotlin UI, SAF input/output, and background operations |
| `device_profiles/` | Firmware-specific integration rules and activation gates |

Mesa libraries and `system.prop` are not stored in this repository or bundled into the APK.

## Package distribution

The companion repository `Anomali1304/mesa-poco-m5` produces a versioned `mesa-drivers-<Mesa-version>-android-universal.zip` package. Users import that package from a Release asset or a GitHub Actions artifact ZIP. The companion repository `Anomali1304/mesa-poco-m5` publishes versioned Mesa driver ZIPs as GitHub Releases; `driver-repository/index.json` in this repository is the catalog consumed by the Android app and must point to the exact release asset, size, and SHA-256 checksum.

## Build and verification

The Android application ID is `com.mesa.patcher`.

The Android APK workflow runs Rust workspace tests, cross-compiles the Android JNI library, builds a Release APK, checks that Mesa payload assets are not embedded, signs the APK, verifies its signature, and uploads the artifact.

The signing key is ephemeral and regenerated for each workflow run. A later APK therefore cannot update-install over an earlier APK signed with a different key; uninstall the earlier build first.

A passing CI run verifies only the steps configured in that workflow. It does not establish that a physical device or ROM can safely use a patched image. Device-level patch, boot, graphics, and rollback testing remain separate requirements.

## Project scope

Mesa Vendor Patcher is an Android vendor-image patching application. It is not a driver source fork, ROM, kernel, firmware distribution, root solution, or one-click flasher. It does not promise compatibility with arbitrary devices merely because they use a Mali GPU.

Third-party code and dependencies retain their own licenses; see [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

## Online Driver Repository

The Android app reads the Panfrost + PanVK package catalog from [`driver-repository/index.json`](driver-repository/index.json). The manifest format and publication requirements are documented in [`docs/driver-repository.md`](docs/driver-repository.md). The catalog currently lists package `0.1.28` for Mesa `27.0.0-devel`, targeting Redmi 11 Prime 4G (`rock`) and POCO M5 (`stone`). Local ZIP import remains available alongside the online catalog.
