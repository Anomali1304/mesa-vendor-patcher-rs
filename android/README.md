# Android application

The APK uses a Kotlin Android Activity with a Rust JNI engine. Gradle handles Android packaging.

- Application ID: `com.mesa.patcher`
- Minimum API: 26
- Compile/target API: 35
- Native ABI: `arm64-v8a`
- Native library: `libmesa_vendor_patcher.so`

The current image-processing implementation accepts raw EROFS images. EXT4, F2FS, Android sparse containers, and other formats are not yet supported and are rejected. Mesa patch packages are imported separately by the user; Mesa libraries and `system.prop` are not bundled as APK assets.

The Android workflow stages the device integration profile, builds a Release APK, signs it with an ephemeral key, verifies the signature, and uploads the APK artifact. Patching remains gated by the profile's exact-firmware and metadata verification status.
