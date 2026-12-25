# Changelog

## Unreleased

- The image is based on Alpine 3.25 and compiled with Rust 1.100. It has FFmpeg 9.1 instead of 8.1. Remuxed MKV
  files were byte for byte the same in a comparison of ten real videos. The other media formats were not compared.

## 1.3.0

The configurations, receipts, job ledgers and stable publications of 1.2.9 are used as they are, unless a
point of the next section applies. Files change only where "Changed output" says so. Every new option is off
by default and then changes no file, summary or cache entry.

### Before the update

- **Stable layouts that share a place.** The service no longer starts when two stable layouts of one storage
  document, or of profiles of different regions, publish to the same place or one inside the other. Such
  trees can overwrite each other's files, and `prune` can delete them. The error names both providers,
  prefixes and profiles.
  - Compare endpoint, bucket and prefix, or the directory, of all providers with the stable layout, and give
    every region a place of its own, for example with `prefix: "{region}"`. Profiles of one region may still
    share a tree. The words in a prefix do not matter: the Japanese catalog of `hk` may stay below `jp`.
  - The `publish` command refuses such a document too (`storage_target_overlap`), and a dry run reports it as
    `storage_config_invalid`. `plan-storage` works as before.
- **Global profiles without `protocol_version`.** The default for HK, EN and KR is now 1.0.3 (was 1.0.1), as
  in the API proxy, and the example configurations name it too. JP keeps 1.0.4. A profile that relied on the
  default refuses snapshots from an older API that still reports 1.0.1; pin `protocol_version: 1.0.1` for
  such an API.
- **Lengths of the files.** A download is now refused if a file does not have the length that its catalog
  names. The lengths of a JP catalog were compared with those of a complete download, but for a Global catalog
  only with the files that come with the app. Check one Global catalog before the update; see
  `docs/DEPLOYMENT_CHECKS.md#lengths-of-a-global-catalog`.
- **Credentials of a stable layout** must be able to read `_sirius/version.json`, as they already read
  `_sirius/files.jsonl`.
- **Scripts that match `pipeline_failed`** have to be changed, because a failed job now records the code of its
  error (see "Job service").
- **Old keys in storage.** Some keys of the stable layout move once. `prune: true` deletes the old ones only if
  it is already set for the first publication after the update; later the manifest does not list them any
  more. Every stable tree has a manifest of its own, so leave the option on until all of them have been
  published once. Without it they stay in storage. To delete them by hand, keep a copy of the old
  `_sirius/files.jsonl` and see `docs/STABLE_LAYOUT.md#objects-that-no-manifest-lists`.
- **Time and space.** Each profile with a download cache downloads its files once more, about 8 GB for a full
  catalog. The old entries stay on disk until you delete them or set one of the new limits. As after every
  update, the first export decodes everything again.
- **Going back to 1.2.9** is possible: it reads the new job ledgers, receipts and stable publications, and its
  next publication moves the keys back. Complete an interrupted publication first, and remove the new
  options from the configurations. Most downloads and exports that used one of them are refused.

### Changed output

These keys of the stable layout move. A publication writes the file under its new key; the old object stays,
unless `prune` deletes it. In a sample of 1,568 bundles of two JP releases with about 100,000 objects no key
moves by the first four rows or the last one.

| File | Old key | New key |
| --- | --- | --- |
| The single texture of a container, when its name differs only in case | `x.assets/texture2d/<name>.png` | `x.png` |
| The only MonoBehaviour of an `.asset`, when it has another name | `x.assets/monobehaviour/<name>.json` | `x.json` |
| Files of an ACB inside of such a MonoBehaviour | `x.assets/monobehaviour/<name>/<cue>.*` | `x/<cue>.*` |
| The only TextAsset of a text file, when it has another name | `x.assets/text_asset/<name>.bytes` | `x.txt` |
| Raw bundle | `dir/x.bundle/x.bundle.x.bundle` | `raw/dir/x.bundle`, its path in the export |
| Track of a cue that plays blocks | `00001.*` | `<cue>.*`, `<cue>-2.*` |
| Track of a cue that refers to it directly | `00003.*` | `<cue>.*` |
| Objects of two bundles that ask for one key, and objects without a name | `x.json`, `x__dup2.json`, `transform_0.json` | the same keys, but they can change places |

