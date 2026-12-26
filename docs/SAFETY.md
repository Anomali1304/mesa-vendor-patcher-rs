# Safety gates

The current patch engine accepts raw EROFS images and rejects EXT4, F2FS, Android sparse containers, and other formats. Device profiles remain inactive until the exact target firmware and all integration metadata have been verified.

## Required profile evidence

- Exact device codename and firmware fingerprint.
- Raw EROFS filesystem identity and relevant geometry.
- Correct EGL/GLES and Vulkan loader registration for the target firmware.
- All DT_NEEDED dependencies resolved in the Android linker namespaces for both ABIs.
- Audited vendor destination paths.
- Correct fs_config ownership, modes, timestamps, and SELinux labels for every new file and directory.
- Verified image-size and partition constraints.
- Successful patch/reopen tests against representative vendor images and a tested recovery path.

## Runtime guarantees

- Only currently supported raw EROFS images are accepted by inspection and patch operations.
- Unsupported filesystem formats and Android sparse containers are rejected; no conversion fallback exists.
- The source image is never opened for writing.
- Output is staged separately and reopened before export.
- Payload hashes and ELF metadata are checked before overlay.
- Patched payload hashes and graphics properties are checked after rebuild.
- Unsupported nodes, xattrs, paths, or metadata fail closed.
- The application never flashes device partitions.

Synthetic test fixtures prove code paths only; they do not prove compatibility with a physical device firmware.
