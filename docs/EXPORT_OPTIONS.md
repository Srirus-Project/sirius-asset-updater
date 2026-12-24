# Export selection and formats

Download selection operates on catalog labels and dependency closure. Export selection
operates on verified downloaded resources and their decoded Unity objects. Keep the
required downloaded dependencies even when exporting only selected classes.

```yaml
paths: []
selection:
  providers: [unity]
  unity_class_ids: [28, 213]
  embedded_audio: false
image: {format: webp}
audio: wav
```

`providers` accepts `unity` (both encrypted/decrypted Unity bundle providers) and `cri`.
An empty list means both. `paths` selects exact receipt resource paths within these
providers; unknown/excluded paths fail. An empty resulting resource set is an error.
`unity_class_ids` selects exact positive serialized Unity class IDs; empty means all.
For example, 28 is Texture2D, 213 Sprite, 49 TextAsset and 114 MonoBehaviour. Class
filters apply only to Unity objects. Duplicate IDs/providers and class filters with
CRI-only selection are rejected. There is no Sekai category or model-ID translation.

Selected Sprites still resolve atlas dependencies. Referenced helper objects remain
available to readers without being independently exported. Selecting MonoBehaviour
can export JSON, Cubism or embedded SplitAcb data according to the decoded object.
`embedded_audio: false` skips embedded ACB waveform extraction while retaining selected
object metadata/backing bytes. It does not suppress standalone CRI resources; use the
provider selection for those. Selecting only TextAsset does not imply reconstructing
its owning SplitAcb MonoBehaviour. Unsupported or malformed selected data still fails.

## Unity object representation

`selection.unity_class_ids` selects which objects are exported. `read_kinds` independently
chooses their representation using exact positive Unity class IDs:

```yaml
read_kinds:
  default: auto
  classes:
    28: image
    114: typetree_json
    49: object_raw
```

A class override wins over `default`. Omitted policy preserves Sirius's existing native dispatch.
At most 256 class overrides are accepted; incompatible explicit class/mode pairs fail config
validation. An incompatible default for an encountered object fails that resource at runtime.

| Mode | Supported classes | Result |
| --- | --- | --- |
| `auto` | All positive IDs | Existing Sirius class-specific native export |
| `object_raw` | All positive IDs | Exact serialized object bytes as `.object.bin` |
| `typetree_json` | All positive IDs with readable type trees | Explicit JSON; opaque TypelessData also retains backing object bytes |
| `image` | 28 Texture2D, 213 Sprite, 187 Texture2DArray | Configured image rendition(s) |
| `image_archive` | 187 Texture2DArray | Each layer as configured image rendition(s) |
| `audio` | 83 AudioClip | Original encoded audio payload |
| `video` | 329 VideoClip, 152 legacy MovieTexture | Original encoded video payload |
| `text_bytes` | 49 TextAsset | TextAsset byte payload |
| `font` | 128 Font | Native font payload |
| `shader` | 48 Shader | Shader text; unsupported text extraction fails |
| `obj` | 43 Mesh | OBJ geometry; unsupported/empty geometry fails |

Explicit type-tree extraction never falls back to raw bytes. Explicit `shader`/`obj` do not
fall back to the JSON representations available under `auto`. `object_raw` and `typetree_json`
bypass class-specific decoding, including embedded SplitAcb/Cubism processing; these are
representation choices, not a claim to have produced audio/images/models.

Since 1.2.6, `auto` also matches these original shapes:

- MonoBehaviours whose container ends in `.playable` are merged into one pretty JSON per
  container (`playable_json`: `{container, object_count, objects: [{name, asset_type, data}]}`,
  sorted by name, then bundle order) instead of one JSON per object. Explicit `typetree_json`
  merges them the same way.
- A Texture2D without image data (a font atlas Unity fills at runtime) exports its fields as JSON
  (`empty_texture_json`) instead of failing the resource.
- Fonts keep their format: `.otf` for OpenType payloads, `.ttf` otherwise.
- ACB tracks that are not HCA (ADX, or an unknown codec) are published as stored:
  `NNNNN.adx` or `NNNNN.bin` (`acb_raw_waveform`) with their cue metadata.

`object_raw` names
the entire serialized object deliberately: Haruki's `raw` handled some audio/video/font classes
as their extracted payload instead. Do not translate that old spelling without checking intent.

