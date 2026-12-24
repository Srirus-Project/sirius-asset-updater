# Backend restoration audit

Audited against Haruki-Sekai-Asset-Updater commit
`3d33ed037f0ef5009e361e0535b3b19f8c239947`. This is the inventory of the original's backends and
where Sirius has them; the field-by-field status is in
[HARUKI_CONFIG_AUDIT.md](HARUKI_CONFIG_AUDIT.md). All source paths and dependency versions in this
document are those of the original repository at that commit.

## Storage

The original root `Cargo.toml` enables OpenDAL `services-fs` and `services-s3` only.
The generic provider `scheme`/`options` configuration does not mean every OpenDAL service is
compiled into the original executable. Sirius already implements those two compiled service
families through its typed local/S3 adapters. No third service family was found in this baseline;
adding unrelated backends is not required merely because OpenDAL offers them.

`Haruki-Sekai-Asset-Updater@3d33ed03:src/core/storage.rs` and
`Haruki-Sekai-Asset-Updater@3d33ed03:src/core/config/schema.rs` expose additional generic controls:

| Original capability | Sirius state | See |
| --- | --- | --- |
| Local filesystem and S3 providers | Implemented with verified publication | [Publication contract](STORAGE.md#publication-contract) |
| Multiple destinations and provider selection | Per-profile storage configuration lists required providers | [STORAGE.md](STORAGE.md) |
| Streaming upload, concurrency, retry, upload-before-cleanup | Implemented with read-back verification and per-object service progress | [Limits](STORAGE.md#limits-and-failure-behavior) |
| Path-style / virtual-host-style S3 addressing | Explicit path_style, legacy default true; both signed request targets tested | [STORAGE.md](STORAGE.md) |
| S3 public-read policy and per-file include/exclude rules | Explicit opt-in with exclusion precedence; write/multipart/marker tests | [Public-read policy](STORAGE.md#s3-public-read-policy) |
| Public base URL / planned storage target information | Offline target preview and per-provider publication URL receipts | [Target preview](STORAGE.md#target-preview-and-public-urls) |
| Overwriting exported files at stable keys | Opt-in stable layout with a manifest | [STABLE_LAYOUT.md](STABLE_LAYOUT.md) |
| Region templates in bucket/root/prefix/options | `{region}` in prefix, public URL, directory, bucket and endpoint | [Region templates](STORAGE.md#sirius-region-templates) |
| Generic scalar OpenDAL options | Typed fields; every original option is mapped or ruled out, unknown fields fail | [Option audit](STORAGE.md#remaining-opendal-option-audit) |

The source builds an additional S3 operator with `default_acl=public-read` for matched files;
this is actual upload behavior, not merely a display setting. Public-read and address-style
controls are not Sekai-specific and cannot be dismissed as removed game adapters.

## Media

The original pipeline crate exposes `MediaBackend::{Ffi,Cli,Auto}`. Its `media-ffi` Cargo feature
activates optional `rsmpeg` with `ffmpeg7_1` and `link_system_ffmpeg`. The feature-disabled
module reports unsupported FFI explicitly. The root project forwards this feature, and the
original CI contains a dedicated media-ffi build/test job using FFmpeg 7.x development libraries.
Therefore the original FFI backend is a real production capability, not an inert configuration.

Relevant sources of the original:

- `Haruki-Sekai-Asset-Updater@3d33ed03:crates/sekai-asset-pipeline/src/media.rs`: backend dispatch and retry/fallback policy.
- `Haruki-Sekai-Asset-Updater@3d33ed03:crates/sekai-asset-pipeline/src/media/ffi.rs`: file/memory video and audio conversion.
- `Haruki-Sekai-Asset-Updater@3d33ed03:crates/sekai-asset-pipeline/src/media/ffi/{audio,video,avio,raii,error}.rs`: generic codec,
  resampling/scaling, memory I/O and resource ownership primitives.
- `Haruki-Sekai-Asset-Updater@3d33ed03:crates/sekai-asset-pipeline/src/media/ffi_disabled.rs`: explicit unsupported feature errors.

Sirius integrates `media_backend: cli/ffi/auto` into FLAC/MP3/MP4 export. The optional
FFmpeg 7 bridge includes cancellation/deadline checks, runtime ABI validation and native ownership
handling; Auto falls back to CLI within the remaining deadline. Backend/library identity scopes
export cache entries. Synthetic audio/video, service/cache, fallback and feature-disabled tests
pass; see [MEDIA_FFI.md](MEDIA_FFI.md). Stream-copy muxing, ADX decoding and independent verification
still use the FFmpeg executable. The codec portions are adapted independently of Sekai encryption, model/chart conventions
and game configuration; preserve Haruki attribution.

The adapter accounts for Sirius IVF as well as M2V, independent color/alpha streams,
WAV/FLAC preservation, multiple output formats, frame/PCM verification, resource limits,
cancellation and worker drain. Feature-enabled and disabled builds must reject unsupported
choices before accepting jobs. A CLI fallback must be explicit and tested, not a successful no-op or a stub.

## Consequence for the restoration ledger

The question of “other OpenDAL backends” is resolved at the service-family level:
FS and S3 cover the original compiled baseline; storage configuration and publication parity is
recorded in [HARUKI_CONFIG_AUDIT.md](HARUKI_CONFIG_AUDIT.md). Media FFI/backend choice is
implemented and tested with synthetic media in the FFmpeg 7 CI job; release packages contain only the
CLI backend.
