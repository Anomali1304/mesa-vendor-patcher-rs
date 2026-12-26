# Device profiles

Profiles are firmware-specific safety contracts, not general filesystem adapters. The current POCO M5 profile describes a raw EROFS vendor-image baseline. Generic engine support for raw EXT4 conversion does not automatically make EXT4 an approved filesystem for this device.

The POCO M5 profile remains draft. Firmware identity, vendor paths, EGL/GLES and Vulkan loader behavior, dependency resolution, fs_config, ownership, modes, timestamps, SELinux labels, partition size, and recovery have not all been verified. The current development patch path can generate candidate images while profile gates remain incomplete; final profile approval and device validation are still outstanding. Do not treat candidate output as release-approved or safe to flash.
