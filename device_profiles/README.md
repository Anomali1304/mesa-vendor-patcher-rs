# Device profiles

Profiles are firmware-specific safety contracts for the EROFS patch path. They are not general filesystem adapters. Every profile must declare only raw EROFS as its accepted container/filesystem combination and must not be marked verified merely because the SoC and GPU are known.

The POCO M5 profile remains draft. Firmware identity, vendor paths, EGL/GLES and Vulkan loader behavior, dependency resolution, fs_config, ownership, modes, timestamps, SELinux labels, partition size, and recovery have not all been verified. The Rust patch engine refuses to run while any gate is incomplete.
