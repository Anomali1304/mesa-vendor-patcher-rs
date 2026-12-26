# Third-party notices

## Mesa graphics stack and driver reference

- [Mesa](https://www.mesa3d.org/) is the upstream open-source graphics stack and driver framework. Mesa and its components retain their upstream licenses.
- [riza220201/mesa-mobile](https://github.com/riza220201/mesa-mobile) is the Android-focused technical reference credited for the Panfrost/PanVK-on-MediaTek-KBASE work. Its README describes its source tree as Mesa 27.0.0-devel and documents its own implementation, test results, and device experience. Those results are attributable to that project and are not claims about this patcher or the separately built payload.
- [Anomali1304/mesa-mobile](https://github.com/Anomali1304/mesa-mobile) is the Mesa source fork used by the sibling Rock/Stone build pipeline. The exact Mesa version and commit for an imported package are recorded in that package's `mesa-patch.json`.
- [Anomali1304/mesa-poco-m5](https://github.com/Anomali1304/mesa-poco-m5) maintains the Android build configuration and produces the Mesa patch package consumed by this application.

## Project implementation

The Rust patcher and Kotlin Android application are original project components maintained in this repository. Android document selection uses the platform Storage Access Framework; no third-party document-picker crate is used.

## Rust EROFS implementation

The workspace depends on [rust-fs-erofs](https://github.com/antimatter-studios/rust-fs-erofs), published as the `rust-fs-erofs` crate. The selected release declares the MIT license and provides a separately maintained pure-Rust EROFS reader and writer. Consult the crate's license and dependency notices for the exact version resolved in a build.

## Rust filesystem foundation

The workspace also uses [rust-fs-core](https://github.com/antimatter-studios/rust-fs-core), published as the `rust-fs-core` crate under MIT.

## Supporting Rust dependencies

The workspace uses crates including `serde`, `serde_json`, `sha2`, `thiserror`, `tempfile`, `zip`, and `anyhow`. Consult the resolved dependency metadata and generated license inventory for the exact versions and licenses included in a build.

## Mesa payload licensing

Mesa libraries are distributed under the licenses applicable to Mesa and the individual components included in the build. The patcher imports the package as external data; it does not relicense Mesa or third-party driver code. Refer to the source repository and the license files included with the relevant upstream components before redistributing a package.
