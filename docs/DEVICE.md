# Device target: POCO M5

- Device: POCO M5
- SoC: MediaTek MT6789 (Helio G99)
- GPU: Mali-G57 MC2
- Mesa drivers: Panfrost (OpenGL ES) and PanVK (Vulkan)
- Build ABIs: ARM32 and ARM64

## Mesa build baseline

The pinned Mesa artifact was built for Android API 36 with vendor API 31, HIDL Graphics Mapper 4.0, and the Mali KBASE / Job Manager r32p1 interface. These are build inputs from the Mesa source repository, not proof that every POCO M5 ROM has an identical vendor interface.

## Candidate Mesa overlay layout

The Mesa package contains library trees under `lib/egl`, `lib/hw`, `lib64/egl`, and `lib64/hw`. The Rust patch engine reads destination paths from the imported package's library manifest, but it will not use them until the device profile contains verified metadata and loader evidence. These paths remain candidates only and are not approved for writing.

## Public vendor-tree evidence

The public [proprietary_vendor_xiaomi_rock repository](https://github.com/Asmodeus7999/proprietary_vendor_xiaomi_rock/tree/lineage-23.2) contains MT6789 vendor blobs and provides useful layout evidence:

- 32-bit Mali GLES: `proprietary/vendor/lib/egl/mt6789/libGLES_mali.so`
- 64-bit Mali GLES: `proprietary/vendor/lib64/egl/mt6789/libGLES_mali.so`
- 32-bit Mali Vulkan HAL: `proprietary/vendor/lib/hw/mt6789/vulkan.mali.so`
- 64-bit Mali Vulkan HAL: `proprietary/vendor/lib64/hw/mt6789/vulkan.mali.so`
- EGL configuration: [`proprietary/vendor/lib/egl/egl.cfg`](https://github.com/Asmodeus7999/proprietary_vendor_xiaomi_rock/blob/lineage-23.2/proprietary/vendor/lib/egl/egl.cfg), whose checked-in contents select `android` and `mali`.

This is evidence from a public LineageOS vendor-blob tree, not a verified dump of the exact firmware installed on a particular POCO M5. It does not establish that Mesa should be placed in the same nested directories, nor that changing the two requested properties alone is sufficient. Do not mark the candidate Mesa destinations as verified from this evidence alone.

## Android loader behavior

The Android platform documentation and AOSP loader source describe the standard suffix-based lookup:

- Vulkan tries `/vendor/lib/hw/vulkan.<ro.hardware.vulkan>.so` and the corresponding `/vendor/lib64/hw/` path, with `ro.board.platform` as a fallback key. See the [Android Vulkan implementation guide](https://source.android.com/docs/core/graphics/implement-vulkan).
- The EGL loader uses `ro.hardware.egl` as a driver suffix and supports vendor libraries named `libEGL_<suffix>.so`, `libGLESv1_CM_<suffix>.so`, and `libGLESv2_<suffix>.so` under the vendor EGL directories. See the [AOSP EGL loader source](https://android.googlesource.com/platform/frameworks/native/+/30f38dee686f50d3b1edb2ca96b8c90fe5e5038c/opengl/libs/EGL/Loader.cpp).

This makes the candidate Mesa filenames structurally consistent with the standard Android naming scheme. It does not prove that the target ROM uses the unmodified AOSP loader path. The MTK vendor tree also contains an `egl.cfg` selecting `mali` and board-specific `mt6789` directories. Treat runtime loader resolution and namespace visibility as ROM-specific validation items; successful image generation does not prove them.

## Required loader review

Before enabling image modification, resolve:

- How the target Android EGL loader consumes `ro.hardware.egl` and `egl.cfg`.
- How the target Vulkan loader resolves `ro.hardware.vulkan` and the `vulkan.<name>.so` HAL module.
- Whether MTK's `mt6789` subdirectory is part of the runtime module search path for both ABIs.
- Whether the Mesa package's EGL/GLES libraries, Gallium DRI library, and PanVK HAL match those loader expectations.
- Whether additional gralloc/mapper dependencies or configuration are required.

## Required firmware audit

Verify from the exact target firmware or an authoritative matching vendor tree:

- Confirm the target vendor filesystem and source image format from the exact firmware. The generic engine recognizes raw EROFS/EXT4 and Android sparse containers containing either filesystem; sparse inputs are expanded automatically. The current POCO M5 profile baseline lists EROFS only, so EXT4 conversion support must not be interpreted as profile approval.
- Existing 32-bit and 64-bit EGL, GLES, Vulkan HAL, and gralloc-related files.
- Android graphics loader configuration and vendor linker namespaces.
- Mesa shared-library dependencies and ELF class/machine for both ABIs.
- Required properties, if any, and their correct partition/configuration location.
- File ownership, mode, capabilities, fs_config, and SELinux file contexts.
- Filesystem size constraints and original image metadata.

No loader properties or SELinux labels are assumed here. In particular, do not copy Mali-specific properties or paths from the reference patcher.

## Activation status

The POCO M5 runtime is verified on-device: Mesa EGL/GLES, Gallium, Panfrost, and PanVK work, with OpenGL ES 3.2, Vulkan API 1.4.368, Mesa 27.0.0-devel (git-7b19d79da8), and the expected Mesa/PanVK runtime properties. The profile status is therefore `verified` for device runtime. Vendor-image integration remains a separate approval gate (`activation_allowed=false`): exact firmware identity, offline patch-and-reopen validation, dependency and loader integration in the target vendor image, filesystem metadata, partition constraints, and tested rollback must still be established before profile-based patch activation.
