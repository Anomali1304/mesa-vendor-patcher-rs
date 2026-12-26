# Safety gates

The image inspector recognizes raw EROFS/EXT4 images and Android sparse containers containing either filesystem. Sparse headers, chunk boundaries, output size, chunk CRCs, and optional image checksum are validated before temporary expansion; F2FS and unknown formats are rejected. EXT4 input is bridged through EROFS, and output may be rebuilt as EROFS or EXT4. The current development patch path bypasses final profile approval to permit candidate-image generation. A draft profile does not certify the resulting image for flashing or device use.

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

- Raw and Android sparse EROFS/EXT4 inputs are recognized; sparse input is expanded into a temporary raw image, and EXT4 input is converted through a temporary EROFS image.
- Output can be EROFS or a newly formatted EXT4 image; Android sparse EROFS/EXT4 containers are automatically expanded; unknown formats are rejected.
- The source image is never opened for writing.
- Output is staged separately and reopened before export.
- Payload hashes and ELF metadata are checked before overlay.
- Patched payload hashes and graphics properties are checked after rebuild.
- Unsupported nodes, xattrs, paths, or metadata fail closed.
- The application never flashes device partitions.
- Development output generation is not equivalent to profile approval or firmware/device validation.

Synthetic test fixtures prove code paths only; they do not prove compatibility with a physical device firmware.