- **Gacha music.** `cri/sound/bgm/sound_bgm_gacha.wav` held the music of the home screen, because the cue plays
  a sequence of blocks and its reference was looked up in the table of the plain sequences.
  `sound_bgm_gacha.*` now holds the first track of the cue and the new `sound_bgm_gacha-2.*` the second;
  `00001.*` and `00002.*` in that directory are no longer written.
- **Direct cues** (`ReferenceType` 1) name their waveform. If other cues play it too, it gets one more name,
  which can become its first.
- **MonoBehaviours and texts.** An asset is loaded by its path, so nobody notices a wrong name in it. TextAssets
  that another asset refers to, such as the parts of an ACB in an `.asset`, keep their keys.
- **Order.** Bundles now take their keys in the order of their paths without the content hash, and not in the
  order in which the export finished them. The same order numbers the objects without a name and sorts
  `_sirius/files.jsonl`, so two exports of one release give the same manifest.
- **Raw bundles.** One bundle with a name of 128 characters or more was enough to make the publication fail;
  127 names of the sample are that long.

Content that changes without a new option, in every layout:

- Pictures of HDR ASTC textures change once: their colors were rounded down, and a channel could be far off.
  Comparisons with synthetic bundles showed no other difference, neither in pixels nor in the bytes of PNG
  (at every `compression`), WebP, BMP, TGA and JPEG files.
- The `.cues.json` files of the tracks above name the right cues.
- Each cue that plays blocks gets a new file, `cue-NNNNN.sequence.json` in the export and
  `<cue>.sequence.json` in the stable layout (see "Exports").
- `_sirius/version.json` has the new field `manifest`, and `_sirius/pending.jsonl` exists while a stable
  publication runs (see "Stable layout").
- MP4 files of builds with the optional feature `media-ffi`, when the library backend encodes them: it no
  longer repeats every keyframe of the source, and libx264 chooses the frame types, as with the FFmpeg
  program. The original streams, the MKV and the CLI backend are unchanged, and the release archives and
  the image do not contain this feature.

### Downloads

- A new resource version downloads only the files that changed. The download cache now follows the hash,
  the CRC and the size that the catalog names for a file, and no longer the version of the catalog.
  Region, environment, platform and CDN root still separate all entries. See
  `docs/NETWORK.md#download-cache`.
  - A cached file that the configured key does not decrypt is downloaded once more and replaced.
    Before, it failed every run until it was deleted.
  - A file whose length is not the one its catalog names is requested again within
    `network.asset_retry` and fails with `transport_failed`. Before, it was accepted.
- New options `assets.cache_max_bytes` and `assets.cache_max_entries` limit the download cache. After a
  successful run the least recently used files are removed until the limits hold. The files of that run
  always stay, so allow for at least one full catalog, about 8 GB. Without the options nothing is removed,
  as before. See `docs/NETWORK.md#cache-limits`.
- New option `version_policy`: `at_least` accepts snapshots whose client and protocol versions are not lower
  than the configured ones, so that a client update needs no change of the updater. The default `exact`
  works as before. See `docs/REGIONS.md#asset-updater`.
- New option `assets.max_missing_files` (at most 1,000): a run may finish without a few files that its
  catalog names and the CDN does not have. Without the option one such file ends every run of the version,
  as before. A file counts as missing only if the CDN answers 403 or 404 twice and still sends one of up to
  three other files of the run, so wrong credentials are not taken for missing files. See
  `docs/NETWORK.md#missing-files`.
  - A missing file is a failed resource of the export. A stable layout publishes the rest within
    `max_failed_resources` and keeps the files it already has; a versioned layout refuses. A job whose
    `max_missing_files` is higher than this limit does not start, and its dry run reports
    `max_missing_files_too_high`.
  - `receipt.json`, `resources.jsonl` and the verification reports name or count the missing files; without one
    they are unchanged. The job outcome has `verification.asset_files_missing`.
  - The API proxy does not submit a completed version again. Start a job yourself when a missing file has
    appeared; it downloads and exports only what has changed.
  - Versions up to 1.2.9 refuse a download or an export with missing files.

### Exports

- Interactive music is described: the `cue-NNNNN.sequence.json` of a cue that plays blocks (kind
  `cue_sequence_json`) has the blocks and their lengths, notes, layer volumes, transitions, jumps and loops. A
  structure that the updater does not know gives a file with `"status": "unsupported"`, the reason and one
  warning. The waveforms are the same with and without it. See `docs/EXPORT.md#cues-with-blocks`.
