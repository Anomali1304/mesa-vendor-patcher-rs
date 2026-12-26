# Documentation

Guides for users and contributors to Mesa Vendor Patcher.

## Guides

| Document | Preview |
|---|---|
| [Architecture](ARCHITECTURE.md) | How the Kotlin app, JNI bridge, Rust core, and device profiles fit together. |
| [Build guide](BUILD.md) | Build prerequisites and the Android APK workflow. |
| [Device compatibility](DEVICE.md) | POCO M5 hardware, tested Mesa runtime, and the separate vendor-image activation requirements. |
| [Implementation notes](IMPLEMENTATION.md) | Implementation overview and current feature behavior. |
| [Supported platforms](PLATFORMS.md) | Supported Android targets, ABIs, filesystems, and image containers. |
| [Safety](SAFETY.md) | Validation boundaries, image safety, and precautions before using output images. |
| [Online Driver Repository](driver-repository.md) | Repository manifest, package metadata, and publishing workflow. |

## Device profile

- [POCO M5 profile](../device_profiles/poco-m5.json) — machine-readable device profile and runtime verification record.

## Where to start

- **App users:** read [Device compatibility](DEVICE.md) and [Safety](SAFETY.md).
- **Building the app:** read the [Build guide](BUILD.md).
- **Contributors:** start with [Architecture](ARCHITECTURE.md) and [Implementation notes](IMPLEMENTATION.md).
