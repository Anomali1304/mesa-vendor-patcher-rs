# Device profiles

Profiles are firmware-specific safety contracts, not general filesystem adapters. The current POCO M5 profile describes a raw EROFS vendor-image baseline. Generic engine support for raw EXT4 conversion does not automatically make EXT4 an approved filesystem for this device.

The POCO M5 device runtime is verified: Mesa EGL/GLES, Gallium, Panfrost, and PanVK have been tested on-device. The profile records the observed OpenGL ES 3.2 and Vulkan API 1.4.368 runtime. Vendor-image integration approval remains separate and is still locked (`activation_allowed=false`) until the exact firmware layout, offline patch-and-reopen workflow, dependency and loader integration, filesystem metadata, partition constraints, and rollback are verified. Candidate images are not release-approved or safe to flash.