- An ACB with a direct cue whose waveform is streamed or missing no longer fails. The cue is left out with one
  warning (`cue_without_waveform`), and the rest is exported as before. The same holds for an ACB with an
  empty `TrackTable` or `TrackEventTable`.
- The check of FFmpeg at the start of an export ends with a cancellation of the job and after
  `media_timeout_seconds`. Before, a program that did not answer blocked the job and its region.
- A bundle is opened without a search for other files in its directory. An export of 12,000 small bundles in
  one directory takes 5 seconds instead of 78.
- A MonoBehaviour with more than 32 MiB of embedded bytes is exported, where it failed the resource before. One
  whose JSON exceeds the output limit fails with an error that names the limit, whatever its size.
- Sound banks inside of Unity objects are taken directly from the object and no longer from its JSON. The files
  are the same, for about a third less CPU time and 5 to 9 % less memory at the peak.
- The fields of a Font can be exported as JSON (`typetree_json`).
- New encoder options. Versions up to 1.2.9 refuse to verify or publish an export that used one of them. See
  `docs/EXPORT_OPTIONS.md#image-output` and `docs/EXPORT_OPTIONS.md#quality-of-the-mp4`.
  - `image: {format: webp, quality: 1..100}` writes lossy WebP files with an exact alpha channel.
    `{format: webp}` stays lossless. A picture with a side of 16384 pixels becomes a lossless file.
  - `image: {format: png, compression: oxipng}` writes smaller PNG files with the same pixels, for about 50
    times the CPU time of `fast`. After every update of the program all pictures are packed again.
  - `video: {format: mp4, crf: 1..51}`, or the same with `mkv_and_mp4`, sets the quality of the MP4. The
    default stays 18. `video` in the summary is an object only with another value.
  - libwebp and libdeflate are compiled into the program. The archives and the image contain their licenses.
- New option `image_rules`: the pictures from some containers of Unity get other formats than the rest, for
  example lossy WebP for thumbnails. The first rule whose pattern matches the container path decides, and
  the summary names the rules that decided about no picture. Any change of the rules decodes every
  resource again. Versions up to 1.2.9 refuse a configuration with rules. See
  `docs/EXPORT_OPTIONS.md#image-rules`.
- New option `live2d: {motion3: true}`: every Cubism fade motion also gives a `.motion3.json` file for Live2D
  players, with exact curves and the frame rate and repetition of its AnimationClip. The JSON with the
  fields of the motion stays. In the stable layout `wave.motion3.json` is beside `wave.fade.json`. Versions
  up to 1.2.9 refuse the option; do not publish such an export with them, because they give the files
  other keys. See `docs/EXPORT.md#live2d-motions`.
- New option `raw_bundles.include_dependencies`: raw bundles are copied together with every downloadable bundle
  that they need, whatever `include` and `exclude` say about it. `resources.jsonl` records for each copy
  whether it was selected or is a dependency, and `verify-export` checks that. An export that lacks a
  dependency fails with `invalid_selection` and names it. Versions up to 1.2.9 refuse to verify or publish
  such an export. See `docs/EXPORT_OPTIONS.md#dependencies-of-raw-bundles`.

### Job service

- A failed job records the code of its error instead of `pipeline_failed`, for example `invalid_snapshot`,
  `storage_failed` or `upstream_http_status`; the last one comes with `http_status`, the answer of the Game
  API or the CDN. Records of older versions keep their code and stay readable.
  `docs/JOB_SERVICE.md#failed-jobs` lists all codes.
- A job record shows what the job works on as soon as that is known, and keeps it when the job fails or is
  cancelled: `target: {resource_version, client_version, protocol_version}`. See
  `docs/JOB_SERVICE.md#target-versions`.
- The log event `Job ended` has the three versions, too, and names the last step as `stage`.
- A job reads and checks all documents of its operation once, when it starts. A wrong export or storage
  document fails an update before the download instead of after it, and an edit made while a job runs
  counts for the next job.

### Application log

- An event and the end of its line are written together. Before, events of several threads could end up in one
  line, and a full queue could drop only the end of a line; `queue_capacity` now counts events.
