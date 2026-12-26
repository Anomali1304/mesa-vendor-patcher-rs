# Driver Repository manifest

The Android app reads the official catalog from `driver-repository/index.json` on the default branch.

## Schema version 1

Top-level fields:
- `schema_version`: integer, currently `1`.
- `catalog_version`: human-readable catalog revision.
- `updated_at`: ISO-8601 date or timestamp.
- `stack`: fixed driver stack; currently Mesa Panfrost + PanVK.
- `target_family`: supported GPU family labels.
- `packages`: array of published ZIP packages. An empty array means no package is currently published.

Each package entry must include:
```json
{
  "id": "mesa-rock-stone",
  "name": "Mesa Panfrost + PanVK",
  "version": "0.1.27",
  "description": "Mesa userspace drivers for supported Mali devices.",
  "changelog": "Release notes.",
  "abi": ["armeabi-v7a", "arm64-v8a"],
  "targets": ["MediaTek Helio G99", "Mali-G57 MC2", "Rock / Stone"],
  "file_size_bytes": 68157440,
  "sha256": "64-character-lowercase-hex-digest",
  "download_url": "https://github.com/OWNER/REPOSITORY/releases/download/TAG/package.zip",
  "minimum_patcher_version": "1.0.0",
  "maintainer": "Package maintainer",
  "source_url": "https://github.com/OWNER/REPOSITORY"
}
```

Do not publish placeholder checksums, invented package metadata, or download URLs that do not resolve to the exact ZIP. The app must verify SHA-256 and the native ZIP importer must validate package contents before patching.

Only publish packages that explicitly support the Panfrost + PanVK stack and their listed targets. Do not add unrelated Turnip or VirGL entries.
