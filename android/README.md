# Android application

The APK uses a Kotlin Android Activity with a Rust JNI engine. Gradle handles Android packaging.

- Application ID: `com.mesa.patcher`
- Minimum API: 26
- Compile/target API: 35
- Native ABI: `arm64-v8a`
- Native library: `libmesa_vendor_patcher.so`

The image engine recognizes raw and Android sparse EROFS/EXT4 inputs. EXT4 input is converted through a temporary EROFS bridge; output can be EROFS or a newly rebuilt EXT4 image. Android sparse containers containing EROFS or EXT4 are detected, validated, and expanded automatically; F2FS and unknown formats are rejected. Mesa patch packages are imported separately by the user; Mesa libraries and `system.prop` are not bundled as APK assets.

The Android workflow stages the device integration profile, runs the Rust workspace tests, builds a Release APK, and signs it with a persistent keystore supplied through GitHub Actions Secrets. Manual runs can publish either a signed APK artifact or a GitHub Release. Keep the same keystore for every build: changing the signing key prevents Android from installing the new APK as an update. Configure `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, and `ANDROID_KEY_PASSWORD` in the repository Actions Secrets before running the workflow. The workflow uses its monotonically increasing GitHub Actions run number as `versionCode` and the supplied `version_name` as `versionName`. The current development patch path permits candidate-image generation before final profile approval. Such output is not firmware-certified and must not be treated as safe to flash.