- The log no longer drops the fields `ready` of a dry run, `max_failed` of an export with failed resources,
  `max_attempts` and `delay_ms` of a repeated FFmpeg process and the sizes of a worker pool.
- Failed requests for the hash of a Global catalog are logged (`catalog_hash_attempt_failed`), as those for the
  catalog and its files already were.

### Stable layout

- A publication that failed or was cancelled can no longer leave a manifest that describes files it had already
  replaced. The keys that are about to change are listed in `_sirius/pending.jsonl` first, and the next
  publication uploads or prunes them again whatever the manifest says. See
  `docs/STABLE_LAYOUT.md#interrupted-publications`.
  - The list is removed at the end, or replaced by an empty one when the credentials may not delete. An
    unreadable list stops the publication with the new code `invalid_pending_list`.
  - `prune: true` now deletes after `_sirius/version.json` is written, so `pruned` in that file is the
    planned number.
- `_sirius/version.json` names its manifest (`manifest: {key, bytes, sha256}`), so a reader can detect a mix of
  two publications.
- With `max_failed_resources` the published files of a failed bundle now also stay when its new version has
  another content hash in its name, which is the usual case. Before, they were looked up by the whole name,
  so they left `_sirius/files.jsonl`, and `prune: true` deleted them. See
  `docs/STABLE_LAYOUT.md#partial-publication`.
- With `max_failed_resources` and `remove_local_after_upload`, an export with failed resources is now removed
  after its publication. Before, everything was published, but then the check before the removal refused the
  failed resources, so the export stayed, and the command or job failed.
- A publication refuses a tree whose `_sirius/version.json` names another region or is unreadable, before it
  changes anything, with the new code `storage_region_mismatch`. `tw` counts as `hk`, and a tree without
  the file is published as before. See `docs/STORAGE.md#one-tree-for-one-region`.

### Storage

- Storage uses OpenDAL 0.59.5. The requests to an S3 store are the same as before.
  - An S3 conflict (409) is repeated only if its error code asks for another attempt, such as
    `OperationAborted`. Every other conflict now fails at once.
  - A store that leaves out the length of an object gives `storage_failed` instead of
    `verification_failed`.
  - A directory in the place of an object at a local destination stops the publication.
  - A bucket whose name ends in `--x-s3`, at an AWS endpoint, is used through a session of S3 Express.
    No test covers such buckets.

### Security

- FFmpeg processes no longer inherit the environment of the updater, which holds its secrets. Before, only the
  CRI key was taken out, and not for the check of the program at the start of an export. They get `PATH`, the
  home and temporary directories, the locale, and the settings of the library loader and the allocator; see
  `docs/EXPORT.md`. A wrapper script around FFmpeg that reads another variable has to set it itself.
- The service does not start if the token of a completion receiver is the value of any variable in the documents of
  its profiles. Before, only the tokens and CDN credentials of the download were compared, but not the keys of
  the bundles and of CRI, the credentials of storage and those of a proxy.
- The locked rustls-webpki (0.103.17), rustls (0.23.49), h2 (0.4.21) and ctutils (0.4.8) are updated. The
  certificate check no longer accepts chains through distrusted intermediates whose private keys are
  public (RUSTSEC-2026-0382); on Linux all outgoing HTTPS connections rely on it. h2 now limits empty DATA
  frames (RUSTSEC-2026-0258). The rustls fix for handshake messages across a key change
  (RUSTSEC-2026-0285) and the ctutils fix (RUSTSEC-2026-0385) are less severe here. The TLS provider,
  protocol versions and cipher suites of the HTTPS listener are unchanged.
- JSON that nests more than 254 levels is an error; before, it could overflow the stack and end the process
  (sonic-rs 0.5.12). A status of the Game API of less than 64 KiB was enough for that. Fields that the
  updater does not know are still accepted, at any depth, and all exported JSON is unchanged.
- The other locked crates are updated, too. This clears the advisories for tokio (RUSTSEC-2026-0386), url
  (RUSTSEC-2026-0592), serde_json (RUSTSEC-2026-0649, 0650 and 0659), rustix (RUSTSEC-2026-0486), zstd
  (RUSTSEC-2026-0391, 0395 to 0406 and 0410) and, with unity-rs 0.7.1, for zip (RUSTSEC-2026-0367, 0368, 0369,
  0429 and 0545 to 0548). No code path of the updater reaches these defects. Two notices about unmaintained
  crates without a fixed version stay: chrono and paste.

