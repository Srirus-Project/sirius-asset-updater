# Sources and attribution

This project is derived from [Team-Haruki/Haruki-Sekai-Asset-Updater](https://github.com/Team-Haruki/Haruki-Sekai-Asset-Updater).
The service structure and engineering practices were adapted for BanG Dream! Our Notes;
unrelated Sekai business logic and upstream Git history are not distributed.
The Haruki MIT copyright and permission notice remain in [LICENSE](../LICENSE).

Game binaries, downloaded resources, real keys, account credentials and private research
are excluded from this repository and its release archives. Synthetic fixtures document
their origin. This project is not affiliated with or endorsed by the game's publishers.

The exact versions of all Rust dependencies are in `Cargo.lock` of the source repository.

The exporter uses [unity-rs](https://github.com/seiunx-dev/unity-rs) (`unity-rs-core`)
and [cridecoder](https://github.com/seiunx-dev/cridecoder).
The legacy USM audio mask adapter is derived from cridecoder; its MIT notice is
retained in [LICENSE-cridecoder](../LICENSE-cridecoder).
The meaning of the tables behind interactive music (`crates/cri/src/sequence`) follows the analysis
in Haruki's `acb_sequence.rs` at commit `9b9d6e9`; the parser and its output were written for this project.
[FFmpeg](https://ffmpeg.org/) is installed separately or through the Docker distribution's
package manager. It is not included in the standalone release archives.

Storage uses [Apache OpenDAL](https://opendal.apache.org/) under Apache-2.0.
Its [license](../LICENSE-opendal) and [notice](../NOTICE-opendal) are included in archives and images.

Lossy WebP files are encoded by [libwebp](https://chromium.googlesource.com/webm/libwebp), which is
compiled into the program through the MIT-licensed `webp` and `libwebp-sys` crates. Its
[BSD license](../LICENSE-libwebp) is included in archives and images. The encoder settings are those of
Haruki's `encode_webp` at commit `9b9d6e9`.

The PNG setting `oxipng` uses the MIT-licensed [oxipng](https://github.com/oxipng/oxipng) with the options of
Haruki's `encode_png_with_oxipng` at the same commit. It compresses with
[libdeflate](https://github.com/ebiggers/libdeflate), a C library that is compiled into the program; its
[MIT license](../LICENSE-libdeflate) is included in archives and images.

Image rules follow the idea of Haruki's `export.images.rules` at the same commit; the implementation is our own.

Live2D motion files follow the idea of Haruki's `live2d_motion.rs` at the same commit. unity-rs reads the
fade motions, and its rule tells parameters from parts; the conversion to segments was written for this
project. The program contains no code of the Cubism SDK.

The program in the container image allocates with [mimalloc](https://github.com/microsoft/mimalloc) through its
[Rust wrapper](https://github.com/purpleprotocol/mimalloc_rust); [LICENSE-mimalloc](../LICENSE-mimalloc) has both
MIT notices. Other builds do not contain it.

The optional FFmpeg FFI codec bridge in `crates/media/src/ffi*` is adapted from Haruki's generic
media layer at commit `3d33ed037f0ef5009e361e0535b3b19f8c239947` and retains its MIT attribution.
It uses MIT-licensed [rsmpeg](https://github.com/larksuite/rsmpeg) and separately installed
FFmpeg 7 libraries. See [encoding backends](MEDIA_FFI.md).
