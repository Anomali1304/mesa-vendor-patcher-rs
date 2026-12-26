# Implementation status

This document distinguishes implemented application/engine behavior from device integration that remains gated. Passing a host test does not establish that a physical device can safely boot or use the result.

## Application and engine capabilities

| Area | Current implementation status |
|---|---|
| Android application UI | Kotlin application with staged vendor-image workflow |
| Image format | Raw and Android sparse EROFS/EXT4 inputs; raw or Android sparse output (sparse default), with sparse encoding/expansion validated in Rust |
| Image inspection | Raw filesystem signatures and sparse container/chunk validation through Rust JNI; full EROFS validation in the patch pipeline |
| Package import | Versioned `mesa-drivers-<Mesa-version>-android-universal.zip` and Actions artifact ZIP wrapper |
| Archive safety | Path traversal, duplicate path, symlink, size, and entry-count checks |
| Package validation | Package JSON, target, ABI, required-file, and manifest checks |
| Integrity | SHA-256 verification for system properties and expected Mesa libraries |
| ELF validation | ELF32/ELF64, machine, SONAME, DT_NEEDED, and RUNPATH checks |
| Package persistence | Imported package persisted and re-verified between launches |
| Image processing | Filesystem tree traversal, streamed file staging, xattr/hardlink handling, and image rebuild |
| Property handling | Graphics-property parsing and vendor build.prop merge |
| Profile overlay | Ownership, mode, timestamps, SELinux, and additional xattr handling |
| Output verification | Reopen rebuilt EROFS and verify expected payload hashes/properties |
| Export | SAF export after successful patch operation |
| APK separation | Mesa libraries and system.prop are not bundled as APK payload assets |

## Current image-format boundary

The engine recognizes raw and Android sparse EROFS/EXT4 inputs. EXT4 input is converted to a temporary EROFS bridge before patching. Output filesystem can be EROFS or EXT4, and the output container can be Android sparse (default) or raw. Sparse exports use RAW and DONT_CARE chunks; filenames carry `_sparse` or `_raw` before `.img`. Sparse inputs are expanded automatically after validation; F2FS and unknown formats are rejected. Generic EXT4 conversion support does not mean the POCO M5 device profile has been verified for EXT4 firmware.

## Device integration gates

The device profile remains draft and `activation_allowed=false`. The development patch path currently permits creation of candidate output images without final profile approval; such output is not firmware-certified and must not be treated as safe to flash. The following must be verified before release approval:

- Exact device and firmware identity.
- Graphics loader registration and selection behavior.
- Correct EGL/GLES/Vulkan destination paths.
- Filesystem metadata and partition-specific constraints.
- Ownership, file modes, timestamps, and SELinux labels.
- Required vendor dependencies and linker namespace visibility.
- Output image size and partition fit.
- Controlled device patch, boot, graphics, and rollback tests.

Importing a package must not activate a profile or bypass these gates.

## CI validation versus device validation

CI validates the Rust workspace, Android cross-compilation, APK packaging, payload separation, and APK signing steps configured in the workflow. It does not constitute a physical-device graphics test or a target-firmware patch-and-rollback test.

The ephemeral APK signing key changes between workflow runs, so a later APK cannot update-install over an earlier APK signed by another run; uninstall the previous build first.

## Remaining work

- Verify target firmware identity and loader behavior for each intended device profile.
- Confirm exact library placement and all runtime dependencies for the selected ROM.
- Complete filesystem metadata, SELinux, and partition-size validation.
- Perform controlled device patch, boot, EGL/GLES, Vulkan, stability, and rollback tests.
- Add reproducible test reports before making compatibility or performance claims.
