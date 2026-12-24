# Golden fixtures

The `tests/golden_*.rs` tests start the compiled program and compare its output, HTTP responses
and files with `expected/`. All inputs are synthetic. No game asset, key, credential or real
address belongs here.

## Running and recording

`cargo test --test 'golden_*'` runs them. The two goldens of decoding exports need FFmpeg and are
ignored tests: set `SIRIUS_TEST_FFMPEG` to its path and add `-- --include-ignored`.

`expected/` was first recorded with the program of 1.2.9, so it describes behaviour that a change of
the internal structure must keep. Later differences are intended changes of behaviour. Three groups
need Linux, because only there the program accepts the synthetic CDN certificate through
`SSL_CERT_FILE`: the downloads, the update job and the log.

- `SIRIUS_GOLDEN_BIN=PATH` runs the tests against another build, for example an older release.
- `SIRIUS_GOLDEN_RECORD=1` writes `expected/` instead of comparing. Use it only for an intended
  change of behaviour, on Linux with FFmpeg and `--include-ignored`, and review the difference.

Times, UUIDs, ports, temporary paths and the values of request signatures are masked;
`tests/golden_support/mask.rs` has the rules.
Fixture times lie before 2026 and fixture UUIDs start with `00000000-`, so they stay visible.

## Inputs

- `download/`: a finished JP download with seven remote files, one embedded bundle and one logical
  asset. The four files in `assets/bundles/` come from the builders in
  `crates/testkit/src/unity.rs` (`synthetic_texture`, `synthetic_typed_object`,
  `synthetic_texture_array`, `synthetic_unity_media`) and are described in
  `tests/fixtures/README.md`. `plain/opaque.bundle` has the UnityFS signature and a text marker. The
  ACB holds two HCA tones (440 and 660 Hz, 2048 samples, key 305419896) and one ADX header with
  filler bytes; one cue name contains `../`. The USM holds eight 16x16 MPEG-2 frames of an FFmpeg
  test pattern and the 440 Hz tone. Its chunks are smaller than 576 bytes, which CRI never masks.
- `receipts/`: other receipts for `download/`. `schema1-catalog-only.json` has the format before
  assets were downloaded, `schema2-tw.json` the old name of the hk region, and `bundles-*.json`
  select only the Unity bundles.
- `cdn/global-catalog.bin`: a Global catalog with `https://dummy.net/` placeholder addresses. The
  test CDN serves it with `tests/fixtures/bundle-prefix.bin` as an encrypted bundle.
- `state/`: job ledgers of schema 1 and 2 with interrupted, failed and queued jobs and undelivered
  completion events.
- `stable/`: descriptions of finished exports for the stable layout. `names.json` covers Unity
  class names, containers, CRI cues, movies, layers, embedded audio and name collisions;
  `release-1.json` and `release-2.json` are two consecutive releases, the second with a failed
  resource. `tests/golden_support/export_tree.rs` turns them into exports. `tree-1.2.9.json` has the files of a
  stable tree that version 1.2.9 published, by their keys; only its UUID and its time were replaced.
  `upgrade.json` is an export of the next release by the current program, with one file for every key that
  has moved since.
- The storage goldens publish these exports, and one opaque file that is larger than a part, to the S3
  server of `crates/testkit/src/s3.rs`. Its access key and the customer key of zero bytes are
  invented. The goldens list method, key and headers of every request in the order of arrival.

Both catalogs are Addressables binary v2 files with plain and split strings, ASCII and UTF-16
text, dependencies and a key table.