### Project

- The repository is now a Cargo workspace: the download, the export, the storage, the job service and the HTTP
  surface live in crates of their own, and the program itself is only the command line. The move itself
  changes no command, configuration, route, file format or state file.
- Unity bundles are decoded by unity-rs 0.7.1 and CRI media by cridecoder 0.3.9.
- The release archives contain the binary of a build that comes after the tests, so features that only the
  tests need are no longer compiled into it.
- Releases and images are published only after the new check `CI OK` has passed on the commit, and the
  published image is exactly the one that passed the smoke test, with the current Alpine packages. The
  GitHub release shows the changelog section of its version; tags with a hyphen are pre-releases.
- The file `SHA256SUMS` of a release names the archives without a directory, so `sha256sum --check` works in the
  directory with the downloaded archives.
- The Docker image compiles its dependencies in a layer of their own, so a change of the sources does not
  compile them again.
- The program in the Docker image allocates memory with mimalloc instead of the allocator of musl, which let
  the export workers wait for each other. A synthetic sample of all kinds of files is exported in 6.5 seconds
  instead of 16.4 with 4 workers, and with less than half the CPU time. The peak memory of the program is
  higher at the same `concurrency`, 7 % with 4 workers and 18 % with 8. Files and other builds are unchanged;
  see `docs/DEPLOYMENT_CHECKS.md#memory-allocator-of-the-image`.
- The documentation follows the crates. The stable layout has a document of its own, `docs/STABLE_LAYOUT.md`.

## 1.2.9

- Bundle paths may contain spaces inside a path segment. Global 1.3.0 ships two sounds named
  `sound_se_adv_alarm _clock_…`, and the whole catalog failed planning with `invalid_asset_path`, so
  every HK/EN/KR job failed at once. The space is sent as `%20` in the bundle URL. Leading and
  trailing spaces of a segment and all other whitespace stay rejected.
  - No configuration or cache change: existing downloads, exports and receipts stay valid.

## 1.2.8

- Bundle paths may contain `&`, `+`, `,`, `=`, `@`, `~` and `!` besides ASCII letters, digits
  and `._-()`. Global 1.1.0 ships `stamp_rare_uika&mutsumi&umiri&nyamu&sakiko_001_<hash>.bundle`.
  Before, the whole catalog failed planning with `invalid_asset_path`: every HK/EN/KR job failed
  at once, and a selection `exclude` did not help because verification plans the full catalog.
  - Each added character is used verbatim in an RFC 3986 path (the bundle URL is
    `{bundle_base_url}/{path}`) and is portable in file names. `%`, `?`, `#`, `\`, `:`, `*`,
    quotes, `$`, `;`, whitespace and control characters stay rejected, as do `.`/`..` segments.
  - Storage keys already percent-encode such characters, as they do for the spaces, brackets
    and non-ASCII names published today.
  - No configuration or cache change: existing downloads, exports and receipts stay valid.

## 1.2.7

- The JP default `protocol_version` is 1.0.4, matching API 1.3.2 and later (JP protocol 1.0.4;
  the JP server now requires client 1.0.4). The example configuration uses `client_version` and
  `protocol_version` 1.0.4.
  - A JP profile that relied on the default now refuses snapshots from an older API that still
    reports 1.0.3. Pin `protocol_version: 1.0.3` for such an API.
  - The protocol version is part of the export cache identity, so a JP profile that changes
    version exports once more.
  - HK/EN/KR are unchanged (1.0.1).

## 1.2.6

Behavior audit against the original updater; these restore its output where Sirius differed.

- Partial publication (stable layout, opt-in): `max_failed_resources: N` publishes an export in
  which up to N resources failed. Failed resources keep their previously published files, which
  stay in the manifest (also under `prune`); `_sirius/version.json` lists them and the job's
  `outcome.export.failed` counts them. Default `0`: any failure still publishes nothing. See
  `docs/STORAGE.md#partial-publication`.
- MonoBehaviours of a `.playable` container are merged into one JSON per container at the
  container path (`timeline/x.playable` → `timeline/x.json`), as the original did.
- A CRI track played by several cues is published under every cue name, not only the first.
- The alpha stream of a masked USM is published as `name.alpha.<ext>` next to the color stream.
  Before, both claimed `name.<ext>` and the alpha stream became `name__dup2.<ext>`.
