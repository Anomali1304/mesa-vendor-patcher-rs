# Build

## Requirements

- Rust stable (1.95 or newer)
- JDK 17
- Android SDK platform 35 and build-tools 35.0.0
- Android NDK 27.2.12479018
- Gradle 8.9

## Rust tests

From the repository root:

```sh
cargo test --locked --workspace
```

The host-side tests use synthetic package and EROFS fixtures. Real Mesa libraries are supplied only by user-imported packages and are not stored in this repository.

## Android APK

The GitHub Actions workflow:

1. Runs the Rust workspace tests.
2. Cross-compiles the Rust JNI library for `arm64-v8a`.
3. Stages the device integration profile into Android assets.
4. Builds the Release APK.
5. Verifies the APK contains the JNI library and device profile but no Mesa payload assets.
6. Signs the APK with an ephemeral key and verifies the signature.
7. Uploads the signed APK artifact.

The ephemeral key is regenerated for each workflow run. A new APK cannot update-install over an earlier build signed by a different ephemeral key; uninstall the earlier build first.

## Run the APK workflow

Open **Actions → Build Android APK → Run workflow** and select `main`.

The workflow does not fetch, mirror, or embed Mesa libraries. Users import `mesa-drivers-<Mesa-version>-android-universal.zip` from a Release asset or Actions artifact produced by `Anomali1304/mesa-poco-m5`.

The current device profile remains draft. Package import and validation are available, but patching remains blocked until the target firmware and all filesystem integration metadata are verified.
