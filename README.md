# Sirius Asset Updater

A Rust resource downloader and exporter for **BanG Dream! Our Notes**. Derived from
[Haruki-Sekai-Asset-Updater](https://github.com/Team-Haruki/Haruki-Sekai-Asset-Updater),
with game-specific providers and a standalone implementation. Haruki's MIT attribution
is retained in [LICENSE](LICENSE); see [sources](docs/SOURCES.md). This is an unofficial project.

## Features

- Consume version-pinned snapshots from Sirius API Proxy; validate freshness, identity and CDN scope.
- Download Addressables catalogs and optional remote assets with bounded concurrency and retries; a new
  resource version downloads only the files that changed.
- Decode encrypted Unity bundle prefixes; preserve plain bundles and CRI containers.
- Reuse verified ciphertext caches and publish complete downloads atomically with SHA-256 receipts.
- Export Unity objects, sprites, Live2D models and motions, inline/SplitAcb audio, the structure of
  interactive music and USM color/alpha video offline.
- Write images as PNG, WebP, JPEG, BMP or TGA, audio as WAV, FLAC or MP3 and video as MKV or MP4.
- Validate decoded outputs, exact ADX sample counts and complete video frame counts.
- Publish verified exports to local or S3 storage, as immutable trees or under readable keys that are
  updated in place.
- Run as an authenticated job service with a durable queue, shared limits and completion notices.

The version of this application is independent of the versions of the game client, its protocol and
its resources. Besides the commands below, `serve` runs an [authenticated job
service](docs/JOB_SERVICE.md).

The updater deliberately does not schedule work: a command or an HTTP request starts every download
and export. Let Sirius API Proxy or an external scheduler [trigger
updates](docs/UPDATE_TRIGGERS.md). The updater does not manage game accounts.

## Regions

Configure `region: jp`, `hk`, `en` or `kr`; `cn` is reserved and currently rejected before
network activity. CLI configurations select one region; the job service accepts regional profiles. JP retains its existing functionality; Global
supports verified server discovery/version queries and asset download, verification and export
from schema-3 snapshots, with anonymous CDN roots and optional localized catalogs. Global
download, verification and export were verified live against the production CDNs: a full `hk`
catalog and `en`/`kr` selections. SDK login is not implemented.

The updater needs a Sirius API Proxy with the same region, platform, client and protocol version.
For Global regions the proxy must serve schema-3 snapshots, which means that its `resource_snapshot`
section is configured; with `regional_routes: true` it must also have routes for that region. See
[region support and upgrade instructions](docs/REGIONS.md) before you deploy the two services.

## Quick start

Extract a release archive, or build with Rust 1.96 or later:

```sh
cargo build --release --locked
cp sirius-asset-config.example.yaml sirius-asset-config.yaml
# Supply the secrets referenced by your configuration.
./target/release/sirius-asset-updater check
./target/release/sirius-asset-updater probe
./target/release/sirius-asset-updater
# Release archive: ./sirius-asset-updater (sirius-asset-updater.exe on Windows)
```

`SIRIUS_ASSET_CONFIG_PATH` overrides the configuration path; alternatively
`SIRIUS_ASSET_CONFIG_URI=opendal://fs|s3/KEY` reads it (bounded to 1 MiB) from a local-root or S3
backend described by typed `SIRIUS_ASSET_CONFIG_SOURCE__*` variables with environment-referenced
credentials (see [REMOTE_CONFIG.md](docs/REMOTE_CONFIG.md); setting both is an error).
`SIRIUS_ASSET__A__B=value` style variables override individual fields, also after a remote fetch
(see [CONFIG_OVERRIDES.md](docs/CONFIG_OVERRIDES.md)); migrating original Haruki settings is covered by the
[configuration audit](docs/HARUKI_CONFIG_AUDIT.md). `check` validates configuration
and secret presence offline. `probe` refreshes/reads the API snapshot without contacting the CDN.
API, internal and CDN credentials have separate scopes; API and internal tokens must differ.
JP CDN roots use Basic credentials; Global roots are anonymous (`authorization: none`).
`refresh_token_env` lets the updater renew version observations before and during a download.

The default example downloads only the catalog. Enable `assets` to download all remote resources.
Set `assets.decrypt` to decrypt bundle prefixes using a 16-byte key and 8-byte nonce seed,
provided as hexadecimal environment variables. No real game keys are distributed.
Concurrency defaults to 4 (range 1–16); per-file and total byte limits bound downloads.
See [request policy](docs/NETWORK.md) for configurable deadlines and retries.
With `assets.cache_directory` a new resource version downloads only [changed files](docs/NETWORK.md#download-cache).
Cache and published resources occupy separate space. Old cache entries stay unless you set [limits](docs/NETWORK.md#cache-limits).

Each published directory contains `catalog_main.bin`, `receipt.json`, a resource plan and,
when enabled, an `assets/` tree. `verify` checks files, stored hashes, provider identities and
the catalog dependency graph. Hashes attest to local receipt integrity, not a server signature.
Embedded RuntimePath resources are recorded but are not downloaded from the CDN.

```sh
./sirius-asset-updater verify ./downloads/catalogs/PUBLISHED_DIRECTORY
./sirius-asset-updater inspect-catalog /path/to/catalog_main.bin
```

Unknown providers, unsafe paths, mismatched versions, stale observations and unknown credentials
fail closed. CDN requests do not follow redirects. Transient failures have bounded retries;
401/403/404 and validation failures are terminal, unless you allow a few [missing
files](docs/NETWORK.md#missing-files). Failed/cancelled updates preserve previous publications.
Verified complete cache entries survive interruption; partial files restart from byte zero.
Download cache metadata is committed per validated resource, so completed resources remain reusable
even when a later resource fails. Startup removes abandoned generated download staging entries
only after acquiring the exclusive cache lock; unrelated names and decoded-export staging remain.
On Unix, cache data, metadata and committed directory entries are synced. Other platforms sync
files but do not claim Unix directory-fsync guarantees. This is restart recovery, not byte-range
resume; configure a download cache to retain this progress.

## Offline export

Install **FFmpeg** and configure its executable path in `export-config.yaml`.
FFmpeg is required for export, including video validation and ADX decoding; it is not required
for catalog/download/verify commands. The Docker image includes it. On macOS use `brew install ffmpeg`;
on Debian/Ubuntu use `apt install ffmpeg`; on Windows install a trusted FFmpeg build and set its full path.
Release archives do not redistribute FFmpeg. Unity/CRI parsing uses native Rust libraries;
the application does not require Python or .NET.

```sh
cp export-config.example.yaml export-config.yaml
mkdir -p exports # the parent directory of output has to exist
# Set input to a verified, decrypted download and supply SIRIUS_CRI_KEY.
# Supply SIRIUS_SPLIT_ACB_XOR for scrambled SplitAcb resources.
./sirius-asset-updater export export-config.yaml
```

`retain_outputs: true` keeps all successful outputs. `false` still generates and validates
every output but deletes each resource's temporary products after recording its hashes.
The summary is complete only when every selected resource succeeds. Unknown paths fail;
a selected subset does not constitute a full-catalog acceptance test.
Retained exports can be independently checked with `sirius-asset-updater verify-export DIRECTORY jp`
(use the expected region). Service jobs run this check after retained export and write
`export-verification.json` beside the exports directory. See [export verification](docs/EXPORT_VERIFY.md).

Optional [verified local/S3 publication](docs/STORAGE.md) is available through service profiles or
`sirius-asset-updater publish publish-config.yaml`.

See [export formats and limits](docs/EXPORT.md) and [incremental export](docs/EXPORT_CACHE.md).

The current JP catalog passed full download and export validation: **13,367 remote resources,
zero failures**, 896,263 Unity objects and 952,604 outputs (34.59 GB cumulatively).
This includes 9,259 PNGs, 239 MOC3 models, 27,700 HCA WAVs, 39 ADX WAVs and 222 video tracks
from 201 USM files. A production full run also retained and independently SHA-256-verified all 952,604 outputs.
This does not cover the 28 embedded locations, Unity runtime rendering, complete scene reconstruction
or future game formats. Alpha and color tracks are exported separately, not composited.

## Development and release

The repository is a Cargo workspace: the root package is the program, and `crates/` holds its
libraries. [Architecture](docs/ARCHITECTURE.md) describes the crates and which of them may use
which.

```sh
cargo fmt --all -- --check
cargo check --workspace --locked --all-targets
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
python3 scripts/check-architecture.py
```

`--all-features` also compiles the [FFmpeg library backend](docs/MEDIA_FFI.md) and needs its FFmpeg 7
development libraries.

Tests use synthetic fixtures and need no game service. Ignored tests need a local tool or a
privately held sample; the environment variable for it is named beside the test. For example:

```sh
SIRIUS_TEST_FFMPEG=/path/to/ffmpeg cargo test --workspace --locked real_ffmpeg_decodes_short_final_adx_packet_without_losing_samples -- --ignored
SIRIUS_CATALOG_SAMPLE=/path/to/catalog.bin cargo test --locked -p sirius-asset-client real_catalog_fixture -- --ignored
```

Exit code 0 means success, 1 means failure, and 130 means cancellation.
Repository visibility and workflow activation are separate operations from release preparation.

## Documentation

| Topic | Documents |
| --- | --- |
| Configuration | [Environment overrides](docs/CONFIG_OVERRIDES.md), [remote configuration](docs/REMOTE_CONFIG.md), [region support](docs/REGIONS.md) |
| Download | [Request policy](docs/NETWORK.md), [catalog selection](docs/SELECTION.md) |
| Export | [Formats and limits](docs/EXPORT.md), [options](docs/EXPORT_OPTIONS.md), [incremental export](docs/EXPORT_CACHE.md), [verification](docs/EXPORT_VERIFY.md), [encoding backends](docs/MEDIA_FFI.md) |
| Publication | [Storage](docs/STORAGE.md), [stable readable layout](docs/STABLE_LAYOUT.md) |
| Service | [Job service](docs/JOB_SERVICE.md), [update triggers](docs/UPDATE_TRIGGERS.md), [listener TLS](docs/LISTENER_TLS.md), [access logs and trusted proxies](docs/ACCESS_LOG.md) |
| Operation | [Deployment checks](docs/DEPLOYMENT_CHECKS.md), [application logging](docs/APPLICATION_LOG.md) |
| Project | [Architecture](docs/ARCHITECTURE.md), [release preparation](docs/RELEASING.md), [sources](docs/SOURCES.md) |
| Relation to Haruki | [Configuration audit](docs/HARUKI_CONFIG_AUDIT.md), [backend audit](docs/BACKEND_RESTORATION_AUDIT.md), [1.2.0 restoration ledger](docs/RESTORATION_1_2.md) |