- Texture2DArray layers get `<name>/layer_NNNN.png` keys.
- ACB tracks that are not HCA (ADX and unknown codecs) are published as stored instead of failing
  the resource.
- A Texture2D without image data exports its fields as JSON instead of failing the resource.
- Fonts keep `.otf` for OpenType payloads (was always `.ttf`).
- MP3 uses the original's bit rates (320/160/64 kbit/s by sample-rate class, was 192/128/64) and
  FLAC compression level 12, for both media backends. Stable trees with MP3 or FLAC output
  re-upload those files once.

## 1.2.5

- USM exports are reproducible: `movie.mkv` is muxed with `+bitexact` (FFmpeg otherwise writes
  the current date and a random segment UID), and `usm.json` is written with sorted keys
  (cridecoder keeps table rows in hash maps). Before, every export without a decoded-cache hit
  changed these two files for each of the 222 USMs, so a stable-layout publication re-uploaded
  444 unchanged movies after an updater upgrade. The first export with 1.2.5 changes them once.
- Stable-layout `_sirius/files.jsonl` (about 550 MB for a full Global catalog) is streamed as a
  multipart upload instead of one request body, like other large objects.
- `object_timeout_seconds` now applies per started 64 MiB of an object, for both file uploads and
  in-memory objects. A fixed 300-second deadline for the whole manifest write plus read-back
  failed two production publications while Garage was garbage-collecting (`pipeline_failed`
  after every file had been uploaded).

## 1.2.4

- Uploads set `Content-Type` from the key's extension (images, JSON/JSONL, text, audio, video,
  fonts; `application/octet-stream` otherwise), for both storage layouts and all markers. Before,
  objects had no content type and S3 website/CDN responses carried none. Stable manifests record
  the type, so a stable tree published by 1.2.3 is re-uploaded once to gain it.

## 1.2.3

- Storage `layout: {type: stable}` publishes readable keys in place, restoring the original
  updater's by-category output: `hk/adv/chat/data/003_rana/data/back.png` instead of
  `PREFIX/REGION/publications/UUID/00002/0_-8311370764686020398.png`. Unity outputs follow their
  container path (without `Assets/AddressableResources`, lowercase) with the original's
  `<stem>.assets/<type>/` sub-object rules; CRI ACB tracks are named by cue and USM outputs by the
  movie name. Only new or changed files are uploaded; `_sirius/files.jsonl` maps every key to its
  source asset and SHA-256, and `_sirius/version.json` records the resource version. `prune`
  (default off) deletes keys a newer export no longer produces. The default versioned layout is
  unchanged.

## 1.2.2

- cridecoder 0.3.6. USM files that carry audio metadata (an audio seek table) before the metadata
  end markers now export: the Global kr and en localized loading movies failed with
  `expected @SFV signature`, which failed their full-export jobs. USMs without audio metadata take
  the unchanged path and export byte-identically.

## 1.2.1
- Global assets are live-verified: full hk catalog export (13,429 resources, 953,052 files, incl. 27,741 WAV from CRI) and en/kr selections against the production CDNs, with a fully cache-hit incremental rerun.
- dry-run readiness checks the split-ACB secret whenever a job would read it; the CDN username is included in the notification-token overlap check.
- A download cancelled mid-batch no longer leaves a `.catalog-*` directory in the output: files and directories inside the private staging directory are created synchronously, so no detached filesystem job can recreate the tree after cleanup.
- Shader exports raise only the total array element budget to 32,000,000 (unity-rs 0.5.2 `read_shader_text_with_limits`): a Global Unity 6000.3 URP shader has 4,010,378 elements, above the library default of 4,000,000.

- Global (HK/EN/KR) asset download, verification and export. The updater accepts schema-3
  snapshots with an explicit `catalog_layout`, `catalog_url`, `bundle_base_url` and
  `cdn_authorization`. It recomputes the URLs from the layout and rejects any difference. The
  Global layout is `{root}/asset/{platform}/catalog_{version}[_{locale}].bin` with a sibling
  `.hash`; bundles are in `{root}/asset/{platform}`. JP URLs and schema-1/2 snapshots are
  unchanged. Schema-2 snapshots are refused for Global.
