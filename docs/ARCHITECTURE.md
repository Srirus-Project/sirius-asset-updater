# Asset updater architecture

The repository is one Cargo workspace. The root package `sirius-asset-updater` is the program;
everything else lives in library crates below `crates/`. A crate directory `crates/NAME` holds the
package `sirius-asset-NAME`. The libraries are internal: only the command line, the configuration
documents, the HTTP API and the files on disk are contracts for users.

## Crates and dependency direction

A crate uses only crates of lower layers, never one of its own layer. The exact edges are listed in
`scripts/architecture.toml`, and CI compares them with the manifests.

| Layer | Crate | Responsibility |
| --- | --- | --- |
| 0 | `core` | Errors, regions, providers, cancellation, secret variables, patterns, log targets, program identity, the form of stored fields. No file or network I/O |
| 1 | `files` | Digests, bounded copies, staged writes, locks, cache limits and named path rules. The only place that hashes file streams |
| 1 | `config` | YAML documents with `SIRIUS_*` environment overrides |
| 1 | `admission` | Gates, byte budgets, stage limits, CPU policy and throttle |
| 1 | `cri` | ACB, HCA, ADX and USM: bytes in, waveforms and streams out |
| 2 | `logging` | Log destinations, levels and the application log |
| 2 | `catalog` | Snapshots, Addressables catalogs, selections, plans, receipts and offline verification of a download |
| 2 | `journal` | Export records: recorded options, resource records, summary, raw-bundle rules and verification of an export |
| 2 | `media` | FFmpeg as a process or as the optional in-process library |
| 3 | `layout` | Keys of published objects, computed from records alone |
| 3 | `unity` | Unity bundles, object decoding and image encoding |
| 3 | `client` | Game API and CDN client; one complete download and its atomic publication |
| 3 | `jobs` | Durable job ledger and completion outbox |
| 4 | `storage` | Publication of verified exports to local directories and S3-compatible storage |
| 4 | `export` | One offline export: queueing, permits, engine calls, records and the decoded-output cache |
| 5 | `app` | Use cases of the service: scheduling, the job pipeline, dry runs and completion delivery. No HTTP |
| 6 | `http` | Listener, TLS, authentication, routes and access log. No pipeline logic |
| 7 | root | Command line, source of the configuration document, composition and program identity |

`testkit` stands outside the layers. It builds synthetic catalogs, bundles and audio and runs fake
servers. It depends on no other workspace crate and may only be a dev-dependency. Tests have one more
edge: `client` uses `export` and `journal` there, because one test follows a download through its export
(`crates/client/src/tests/flow.rs`).

`scripts/check-architecture.py` also enforces these rules:

- Every engine and framework has one owner: unity-rs in `unity`, cridecoder in `cri`, rsmpeg in
  `media`, OpenDAL and reqsign in `storage`, axum in `http`. No other crate names their types,
  except that `testkit` builds its fixtures and servers with cridecoder and axum.
- JSON is `sonic-rs` and YAML is `yaml_serde`. `serde_json`, `serde_yaml` and a Python or .NET
  runtime are not dependencies.
- `layout` only computes: no file system, environment, network, process or tokio.
- `CARGO_PKG_*` is read only by the root, which passes its identity down.
- Every log event names its target with a constant from `crates/core/src/log.rs` and has only fields that
  the log writes; the filter drops all others.
- A source file has at most 500 lines without its tests.

The script reads sources and manifests only, so it needs neither Cargo nor Git. There are no
exceptions: a problem is fixed, not excused.

Reviews keep the rest:

- `core` has the error type of the program, with a stable `code()` for log events and job records.
  A record adds the status of a refusing server and has three codes of its own for a job that ends
  without an error of a step: `worker_panicked`, `service_interrupted` and `partial_failure`
  ([the list](JOB_SERVICE.md#failed-jobs)). Other crates may have narrower types for their own
  callers. No error text, record or log event contains a secret.
- The log writes only the fields that `crates/logging/src/layer.rs` permits. A new field is added there and to
  [APPLICATION_LOG.md](APPLICATION_LOG.md) on purpose.
- Limits that belong to the process, such as CPU permits and stage gates, are passed as runtime
  values. They are not hidden in a configuration structure, because the configuration is recorded.
- Path and name rules differ on purpose (catalog paths, storage prefixes, readable keys). Each rule
  has a name and one definition; similar rules are not merged.
- A trait exists only where there is a second implementation.

## One run

Download, verify, export, verify the export, publish. The CLI runs each step as a command of its
own; a service job runs them in sequence, according to its operation and profile.

Each step reads the finished directory of the step before it and verifies that directory first. A
step writes to private staging and makes a result visible only when it is complete: a download as a
whole, an export one resource at a time, a publication by the receipt it writes last. A failed or
cancelled download or export removes its staging and leaves the results of earlier runs untouched.
A publication cannot take back what it has uploaded: a failed versioned one can leave an incomplete
prefix without `complete.json`, and a failed stable one a mix of old and new files, see
[STABLE_LAYOUT.md](STABLE_LAYOUT.md#what-a-publication-writes).

### Download

The client reads a validated Game API snapshot, downloads the version-pinned catalog and, when
configured, the remote assets. All of it goes to one private staging directory that is renamed into
place only after the complete operation succeeds.

The runtime property `Fwk.Resource.RemoteAssetDir` resolves exclusively to the pinned version
directory. Absolute URLs must have the same exact directory prefix. Unknown providers and unsafe
paths fail the update before any resource request. Embedded RuntimePath locations are recorded but
not downloaded: a CDN client cannot recover files that ship only inside an installation package.
[Region support](REGIONS.md) describes the JP and Global layouts.

Encrypted bundles, plain Unity bundles and CRI resources are distinct provider classes. Only the
encrypted provider uses the optional bundle key. The nonce uses the original basename, including any
hash: `SHA256(seed || UTF8(basename))[:8]`. AES-128-CTR uses this nonce followed by a big-endian
64-bit counter that starts at 0. Only the first `min(16384, size)` bytes change. Plain and decrypted
bundles must start with `UnityFS`; this is a header check, not a full Unity parse. CRI files stay
byte for byte as they were downloaded.

Transport failures, HTTP 429, 5xx and files of another length than the catalog names get three attempts
by default with exponential backoff; deadlines and retry policies are [configurable](NETWORK.md). A
retry restarts its unpublished file, and there is no HTTP Range append. 401/403/404, redirects, malformed
catalogs, size violations and decryption failures are terminal. Credentials are scoped to their origin
and never written to receipts.

With `max_missing_files` a run may finish without a few files that the CDN does not have. It decides that
at the end: a file is [missing](NETWORK.md#missing-files) if the CDN refuses it a second time and still
serves one of the others. The receipt names the missing files, so that every later step can count them. The
default is 0, and then the first refusal ends the run.

After all files are ready, the client reads the snapshot again. It must be fresh and match the
original resource version, platform hash, CDN and credential reference. With `refresh_token_env` the
client uses a separate API-scope bearer token to call the Game API `/system` route at startup,
between batches after the configured interval (120 seconds by default) and before publishing.
Without it another caller must keep the observations of the Game API fresh. Maintenance, a failed
refresh or a changed identity stops the run.

The optional cache keeps the downloaded bytes, including ciphertext, across failed and cancelled
runs and across resource versions. Its identity is the content that the catalog names for a file (hash,
CRC and size) together with region, environment, platform, CDN root, relative path and provider; a file
without a reliable description belongs to the catalog URL and SHA-256 instead. Every hit is checked for
size and hash and copied into the new staging directory. A hit that cannot be decrypted is downloaded
once and replaced; decryption never changes cached bytes. An entry is committed only after the provider
validation, and a writer lock serializes the users of one cache. After the publication, optional limits
remove the least recently used entries, but never those of the current plan.

### Export

An export first verifies the complete download. It then exports Unity objects, reconstructs inline
and SplitAcb audio, decodes physical AWB waveforms and demuxes the color and alpha tracks of USM
files. Video is remuxed and fully decoded, and its frame count is checked. Only successful resources
are kept, each with an atomic rename; the summary stays incomplete when any selected resource fails.
A file that the download had to leave out is a failed resource from the start, and the bundles that need it are
decoded without it.
Validation mode does the same work and removes the outputs of a resource after recording their
digests. See [the export contract](EXPORT.md) for formats and limits, and [incremental
export](EXPORT_CACHE.md) for the decoded-output cache.

Permits are always taken in this order, so that two exports in one process cannot block each other:

1. the stage of the container (ACB or USM);
2. the stage of the codec inside it (HCA, image, audio encoding or video encoding);
3. a media slot, for an FFmpeg conversion;
4. a CPU permit, and last the CPU throttle.

A media slot or CPU permit of the export comes before the one of the service. An FFmpeg attempt
holds both kinds; the pause before a retry holds neither. [Export options](EXPORT_OPTIONS.md)
describes the settings.

### Publication

The publisher verifies the export again and uploads it, either as a new versioned publication or
into a [stable readable layout](STABLE_LAYOUT.md). Receipts are written last. See
[storage](STORAGE.md).

### Service start

A service opens in a fixed order: logging, TLS and User-Agent checks, resource limits, the documents
of all profiles, the [stable trees](STORAGE.md#one-tree-for-one-region) of different regions, the
service token, completion receivers, access log, output directory, job ledger, completion outbox.
The order decides which error an operator sees first and which files a refused start leaves behind,
so changing it changes behavior.

## State on disk

| State | Written by | Format |
| --- | --- | --- |
| `receipt.json`, `locations.json`, `catalog_main.bin`, `assets/` | `client` | types of `catalog`, names in its module `directory` |
| Download cache | `client` | identity in `crates/client/src/cache/identity.rs` |
| `resources.jsonl`, `summary.json` | `export` | types of `journal`, names in its module `directory` |
| `verification.json` | `app`, from the verification in `catalog` | types of `catalog` |
| `export-verification.json` | `app`, from the verification in `journal` | types of `journal` |
| Decoded-output cache | `export` | identity in `crates/export/src/cache/scope.rs` |
| `jobs.json`, with the completion outbox | `jobs` | schema number in the file |
| `complete.json` or `_sirius/`, in the destination | `storage` | types of `storage` |
| `publication.json` | `app`, from the result of `storage` | types of `storage` |

Files of earlier versions must keep working after an update:

- A new stored field is optional, and it is absent while its option has the default value.
- An option that changes output joins the identity of the decoded-output cache. That identity also
  contains a digest of the program, so another build never reuses an entry.
- The stored request of a job refuses unknown fields. An older version could not run such a job as
  intended.
- The job ledger and the export verification refuse a schema number they do not know.

`tests/golden_*.rs` runs the program and compares its files, output and errors with stored results.
See `tests/fixtures/golden/README.md`.

## Deliberate boundaries

- **No background scheduling.** Background scheduling is not implemented, and that is a decision,
  not a gap. No timer starts a download or an export: work begins with a command or an HTTP request.
  The service's workers only run jobs that are already queued and deliver completion notices. The
  API proxy or an external scheduler detects new versions and submits jobs; [update
  triggers](UPDATE_TRIGGERS.md) explains why there is only one such owner.
- No game accounts. The updater never registers, logs in or stores a player account; it reads
  snapshots from the API proxy.
- Receipts prove integrity, not origin. SHA-256 values describe received and stored bytes and are
  not compared with a trusted remote manifest.
- No guessed fallback. An unknown provider, layout, region or option stops the work with an error.

## Where to change something

| Change | Place |
| --- | --- |
| Download, retry or proxy behavior | `client` |
| Catalog format or plan | `catalog` |
| Decoding of a Unity class | `unity`; the call and the record in `export` |
| CRI format | `cri` |
| FFmpeg arguments | `crates/media/src/args.rs`; the in-process backend in `crates/media/src/ffi` |
| Recorded export option | `crates/journal/src/options`, and the cache identity in `export` |
| Kind or name of an output that another crate looks for | `crates/journal/src/outputs.rs` |
| Readable object key | `layout` |
| Upload, prune or receipt of a publication | `storage` |
| Job lifecycle | `jobs` for stored state, `app` for behavior |
| Route, status code or authentication | `http` |

Unit tests stand beside the code they check. Tests that need synthetic input or a fake server use
`testkit`; where fixtures come from is written in `tests/fixtures/README.md`.
