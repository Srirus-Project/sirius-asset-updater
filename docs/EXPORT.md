# Offline export contract

`export CONFIG` reads a previously downloaded and decrypted publication without accessing
the game API or CDN. It first repeats complete `verify`: missing/changed files, symlinks,
provider discrepancies and catalog/dependency mismatches fail before decoding.

```yaml
input: ./downloads/catalog-example
output: ./exports/run-example
retain_outputs: true
concurrency: 4
cri_key_env: SIRIUS_CRI_KEY
split_acb_xor_env: SIRIUS_SPLIT_ACB_XOR
ffmpeg: /usr/bin/ffmpeg
media_timeout_seconds: 120
max_resource_output_bytes: 2147483648
paths: []
```

The CRI key is a decimal u64. The optional SplitAcb XOR secret is one hexadecimal byte,
with optional `0x` prefix; it is read only for scrambled SplitAcb resources. Real keys are
not distributed. FFmpeg handles video remux/decode and ADX; Rust libraries handle Unity,
MOC3, ACB/AWB and HCA. Python and .NET are not application runtime dependencies.

An empty `paths` selects all remote receipt files. Nonempty paths must exactly match receipt
entries; unknown paths fail. `catalog_files` is the full catalog count and `input_files` is
the selected count, including files that [the CDN did not have](NETWORK.md#missing-files): these are failed
resources. The directory `output` must not exist yet, but its parent directory must. Successful
resources are atomically retained; failures remove partial products and record errors while other
resources continue. Any failure gives exit 1 and complete=false. Cancellation stops new work,
terminates and reaps FFmpeg children, cleans active temporary directories and exits 130.

See [incremental export](EXPORT_CACHE.md) for optional verified decoded-resource reuse
and recovery across retries/restarts.

FFmpeg processes get only a few variables of the environment: `PATH`, `HOME`, `TMPDIR`, `TMP`, `TEMP`, `LANG`,
`LANGUAGE`, `TZ`, what Windows needs to start a process, and all that begin with `LC_`, `LD_`, `DYLD_`, `MALLOC_`
or `MIMALLOC_`. The CRI key and the other secrets of the updater do not reach them. A wrapper script around
FFmpeg has to set other variables itself. Before the first resource, `ffmpeg -version` has to succeed within
`media_timeout_seconds`.

## Outputs

- `summary.json`: success/failure counts, object/output counts, byte totals, kinds and catalog hash.
- `resources.jsonl`: source path/hash, output directory, output paths, lengths, SHA-256 digests
  and available object class/path IDs, names and container addresses.
- Numbered directories: successful retained resources; names from game data are metadata
  and never determine filesystem paths.

Consumers must wait for `complete=true`. `retain_outputs: false` still writes, reads and
validates outputs before deleting each resource's temporary products; report bytes measure
cumulative processing, not final disk use. Concurrency is 1–64 (default 4). Default resource output budget
is 2 GiB, configurable up to 16 GiB. Each external media invocation has a bounded timeout.

## Formats and validation

| Input | Output and validation |
| --- | --- |
| Texture2D / Sprite | PNG, decoded again by a PNG reader; catalog dependencies resolve atlases |
| TextAsset | Original bytes, with names/container addresses in the journal |
| Structured objects | Embedded TypeTree JSON, parsed again; invalid/missing trees fail |
| TypelessData in JSON | Companion `.object.bin`; JSON Offset/Size refers to object-relative bytes |
| Mesh | OBJ; structurally proven empty meshes preserve their JSON instead |
| Shader | Shader text, or explicitly labeled TypeTree JSON when source reconstruction is unsupported |
| Live2D | Header-validated MOC3 with separately exported textures and related JSON; on request the motions as [motion files](#live2d-motions) |
| ACB / inline ACB / SplitAcb | Ordered chunk reconstruction; all physical AWB waveforms to HCA PCM16 WAV with cue mappings; a JSON file for each [cue with blocks](#cues-with-blocks) |
| USM | Video elementary stream and MKV; independent color/alpha tracks; exact decoded frame count |
| ADX | Complete block checks, WAV decode and exact sample-count/rate/channel checks |

An ACB with a sequence that needs an external AWB fails. A cue that refers to a waveform directly, without
a sequence, does not fail its ACB when this waveform is streamed or missing: the cue is left out of the
cue files, and one warning (`cue_without_waveform`) has the number of such cues.

HCA uses the configured key and AWB subkey.
WAV validation checks RIFF length, PCM format, alignment and complete frames. A raw dump is
never used to disguise a failed TypeTree parse. Opaque binary companions are emitted only
after successful structural parsing.

USM remuxing preserves the video codec and uses declared frame rate plus generated timestamps.
Final MKVs are fully decoded and compared with the declared frame count. Color and alpha are
separate outputs, not a composited transparent movie. A plaintext retry is accepted only after
full decode/frame-count validation; `container-mask.json` records the chosen mode without keys.
Older headers that omit audio_codec are treated as ADX and unmasked per original audio packet.

ADX validation avoids discarding complete short final packets that FFmpeg's demuxer may flag
as corrupt. The decode must still exit successfully with no error diagnostics and the exact
expected PCM length. See the [FFmpeg ADX demuxer](https://github.com/FFmpeg/FFmpeg/blob/master/libavformat/adxdec.c).

Success covers the selected receipt and this format contract, not Unity runtime rendering,
scene/animation reconstruction, complete Live2D model3 applications, embedded package assets
or untested future game formats. Synthetic regression tests and optional local FFmpeg/catalog
tests are documented in the main README.

## Cues with blocks

Interactive music is a cue that plays a sequence of blocks (`ReferenceType` 8). The waveforms do not tell
in which order, how loud and how often they are played, so each such cue also gets
`cue-NNNNN.sequence.json` (kind `cue_sequence_json`) beside them. NNNNN is the row of the cue in the cue
table, not the index of a waveform. ACBs in Unity objects have these files too, preserved ACBs do not.

```json
{
  "version": 1,
  "acb_sha256": "<64 hex digits>",
  "cue_row": 3,
  "cue_id": 12,
  "cue_name": "music",
  "names": ["music"],
  "status": "supported",
  "blocks": [
    {
      "index": 0,
      "name": "Block_intro",
      "duration_us": 1000500,
      "playback": "once",
      "loops": 0,
      "transition": { "timing": "division", "divisions": 4 },
      "notes": [{ "at_us": 0, "track": 0, "awb_id": 1, "gain": 0.5 }]
    }
  ],
  "waves": [
    {
      "awb_id": 1,
      "name": "music",
      "sample_rate": 48000,
      "samples": 4096,
      "loop": { "start_sample": 1000, "end_sample": 4096 },
      "file_loop": { "start_sample": 1000, "end_sample": 4096 },
      "files": [{ "path": "00000.wav", "sha256": "<64 hex digits>" }]
    }
  ]
}
```

All times are whole microseconds. Fields whose value would be "none" are absent.

| Field | Meaning |
| --- | --- |
| `cue_id` | Id that the game uses |
| `cue_name`, `names` | Name from which the stable key and the names of the waveforms are made, and all names in the cue sheet. A cue without a name has `UNKNOWN-<row>` and no `names` |
| `blocks[].index` | Position in the sequence. Playback starts with block 0 |
| `blocks[].playback` | `once`: the next block follows; `loop`: the block repeats; `jump`: the block `next` follows |
| `blocks[].loops` | Authored number of repetitions. A `loop` with 0 goes on until the game asks for another block |
| `blocks[].transition` | When a change that the game asks for takes place: at the `block_end`, at the next boundary between `divisions` equal parts of the block (`division`), or `immediate`. The new block starts at its beginning, unless `mode` is 1, as explained below |
| `blocks[].notes` | Waveforms that start `at_us` after the start of the block. A note ends with its waveform or with the block. A waveform with a `loop` repeats this part until the block ends |
| `notes[].track` | Position of the track in the block, which is also the layer of the sequence |
| `notes[].gain` | Volume of the layer times volume of the waveform, 1 is full. Silent notes (0) are kept |
| `notes[].voice_limit_group` | Group that limits how many of its notes sound together. The limit is in the ACF of the game, not in the ACB |
| `waves[].name` | Name of the waveform for this cue, as in its `.cues.json` |
| `waves[].loop`, `waves[].file_loop` | Part that repeats according to the cue sheet and according to the waveform, which is also in the `smpl` chunk of the WAV file. `end_sample` is the sample after the last one. They normally agree |
| `waves[].files` | Exported formats of the waveform in the same directory |

`mode` 1 only matters for a transition with the timing `division`. When it takes place at boundary *k* of the
old block, which is the end of its *k*-th part, the new block starts at its own boundary *k*, and notes
that began before it continue from there. This needs a new block whose own transition is also a `division`
with more than *k* `divisions`. In all other cases, and with the timings `block_end` and `immediate`, the
new block starts at its beginning.

The meaning of the tables is taken from the analysis in Haruki's updater
(`Haruki-Sekai-Asset-Updater@9b9d6e9:crates/sekai-asset-pipeline/src/acb_sequence.rs`), which examined
another game, and was compared with one interactive cue of Sirius. That cue has blocks that play once or
repeat, notes and looped waveforms, but no volumes, jumps or `mode`, and all its transitions wait for the
`block_end`. Categories, which the game uses for its volume settings, are not in the file.

A structure is only described if everything in it is known. Any other column, command or value, tables that
contradict each other, and cues that are too long together (500,000 rows and commands in one bank), give a file with `"status": "unsupported"` and a `reason` instead of `blocks`
and `waves`:

```json
"status": "unsupported",
"reason": "SeqCommandTable[0] has the unknown command 0x92 with [3f, 80, 00, 00]"
```

This is not an error: the waveforms are the same with and without the structure. One warning
(`cue_sequence_unsupported`) for each such cue is in the log. The size limit, cancellation and failures to
write these files fail the resource as for any other output.

## Live2D motions

The game has the motions of a model as fade motions of the Cubism SDK for Unity: MonoBehaviours with the
name `<motion>.fade` that have the keys of all curves. They are always exported as JSON with all of their
fields. With `live2d: {motion3: true}` each one also gives a `.motion3.json` file (kind
`cubism_motion3_json`), the format that other Live2D players read.

- **Curves.** Between two keys Unity evaluates a cubic polynomial. A Bezier segment with its control points
  at one and two thirds of the time is the same polynomial, so the curves are converted and not sampled. A
  straight line becomes a linear segment. If the tangent on either side is infinite, Unity holds the value
  until the next key, which is a stepped segment. Numbers have the full precision of 32 bits.
- **Accuracy.** The segments differ from the fade motion only by the rounding of control points: less than
  0.0001 for values up to 250, which a test checks with generated curves at 240 times a second. The same
  calculation was compared with 536 motions of the game, whose values go up to 344; the largest difference
  was 0.00001. The AnimationClip that the game plays is a second version of the motion. In 532 such clips,
  sampled at four times their frame rate, no value was farther than 0.0001 from the motion file.
- **Frame rate and repetition** (`Fps`, `Loop`) are those of the AnimationClip with the same name in the
  same bundle. A motion without one, like the `misc_*` motions that only play on top of others, has 30 and
  `true`.
- **Targets.** A fade motion does not say what a curve controls. `Opacity`, `EyeBlink` and `LipSync` belong
  to the `Model`. A name that is a part of the model in the same bundle, or that contains `part`, is a
  `PartOpacity`; a parameter of the model never is, whatever its name. All others are a `Parameter`. The
  curves are in this order: model, parameters, parts.
- **Fading times** are written unless the motion has none, which are the negative numbers in its fields.
- Events are not converted. The only event of these clips, `InstanceId`, is a note of the SDK.

Bundles without fade motions, for example with animations of the interface or of 3D models, give no such
file. A motion that is broken or whose clip has no valid frame rate fails its bundle, like every object that
cannot be converted. Files for the model itself, such as `.model3.json`, and expressions are not written.

## CPU worker sizing

Manual `concurrency` remains unchanged by default. Opt in per export profile:

```yaml
concurrency: 4
cpu:
  auto_tune: true
  budget_auto: true
  budget_ratio: 0.75
  reserved: 1
```

With automatic sizing, the CPU budget is `max(1, floor(available CPUs * budget_ratio)
- reserved)`, with saturating subtraction. `budget_auto: false` uses all available CPUs
instead and ignores ratio/reservation for sizing. The worker count is the larger of the
configured concurrency and budget, capped at twice available CPUs and 64, then at the
number of selected resources. For example, 16 available CPUs with the settings above
produce 11 workers. Ratios must be finite, greater than zero and at most one, even when
automatic sizing is disabled. CPU discovery uses Rust's `available_parallelism`, falling
back to one if unavailable; discovery is performed once per export, not continuously.
The application log has an event when the resource pool starts, without the worker count.

This restores the original generic post-process sizing policy. Configured concurrency
is a floor before caps, so a reservation is not a hard CPU-use limit. FFmpeg and native
libraries may use their own threads; use OS CPU quotas for strict isolation. Each job
sizes independently: shared service media/download/upload/byte admission still applies.
Network and media concurrency are not automatically widened, and this option does not
implement CPU load sampling or independent codec/image stage controls. Validate workload
memory and performance before increasing concurrency on a production host.

### Aggregate CPU-stage admission

`cpu.limit_stages: true` enables a shared per-export CPU-stage pool sized from
`budget_auto`, `budget_ratio` and `reserved`, independently of `auto_tune`. It defaults
to false to preserve existing scheduling. CPU availability is captured when loading the
export configuration. With ratio 0.5 and reservation 1 on 16 available CPUs, at most seven
instrumented CPU stages run simultaneously even if the resource worker count is larger.

The pool covers Unity parsing/object conversion, CRI container extraction, HCA decode,
FFmpeg processing children and FFI conversion. Container wrappers release CPU slots before
nested waveform processing; HCA releases before media validation/encoding. An image stage
slot is taken before its CPU slot, and media admission precedes CPU admission. Auto fallback
releases the FFI CPU slot and reacquires for CLI within the original media deadline.
Native admission uses `stage_limits.wait_timeout_seconds`; media keeps its original deadline.
Cancellation and failure release local slots even while waiting for the service pool.

The job service can additionally set `max_cpu_stages: 8` (1..256, omitted/null disables)
to share one pool across all exports, including profiles without a local CPU pool. Both
limits apply when enabled. These bound admitted stages, not OS thread counts or total CPU
percent: codecs may use internal threads, and filesystem/cache hashing and runtime overhead
are outside this pool. Optional sampled CPU throttling is described below. OS quotas remain
necessary for strict process-tree CPU isolation.

### Sampled CPU throttling

```yaml
cpu:
  budget_ratio: 0.75
  reserved: 1
  throttle:
    enabled: true
    sample_ms: 250
```

Throttling defaults off; `sample_ms` accepts 50..60000, default 250. Before starting an
instrumented CPU stage, the exporter waits while its process-tree usage is at least
`100 * effective CPU budget` percent (one fully busy core is 100%). It shares the existing
native admission or media deadline and checks cancellation at most every 20 ms while waiting.
Sampling is cached process-wide and concurrent samplers are serialized with cancellable lock
waits. Enabled static local/service CPU slots still apply; this does not silently disable them.
The process tree includes other export jobs in the same service, so their CPU load can delay a
profile's work. Different profiles keep their own budget threshold.

Linux reads `/proc` counters for the process and current descendants, matching PID/start-time
identities between samples. Exited children cannot subtract CPU consumed by surviving processes;
PID reuse starts a new counter. The initial sample establishes a baseline and admits work.
Short-lived descendants that exit between samples may be missed. Other Unix systems use bounded
`/bin/ps` output (`pid`, `ppid`, `%cpu` only); this may be an OS-averaged usage estimate. The
sampling child has a two-second maximum lifetime within the caller deadline and is always reaped.
Sampler failures stop the affected operation rather than reporting zero CPU. Windows currently
rejects enabled throttling at configuration validation; default-disabled operation remains supported.

This is approximate feedback on admission, with possible short bursts. It does not preempt an
already-running native decoder, change codec thread counts, or enforce a strict CPU percentage.
Keep OS process-tree quotas for hard isolation. CPU configuration affects scheduling only, not
export identities or cache keys. Measure a tuning value on the host that runs the exports; the
defaults are not derived from a benchmark of Sirius resources.

### Linux CPU feedback test

An opt-in test uses a bounded child process with two busy threads to check the actual
`/proc` sampler and admission policy, including deadline, cancellation and recovery:

```sh
cargo test --release --locked -p sirius-asset-admission --lib cpu_throttle::tests::linux_real_child_load_blocks_cancels_and_recovers -- --exact --ignored --nocapture
```

Run this only in an isolated Linux execution budget with at least two CPU cores available.
The child has a 15-second upper bound and is killed/reaped on parent test exit. The parent
requires three consecutive samples above 120%, then verifies that a one-core admission
budget times out under load, responds to cancellation and resumes after the child stops.
Failure to create enough real CPU load fails the test rather than silently skipping it.
This is a short functional check of feedback behavior, not a long-duration throughput or
whole-pipeline performance benchmark.