The policy is recorded in `summary.read_kinds` and contributes to cache identity. Any non-auto
policy conservatively sets `full_export=false`, even if all catalog resources were selected;
`full_catalog` continues to describe download selection. Offline verification rejects an invalid
policy or a non-auto policy claiming full native export. Legacy summaries without the field use
the default auto policy. Every output still carries object identity and participates in hashes,
resource limits, staging and publication verification.

This restores general representation control and the native modes listed above. The original
had no Animator-specific reader: Animator/AnimatorController used its generic type-tree JSON path
(with raw fallback), which `auto`/`typetree_json`/`object_raw` and exact class overrides cover; see
[HARUKI_CONFIG_AUDIT.md](HARUKI_CONFIG_AUDIT.md#unity-object-representation-and-animator). Unknown
modes are rejected; no setting is accepted as an unimplemented placeholder.

## Texture arrays

Texture2DArray (class 187) supports `auto`, `image` and `image_archive`. Each layer's mip0
becomes `{file_index}_{path_id}_layer_{layer:04}.{extension}` for every configured rendition.
This matches the original reader's layer scope: lower-resolution mips are not exported and
`image_archive` does not produce a ZIP. Names embedded in the asset never become output paths.
Inline data and catalog-scoped streamed dependencies are supported. Unknown formats, missing
or truncated streams and stripped mip0 fail explicitly.

Layers are decoded sequentially under CPU/image admission and cancellation controls. Native
reader allocation limits and the aggregate resource output budget apply; hashes and parent
object identity cover every image. A later layer/rendition failure prevents partial resource
publication. Synthetic fixtures verify mip stride, orientation and alpha; they do not cover every
texture format of the game.

## Unity media payloads

`auto` and the explicit `audio`/`video` modes extract AudioClip, VideoClip and legacy MovieTexture
payloads through the native Unity reader. Inline payloads and catalog-scoped streamed dependencies
are supported. Missing or truncated external resources fail the resource; there is no HTTP lookup
or arbitrary source-path fetch. `object_raw` still exports the serialized object and does not
resolve its media stream. Type-tree mode remains separate.

Payload bytes are preserved exactly. The Unity `audio_raw`, `video_raw` and `movie_ogv` journal
kinds describe extraction, not transcoding or a successful codec decode. The configured CRI audio
and USM video conversion formats do not apply to these Unity payloads. Audio extensions come from
Unity codec metadata; VideoClip extensions come from the original filename's suffix. Only a
single leading dot plus 1–16 ASCII alphanumeric characters is accepted. Output stems always use
file/object IDs, never the source name/path. File counts, hashes, object identity and aggregate
resource limits apply normally; failed extraction cannot publish a partial resource.

MovieTexture extraction is limited to pre-2019.3 layouts carrying `m_MovieData`; modern layouts
without that payload fail explicitly. Synthetic tests verify serialized layouts and exact opaque
payload bytes, dependency resolution, bounds and publication safety. They do not establish playable
codec coverage for every Unity AudioClip/VideoClip format.

## Image output

PNG remains the default. PNG, WebP without a quality, BMP and TGA use the native Rust encoder
and preserve RGBA. Texture rows retain the existing Unity-to-display transformation;
Sprites are already in display order. Non-PNG results are additionally decoded by
FFmpeg before being recorded. The same per-resource size limit applies to every format.

JPEG requires explicit compositing, for example:

```yaml
image: {format: jpeg, quality: 90, background: [255, 255, 255]}
```

JPEG is lossy and cannot store alpha. Both quality (1..100) and RGB background are
mandatory so transparency handling is intentional. Unknown format options fail parsing.

WebP is lossless, unless it has a quality from 1 to 100:

```yaml
image: {format: webp, quality: 85}
```

libwebp encodes these files with method 5 and sharp chroma subsampling. A higher quality gives a
larger file with fewer changes of the colors.

- The alpha channel is exact at every quality.
- The color of a fully transparent pixel is not kept.
- libwebp takes pictures of at most 16383 pixels in width and height. A picture with a side of 16384
  pixels, which is the most that the format allows, becomes a lossless WebP file of the same name.
  A larger one fails, with or without a quality.
- `max_resource_output_bytes` limits the file. Lossless WebP and JPEG count their input pixels
  against it, too.

Quality takes part in export-cache identity and summaries, and `{format: webp}` serializes as before.
Program versions up to 1.2.9 do not know the option and refuse a summary that has it.

PNG supports `image: {format: png, compression: fast}` with `fast` (default), `default`,
`best` or `oxipng`. These select encoder effort, not image quality: all preserve RGBA and row order.
Encoded file sizes and CPU time depend on image content; `best` is not a promise of a smaller
file for every input. The selected compression participates in export-cache identity and summaries.
Omitted compression and explicit `fast` serialize identically for legacy configuration compatibility.
The same encoded-output limit applies to all modes. Compression on a non-PNG format and unknown
options are rejected rather than silently ignored.

`oxipng` packs the file with [oxipng](https://github.com/oxipng/oxipng) at its preset 2. The file still
has four channels of eight bits and the color of every pixel. It is for exports where size matters more
than CPU time: seven synthetic pictures (drawings, gradients and noise) took 81 % of the bytes of `fast`
and 85 % of those of `best`, with about 50 times the CPU time of `fast` and 1.5 times that of `best`.
Against `best` the gain was between nothing and 27 % per picture.

- A picture of 2048×2048 pixels took about 2 seconds, and larger ones take longer in proportion. The
  CPU permit is held for that time, and a cancelled job waits for the end of it. Keep
  `stage_limits.wait_timeout_seconds` well above the time of the largest picture.
- There is no time limit for one file, because the bytes would then depend on the load of the machine
  and stable publications would upload unchanged pictures again.
- The decoded cache belongs to one build of the program, so every update packs all pictures again.
- Program versions up to 1.2.9 refuse a summary with this setting.

The Haruki options `webp_lossless` and `webp_quality` are one option here: a WebP rendition is lossy
when it has a `quality`. Multiple image renditions use the list form below.

### Multiple image renditions

`image` accepts the existing single object or a nonempty list of format objects:

```yaml
image:
  - {format: png, compression: best}
  - {format: webp}
  - {format: jpeg, quality: 90, background: [255, 255, 255]}
```

Select any combination of PNG, WebP, BMP, TGA and JPEG (one of each, up to five).
Duplicate formats are rejected even if their compression, quality or background differs,
preventing output-path collisions. So a picture cannot have a lossy and a lossless WebP file.
Invalid options and empty lists fail configuration loading.
Lists are canonicalized by format extension; order does not change cache identity. A singleton
list serializes as the legacy object, including omitted/explicit-fast PNG equivalence.

Texture2D and Sprite objects are decoded once. Each rendition is then encoded, written and
verified sequentially under the existing image-stage admission and cancellation controls.
CPU permits are released between encoding and file/decoder I/O. Each file keeps the object's
stable stem with its own extension, carries the same source object identity in the journal,
and contributes its bytes/hash to verification and storage publication. The resource byte
budget applies to the sum of all renditions and other outputs, not separately to each format.
A later encoding/verification/size failure prevents publication of the entire staged resource;
partial results cannot populate a successful decoded-cache entry.

`summary.image` is an object for one rendition and a canonical array for multiple renditions.
Readers that only understand the old object shape must be upgraded before using this setting.
Format membership and per-format options participate in cache identity. The full-export flag
still describes object/provider selection; additional renditions do not broaden that scope.

### Image rules

`image_rules` gives the pictures from some containers other formats than `image`:

```yaml
image: {format: png}
image_rules:
  - pattern: '^Assets/AddressableResources/Adv/.*Thumbnail'
    image: {format: webp, quality: 85}
  - pattern: '^Assets/AddressableResources/Adv/'
    image: [{format: png, compression: best}, {format: webp}]
```

For every Texture2D, Sprite and Texture2DArray the first rule whose pattern matches decides, and its
`image` takes the place of the default one; the two are not joined. `image` has the same form as the option
of that name. A picture that no rule matches, or that has no container, uses the default. There is no list
of excluded paths: write a rule with the default formats before the general one.

A pattern is matched against the path that the object has in the container list of its bundle, without the
extension of the file name. This is the path in the Unity project, with `/` between its parts. It is
neither the path of the bundle nor the key of the published file. Keys of the
[stable layout](STABLE_LAYOUT.md) are usually lowercase and have lost their first directories, so a path
copied from a public address does not match:

| Key of the file | Path that the rules see |
| --- | --- |
| `adv/chat/back.png` | `Assets/AddressableResources/Adv/Chat/back` |

For the picture in this row `^adv/chat/` and `[.]png$` match nothing, while `/Adv/Chat/` and
`(?i)/adv/chat/` match. The container of every exported object is in `resources.jsonl`, as
`outputs[].object.container` with its extension.

There may be up to 64 rules. Their patterns are [Rust regular expressions](https://docs.rs/regex) of up to
1024 bytes, each of up to 1 MiB when it is compiled. An empty or repeated pattern, an empty list of formats
and invalid options of a format fail configuration loading.

The summary has the rules as `image_rules`, and as `unused_image_rules` the patterns of those that decided
about no picture. That is usually a mistake in the pattern, or an earlier rule takes all of its pictures.
It is no error, since a selective export may just not have any. With `raw_bundles.mode: only` no picture is
decoded, so the list has every rule. Offline verification compares this list with the records. Without rules
the summary has neither field. Program versions up to 1.2.9 refuse a configuration with rules and ignore
both fields of a summary.

Any change of the rules, their order included, gives every resource a new
[cache identity](EXPORT_CACHE.md), also the resources without pictures. The next export then decodes
everything again. An export without rules keeps the entries that it had before this option existed.

## Audio output

`audio: wav` preserves existing PCM WAV output. `audio: flac` uses FFmpeg after native
HCA or verified ADX decoding, then decodes the FLAC back to PCM and compares channel
count, sample rate and every sample with the source WAV. Only after this check succeeds
is FLAC recorded and the intermediate WAV removed. FLAC uses compression level 12, like the
original (since 1.2.6; both backends). Cue metadata remains unchanged.
This applies to embedded ACB, standalone ACB and USM audio. Matroska video muxing keeps
the selected WAV/FLAC audio and original video stream; alpha video handling is unchanged.

`audio: mp3` adds a lossy compatibility file using FFmpeg/libmp3lame and also records the
original decoded PCM WAV. MP3 never replaces the preservation source. Subsequent USM video
muxing uses that WAV, avoiding an extra lossy intermediate before MP4 encoding.

The encoder preserves mono/stereo and native MP3 sample rates: 32/44.1/48 kHz at 320 kbit/s,
16/22.05/24 kHz at 160 kbit/s, and 8/11.025/12 kHz at 64 kbit/s: the highest rate MP3 allows for
each sample rate, which is what the original's `-b:a 320k` yields (since 1.2.6; 192/128 kbit/s
before). Unsupported rates, empty PCM
or more than two channels fail explicitly; no implicit resampling or downmixing is performed.
The complete MP3 is decoded with errors treated as failures. Channels and sample rate must
match; sample-frame count may differ by at most 1,152 for codec framing/padding. This verifies
structure/duration, not lossless PCM equivalence. Both WAV and MP3 count toward the resource
output budget, journal, storage publication and independent hash verification.

Audio accepts either a legacy scalar or a nonempty list, for example `audio: [wav, flac, mp3]`.
All seven nonempty combinations are supported. Empty, duplicate and unknown formats are errors.
Selections are canonicalized, so list order and scalar-versus-singleton syntax do not change
cache identity or summary representation. Codec quality tuning remains fixed as described above.

When MP3 is selected without FLAC, WAV remains as the lossless preservation output even if not
explicitly listed. With `[flac, mp3]`, every conversion/verification completes before the temporary
WAV is removed; FLAC is the preservation and video-muxing source. Explicit WAV always remains.
Each retained output is recorded exactly once and counted toward the same resource byte budget.
Old scalar configuration and schema-4 summaries remain readable; multi-format summaries serialize
`audio` as a canonical array, which consumers must allow.

## Video output

`video` accepts `source`, `mkv` (default), `mp4`, or `mkv_and_mp4`.
All modes retain native demuxed video streams with their actual M2V/IVF extensions and the
selected decoded WAV/FLAC audio. Sirius can carry either video codec; `source` does not rename
IVF as M2V. It uses a temporary MKV for full decode/frame-count verification, then removes that
container. MKV remuxes the original video and selected audio without re-encoding.

MP4 is an additional compatibility rendition: H.264/libx264, medium preset, CRF 18,
YUV420P, AAC 192 kbit/s and fast-start metadata. This rendition is lossy; original video and
WAV/FLAC audio remain the preservation outputs. `mp4` removes the intermediate MKV after
validation, while `mkv_and_mp4` retains both. Only the CRF can be changed (see
[below](#quality-of-the-mp4)); FFmpeg must provide libx264/AAC. Unsupported dimensions or
encoder failures fail the resource rather than silently resizing/padding or changing the
requested format.

Every output container is fully decoded and its video frame count checked against the USM
metadata. The existing media deadline, cancellation and output-byte budget apply. USM color
and alpha streams remain in separate directories: MP4 is not a combined transparency export,
and its alpha rendition is also lossy. Native alpha streams remain intact.

Video mode is recorded in schema-4 summaries and participates in decoded-cache identity.
Existing configurations keep MKV behavior; existing summaries without `video` read as MKV.
Unity/CRI parsing is native Rust. FLAC/MP3/MP4 encoding uses the configured `media_backend`
(`cli` default, `ffi`, `auto`; see [MEDIA_FFI.md](MEDIA_FFI.md)); stream-copy muxing, ADX decoding
and independent verification always use the configured FFmpeg executable.

The original `video.direct_mp4` switch is intentionally not restored. In the original it only
applied when MP4 was the sole video format and made FFmpeg read the USM container directly,
producing MP4 without an M2V. Sirius demuxes USM natively, always retains the elementary stream
as the preservation output and verifies every container's frame count against USM metadata, so
there is no MP4-only output shape to select. See [HARUKI_CONFIG_AUDIT.md](HARUKI_CONFIG_AUDIT.md).

### Quality of the MP4

The object form of `video` sets the constant rate factor (CRF) of x264:

```yaml
video: {format: mp4, crf: 23} # or mkv_and_mp4
```

`crf` is a whole number from 1 (best) to 51 (smallest file); 18 is the default. Six steps more give about
half the bitrate. Both media backends use the same value. `crf` with `source` or `mkv` is an error,
because these modes encode nothing.

The value takes part in cache identity and is recorded in the summary. With another value than 18,
`summary.video` is an object such as `{"format": "mp4", "crf": 23}`. Otherwise it is the plain name, as
before, also when the configuration has the object form. Readers that only know the name must be upgraded
before you use the option; program versions up to 1.2.9 refuse to verify or publish such an export.

## Live2D motion files

```yaml
live2d: {motion3: true}
```

This writes a `.motion3.json` file for every Cubism fade motion, in addition to the JSON with its fields. It
is off by default. [Live2D motions](EXPORT.md#live2d-motions) describes the files. In the
[stable layout](STABLE_LAYOUT.md) `<motion>.motion3.json` is beside `<motion>.fade.json`.

Fade motions are MonoBehaviours. So the option is an error if `selection` leaves out Unity bundles or class
114, or if `read_kinds` has another mode than `auto` for this class. AnimationClips (class 74) and models do
not have to be selected: they are read from the bundle where a motion needs them. With
`raw_bundles.mode: only` nothing is decoded, so the option is accepted and has no effect, like
[the other settings of the decoders](HARUKI_CONFIG_AUDIT.md#raw-only-exports).

The summary has the option as `live2d`, and it is a part of the [cache identity](EXPORT_CACHE.md). So
switching it on decodes every resource again. While it is off, summary, cache entries and files are the same
as without this option. Program versions up to 1.2.9 ignore the field of the summary and give the motion
files other keys, so do not publish such an export with them.

## Receipts and completeness

Export summary schema 4 records selection, image/audio/video formats, selected/skipped Unity
object counts and `full_export`. Resource journals report the same object counts and
identities for outputs. `unity_objects` counts all source objects; selected and skipped
counts explain a successful subset without concealing omitted objects.

- `full_catalog`: every remote catalog resource was included as an input.
- `full_export`: full catalog scope with all providers/classes and embedded audio enabled.
- `complete`: all selected resources succeeded and at least one output was generated.

These scope flags do not imply completion on their own. A proven full export
requires `complete=true`, `full_catalog=true`, `full_export=true`, zero failures and
independent retained-file verification. A subset may complete successfully while
`full_export=false`; selecting classes absent from all inputs cannot report success.
Legacy summaries missing new fields deserialize conservatively with `full_export=false`.

## Resource and media concurrency

`concurrency` bounds concurrently processed resources (1..64, default 4). `media_concurrency` separately
bounds FFmpeg processing children shared by those resource workers (1..4, default 2).
Native parsing/image conversion can progress while other resources wait for a media slot.
Audio conversion, video remux/encoding and independent decode validation share this limit;
the one-off executable version probe precedes resource execution.

`media_timeout_seconds` covers both admission wait and subprocess execution. Waiting observes
cancellation at most every 20 ms and never launches a child after a cancelled/expired admission.
A slot is released on normal completion, cancellation, deadline or spawn failure. Existing child
cancellation/deadline handling kills and reaps the process before returning.

Limits apply per export job, not host-wide: multiply the media limit by active service jobs when
planning capacity. A lower media limit may require a longer media deadline for long videos.
The default permits two processing children rather than tying child count to four resource workers.
Set 4 explicitly for the previous potential parallelism. These options control scheduling, not
output identity, and do not invalidate content caches by themselves. They are not hard RSS limits;
output byte budgets, download concurrency and storage upload concurrency are separate controls.

Resource workers are explicitly configurable beyond four for larger hosts. Automatic widening
is opt-in through [CPU worker sizing](EXPORT.md#cpu-worker-sizing). Each worker can hold a decoded resource and its dependencies; configure
`max_in_flight_bundle_bytes` and OS memory limits before increasing the worker count for large
assets. Media admission remains separately bounded by `media_concurrency` and the service's
`max_media_processes`; increasing resource workers does not bypass those limits. Job concurrency
can multiply resource workers across regions. Sampled CPU throttling is described in [CPU policy](EXPORT.md#sampled-cpu-throttling); automatic sizing of individual stages is described under [Automatic stage widths](#automatic-stage-widths).

## Media process retry

```yaml
media_retry:
  attempts: 1        # 1..8; 1 (default) = no retry
  delay_ms: 1000     # 0..60000, first backoff
  max_delay_ms: 4000 # 0..60000, >= delay_ms
```

This restores the original `execution.retry` for FFmpeg commands. Each FFmpeg child launched
by the exporter (CLI FLAC/MP3/MP4 encoding including the Auto CLI fallback, USM remux, ADX
decoding and the independent decode checks) is retried only after a failure classified as
transient by the original's rules: a spawn error of kind interrupted, timed out, would block,
broken pipe or connection reset/aborted/refused, or `ETXTBSY`; or a failed exit/diagnostic whose
status or stderr contains `timed out`, `timeout`, `connection reset|refused|aborted`,
`temporarily unavailable`, `broken pipe`, `i/o error`, `input/output error`, `signal` or
`killed` (for example a child killed by a signal). Other nonzero exits and missing executables
fail at once. The backoff doubles from `delay_ms` up to `max_delay_ms`, without the original's
jitter because these are local processes rather than a shared remote endpoint.

Semantics:

- Cancellation and the media deadline are never retried. All attempts, admission waits and
  backoff share the one `media_timeout_seconds` deadline of the operation (for encoding, the
  same deadline that covers stage admission and Auto fallback); a retry whose backoff would end
  at or after it is not attempted, so retry never extends the media timeout or the job deadline.
- Backoff checks cancellation at least every 20 ms and holds no local/shared media slot or CPU
  permit; each attempt reacquires them within the deadline. An `audio_encode`/`video_encode`
  stage slot and the resource's byte budget stay held across attempts, as for Auto fallback.
- A file the command writes without `-y` is removed before the next attempt, so no attempt sees
  a partial output; commands using `-y` or `-progress` truncate their target.
- Only the process is retried. Verification of a produced output (frame count, PCM roundtrip,
  WAV length/format, MP3 duration) is not: the original never retried beyond the command, and a
  mismatch of deterministic input would recur. FFI conversions are not retried either; the
  original classified FFI errors as non-retryable, and Auto still falls back to CLI once.
- `summary.json` records `media_retries`, the number of retries started. Retry log events carry
  only the number of the retry, never paths or FFmpeg stderr.

The policy is scheduling only: an accepted output passes the same verification regardless of how
many attempts it took, so `media_retry` is not part of decoded-cache identity.

## Independent decoder stages

Each export profile may constrain specific processing stages independently:

```yaml
stage_limits:
  acb: 2
  usm: 1
  hca: 4
  image: 4
  audio_encode: 2
  video_encode: 1
  wait_timeout_seconds: 3600
```

Each stage defaults to omitted/null (no additional limit), or accepts 1..64. ACB slots cover
container parsing, waveforms and their publication, including embedded and SplitAcb containers.
USM slots cover one color/alpha container's extraction, decoding, validation and output, including
its plaintext fallback. HCA slots cover native PCM decoding in both ACB and USM and are released
before media validation or optional audio encoding. Image slots cover Texture2D/Sprite decoding
and image encoding; the encoded bytes may remain resident while output is written.

Admission checks cancellation at least every 20 ms. `wait_timeout_seconds` (1..3600) bounds
waiting for each stage, not the synchronous decoder's execution. RAII releases slots on success,
error or unwind. Workers acquire container stages before HCA/media; no stage recursively acquires
itself. Waiting still occupies a resource worker, so these controls do not guarantee fair task
ordering. They do not impose a memory ceiling. Decode-cache
hits bypass these stages; scheduling controls do not change cache identity. Limits are per export,
with existing shared service media and byte budgets still applying across jobs.

`audio_encode` limits FLAC/MP3 conversions and `video_encode` limits MP4 conversions.
Both apply to CLI, FFI and Auto; Auto holds its encoding slot across FFI failure and CLI
fallback. Encoding slots are acquired before the existing local/shared media slots, and
all waits and attempts share the original `media_timeout_seconds` deadline. The stage wait
limit may shorten admission but never extends the media deadline. Stream-copy remuxing,
ADX decoding and independent output verification remain under the general media gate; they
do not acquire an encoding slot. These are per-export caps, with no change to default output
formats or decoded-cache identity.

### Automatic stage widths

`stage_limits.auto_tune` defaults to false, preserving the optional explicit caps above.
When enabled, omitted stages receive a CPU-budget-derived cap. Existing explicit stage
values remain upper bounds; automatic sizing never widens them. The budget uses the
profile's `cpu.budget_auto`, `budget_ratio` and `reserved` with the CPU count captured when
loading the export profile. ACB, USM, HCA, image and audio encoding use the budget clamped
to 1–64. MP4 encoding uses half the budget, rounded down and clamped to 1–64, because both
current CLI and FFI video encoders use two encoder threads. A budget below two still
allows one video conversion. These are admission estimates, not benchmark-optimal widths
or a guarantee about total decoder/codec threads or measured CPU utilization.

```yaml
cpu:
  auto_tune: true
  budget_ratio: 0.75
  reserved: 1
stage_limits:
  auto_tune: true
  usm: 2
  video_encode: 1
```

Worker sizing (`cpu.auto_tune`), aggregate CPU admission (`cpu.limit_stages`), sampled throttling
and stage sizing are independent switches. All configured worker/media/service and byte-budget gates
still apply; automatic stage sizing does not increase `media_concurrency` or a service's shared
media/CPU limits. Scheduling configuration remains outside the content-cache identity, so changing
it alone does not invalidate verified export results. This policy intentionally does not import
corpus-specific Sekai performance ratios. Measure the throughput with your own profile and host
before you change widths.

## Raw Unity bundles

`raw_bundles` publishes verified stored Unity bundle bytes, after download decryption when
applicable. It is independent of object representation (`object_raw` is one serialized object).
Omit it to keep decoded-only behavior:

```yaml
raw_bundles:
  mode: alongside
  include: ['\.bundle$']
  exclude: ['debug']
  output_prefix: raw
```

`alongside` adds matching Unity bundles to the usual decoded outputs. `only` selects matching
Unity bundles without invoking Unity/CRI decoders or FFmpeg; `cri_key_env` and `ffmpeg` may be
omitted in that mode. Standalone CRI resources are excluded from raw-bundle selection. Regexes
match Sirius receipt relative paths, with empty include meaning all Unity bundles and exclusion
winning. Both lists together take up to 128 patterns of up to 4096 bytes, each of up to 10 MiB when it
is compiled; the configuration check refuses anything beyond. These filters operate within the downloaded catalog
selection and export `paths`/provider selection; they do not download unselected resources or
invent Sekai categories. Raw-only empty selections fail.

Each bundle is stored at `{resource_index}/{output_prefix}/{source_relative_path}`. Prefixes
must be safe relative paths inside the staged export; choose the storage provider directory/prefix
for external placement instead of bypassing publication with an arbitrary output directory.
Original Sirius filenames/extensions are preserved. Records use kind `raw_bundle`, the complete
stored-source SHA-256 and no object identity. Copying is streamed and cancellable, shares the
resource output budget with decoded images/audio, and verifies the source hash before publication.
Any copy/decode failure prevents publication of that resource, including previously staged files.

Raw policy contributes to decoded-cache identity and is recorded in the export summary. Offline
verification checks raw paths, source hashes and policy; normal storage publication uploads and
reads back raw files alongside receipts. Raw-only always sets `full_export=false`, even when all
catalog resources are represented. `full_catalog` remains an independent scope declaration;
retained raw bundles alone never satisfy full decoded acceptance.

### Dependencies of raw bundles

A client cannot load a bundle without the bundles that it needs. `include_dependencies: true` (default
false) copies these too, directly and through each other, as the catalog names them:

```yaml
raw_bundles:
  mode: only
  include: ['^spot_assets_']
  include_dependencies: true
```

- `include` and `exclude` choose the bundles to start with. They do not apply to dependencies.
- Every dependency has to be part of the export. If the download [selection](SELECTION.md), `paths` or
  `selection.providers` leaves one out, the export fails before its first resource with the code
  `invalid_selection`, and its message names this bundle and the one that needs it.
- A dependency that [the CDN did not have](NETWORK.md#missing-files) is no reason to stop. It is a failed
  resource of the export, and the bundles that need it are copied.
- Bundles inside of the application itself are not on the CDN and never part of a download, so nothing is
  said about them. In the investigated catalogs these are some shaders and fonts and
  `shared_monoscripts.bundle`, which most assets need. Standalone CRI resources are not copied either.
- `resources.jsonl` records for each copy whether the patterns select it (`"raw_bundle":"selected"`) or
  another bundle needs it (`"dependency"`). Offline verification accepts a copy that the patterns do not
  select only as a dependency; it does not read the catalog, so it cannot repeat the search.
- The reason belongs to the decoded-cache identity, because a change in other bundles can add or remove
  the copy of an unchanged one.

Without the option, records, summaries and cache entries are the same as before it existed. Versions up
to 1.2.9 do not know it and refuse to verify or publish an export that used it.

## CRI container decoding policy

ACB/USM inputs can be retained as containers instead of decoded:

```yaml
cri:
  acb: preserve # decode (default) | preserve
  usm: decode   # decode (default) | preserve
```

`acb: preserve` records `container.acb` containing the exact ACB bytes presented to the
reader. For embedded SplitAcb this means after chunk reassembly/XOR restoration, inside the
parent object's export directory; the original serialized backing bytes still follow normal
Unity export rules. It does not extract waveforms, decode HCA or apply the audio format list.
`usm: preserve` records the original `container.usm` before alpha-channel splitting, demux or
transcode. Its contents retain the container's original encoding/encryption; this is not a
claim of playable decoded media. Unknown CRI signatures still fail.

Outputs use `cri_acb_container` / `cri_usm_container` journal kinds and participate in ordinary
hashes, parent object identity, aggregate limits, staging, cache and storage verification.
A preservation policy always makes `full_export=false`, including for a full-catalog download.
Offline verification rejects container records under a contradictory decoded policy or a false
full-export claim. Default/explicit decode keeps the previous decoding behavior. The existing
run-level CRI key and FFmpeg configuration remain required for normal export jobs because other
selected Unity/CRI stages may need them; the preservation stage itself invokes neither decoder
nor FFmpeg. Use raw_bundles.only for the separate decoder-free Unity-bundle publication workflow.

This restores explicit control over whether selected CRI containers are decoded. It does not
copy the old HCA flag: the audited Haruki native ACB path with `hca.decode=false` extracts tracks
in memory, returns no track outputs and subsequently removes on-disk source ACBs. It is not a
reliable raw-HCA export operation. Standalone encoded-HCA extraction and further CRI-stage skip
policies require separate applicability/fixture work.