- `catalog_locale` (`en`, `zh-Hant`, `zh-Hans`, `ko`; Global only) selects a localized catalog
  per profile. The default is the base catalog.
- Global downloads read the catalog `.hash` before and after the run. The base hash must match
  the snapshot's `platform_hash`, and any change fails the run without publishing.
- Remote bundle ids `https://dummy.net/asset/{platform}/…` map onto the bundle base. Every other
  absolute URL is still rejected.
- `cdn_roots.*.authorization: none` (HK/EN/KR only; no `username_env`/`credential_env`) sends
  no Authorization header and needs no CDN secret. `basic` stays the default and is required for
  JP.
- Receipts record `catalog_layout`, `bundle_base_url`, `catalog_locale` and `catalog_hash`.
  Verification and export use the stored bundle base instead of stripping the catalog URL.
  Older JP receipts still verify.
- Global examples use the verified server-list CDN roots with anonymous access. Dry-run plans
  show `catalog_locale`.
- Upgrade note: a proxy's `resource_snapshot` needs this updater. Older updaters reject
  schema-3 snapshots.
- **Breaking:** rename the Global Traditional Chinese region from `tw` to `hk`, matching the
  game's own identifiers (`/prod/hk_…`, `l12-prod-hk-…`). All output uses `hk`: job records,
  summaries, receipts, logs, cache identities, regional API routes, publication object keys
  and `{region}`/`{server}` storage templates. Published paths move from `…/tw/…` to
  `…/hk/…`; existing publications are not relocated.
- Accept `tw` only as a deprecated input alias for `hk` in configurations, job requests and
  the `verify-export` CLI argument, logging one warning per process.
- Read API snapshots and on-disk receipts/journals whose region is `tw` as `hk`, so older API
  proxies and existing state keep working. Completion-target identities are unchanged; download
  and export caches keyed by `tw` are missed and rebuilt rather than reused.
- See `docs/REGIONS.md` ("Upgrade to 1.2.1") for migration notes.

## 1.2.0

Restores the reusable service capabilities of the original Haruki asset updater for Sirius.
Sekai chart-hash, character-ID and 3D model adapters are not copied; see
`docs/HARUKI_CONFIG_AUDIT.md` for the field-by-field audit and `docs/RESTORATION_1_2.md` for the ledger.

- Authenticated long-running job service: durable queue, idempotent submission, status and
  progress, cancel/retry, retention, safe restart and shutdown, and offline dry-run planning.
- Service jobs run the real Sirius catalog, download, verification, decryption and export
  pipeline; downloads and decoded exports are reused by verified content identity.
- Native catalog selection with include/exclude filters, priorities and exact Unity types;
  partial selections are never reported as full exports.
- Image, audio and video formats with CLI or FFI media backends, CRI ACB/USM decode or
  preserve policies, raw Unity bundle export, and bounded retry of transient FFmpeg failures.
- Local and S3 publication with verified read-back before cleanup, credential references,
  STS/credential files and public-read policies.
- Separate stage concurrency, resource budgets and CPU policy; TLS, proxies, application logs
  with per-target levels, and access logs with optional templates.
- Durable completion notifications.
- Environment path overrides for every configuration document and optional remote loading of
  the download configuration; all configuration structures reject unknown fields.

## 1.1.0

- Add explicit JP/TW/EN/KR identities and reserve CN without enabling unverified networking.
- Separate region, platform and environment; reject mismatched known service endpoints.
- Document capability boundaries and paired-service upgrade requirements in `docs/REGIONS.md`.
- Validate snapshot region/platform/protocol identity before contacting a CDN; retain legacy JP receipt support.
- Support safe CDN base paths and Android catalog paths without dropping region-specific prefixes.
- Include region/platform in publication names and export summaries; scope cache identities by region/environment/platform.
- Keep Global end-to-end asset acquisition gated on valid observed snapshots and separately configured secrets.


## 1.0.0

- Initial public-release candidate for BanG Dream! Our Notes.
- Replace the pre-release Viola codename with Sirius configuration filenames,
  SIRIUS_* environment variables and container user names. Old names are not aliases.
- Retain the appropriate Haruki derived-from attribution and MIT notices.
- Include runtime files, configuration examples, documentation and licenses in release archives.
- Keep real credentials, downloaded content and private research out of public artifacts.

See README.md for supported features, validated scope and current limitations.
