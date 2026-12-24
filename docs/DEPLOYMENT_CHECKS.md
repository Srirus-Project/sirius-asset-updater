# Deployment checks

1. Start Sirius API Proxy with matching environment/client/CDN settings. Use
   `sirius-asset-config.example.yaml` as the updater template and keep secrets in the
   environment. `SIRIUS_ASSET_CONFIG_PATH` selects the configuration, or `SIRIUS_ASSET_CONFIG_URI` reads it
   from an `fs`/`s3` source ([REMOTE_CONFIG.md](REMOTE_CONFIG.md)); never set both.
2. Set `SIRIUS_INTERNAL_TOKEN` for snapshot reads and a different `SIRIUS_API_TOKEN` for
   optional version refreshes. CDN username/password are separate and only go to their
   configured origin. Supply bundle key/nonce seed only when decryption is enabled.
3. Run `sirius-asset-updater check` offline. Run `probe` to inspect API readiness without
   contacting the CDN. Maintenance, stale snapshots or unknown credentials must stop the run.
4. Run the updater. Enable the example's `assets` section for full resources; otherwise
   it publishes only the catalog. Enable caching to reuse verified ciphertext after interruption.
   Reserve space for cache, publication and temporary outputs. Defaults limit each download
   to 512 MiB and the complete resource batch to 16 GiB.
5. Run `verify DIRECTORY` against the publication. Check the exact remote-file count and
   catalog identity. The 28 embedded locations in the validated JP catalog are not remote files.
6. For export, install FFmpeg, provide its configured executable path and the CRI key.
   Supply the SplitAcb XOR environment variable for scrambled SplitAcb resources.
   `retain_outputs: false` performs a full export/check with per-resource cleanup; true
   preserves outputs. Allow additional disk space for the latter.
7. Require exit code 0 and `summary.complete: true`. Inspect `input_files` against
   `catalog_files`: a successful selected subset is not complete catalog validation.

Downloaded assets and exported products are separate publications. The download receipt
hashes local bytes and is not a trusted server signature. Export journals bind outputs to
those inputs. Do not consume an incomplete export summary as a complete dataset.

SIGINT exits 130 and cleans temporary work. Completed ciphertext cache entries remain usable;
partial downloads restart rather than use HTTP Range. Final version rechecks prevent publishing
mixed resource versions. Three bounded retries handle transient observation/download failures;
authentication failures and validation errors require correcting configuration or upstream state.

The one-shot commands exit when their work is done. [`serve`](JOB_SERVICE.md) keeps running and
accepts jobs over HTTP. Neither starts work on a schedule: let the API proxy or an external
scheduler [trigger updates](UPDATE_TRIGGERS.md), and prevent overlapping commands against the same
output path. Keep API/internal/CDN tokens and actual game keys out of logs, source control, release
archives and Docker build contexts.

## Updating a deployment

1. Read the changelog sections of all versions since the installed one. Each says what to check before
   the update, which published keys and files change, and what the update costs once.
2. Stop the service and copy its `state_directory`. If the new version moves keys of the [stable
   layout](STABLE_LAYOUT.md), copy the `_sirius/files.jsonl` of every stable tree as well and decide about
   `prune` now: only the first publication after the update [can delete the old
   keys](STABLE_LAYOUT.md#objects-that-no-manifest-lists).
3. Keep the old program or image, and make room for a new download and a new export.
4. Check the configurations with the new program: `check` for each download document, and `plan-storage`
   for the documents of the `publish` command.
5. Start the service. It refuses to start with service, storage or listener settings that it does not accept.
   Then submit every profile once with [`dry_run`](JOB_SERVICE.md#dry-run-planning), which reads the
   documents as a job does and starts nothing.
6. Start one `update` for every profile that publishes, not only one per region: profiles of a region can have
   different languages, exports and stable trees. Only profiles that write the same files to the same tree need
   one job together. Each job should end as `completed` without `failed` in `outcome.export`, and the
   `_sirius/version.json` of every stable tree should name the new publication.
7. If `prune: true` was set only for the update, take it out after all these jobs have completed. A tree that
   was not published until then keeps its old keys. Then give the service back to its scheduler.

### Lengths of a Global catalog

Since the version after 1.2.9 every downloaded file must have the length that its catalog names; another one is
requested again, and in the end the run fails with `transport_failed`. A JP catalog names the lengths of the
files as the CDN sends them, which a complete download confirmed. For Global catalogs this is known only for the
files that come with the app. If the CDN sent other lengths, no Global download could finish, so check it
with one of these before the first update:

- **Without a download.** A download that 1.2.9 published has its catalog as `catalog_main.bin`. Give the test of
  the catalog this file, on a machine that can build the updater:

  ```sh
  SIRIUS_CATALOG_SAMPLE=/path/to/catalog_main.bin cargo test --locked -p sirius-asset-catalog \
    real_catalog_rows_describe_every_file -- --ignored --nocapture
  ```

  It prints the number of remote files and the sum of their lengths. For a download of the whole catalog they
  are equal to `asset_files_verified` and `asset_bytes_verified` in the output of
  `sirius-asset-updater verify DIRECTORY`.
- **With a small download.** Run the new program with a copy of the download document that has an output
  and a cache of its own and an `assets.selection` of a few files, among them CRI files. The run must succeed,
  and its log must not have the stage `asset_length`.

## Memory allocator of the image

The program in the image is linked statically with musl, whose allocator has one lock for all threads.
Export workers would wait for each other there, so a musl build allocates with mimalloc. The image was chosen in
December 2026 from three candidates, compared on a server with an AMD EPYC 7B13 and limited to 8 CPUs and
12 GiB:

- **A** is the image of version 1.2.9 and before: Alpine 3.24, the allocator of musl, FFmpeg 8.1.4.
- **B** is Debian trixie with glibc, `MALLOC_ARENA_MAX=32` and FFmpeg 7.1.6.
- **C** is the Alpine image with mimalloc 3 (crate `mimalloc` 0.1.52) as global allocator, once with its
  defaults and once with `MIMALLOC_ALLOW_THP=0` and `MIMALLOC_PURGE_DELAY=0`: no huge pages, and freed
  memory goes back to the system at once.

The sample is a finished download of 334 files that the builders of `sirius-asset-testkit` wrote: 136 ASTC,
ETC2 and RGBA textures of 128 to 4096 pixels, 120 bundles with 20,219 objects that become JSON, 60 sound
banks and 12 inline ones with 612 HCA waveforms, and 6 movies in 720p. The export had the default formats and
wrote to memory. The images took turns on an otherwise idle server; the table has the medians of five runs,
the text those of two to six. The peak is that of the Sirius process alone.

| Image | Time, 4 workers | CPU of Sirius | CPU of FFmpeg | Peak | Time, 8 workers | CPU of Sirius | Peak |
| --- | --- | --- | --- | --- | --- | --- | --- |
| A | 16.4 s | 51.1 s | 1.5 s | 379 MiB | 16.0 s | 101.6 s | 621 MiB |
| B | 5.5 s | 16.7 s | 2.1 s | 475 MiB | 3.2 s | 16.4 s | 838 MiB |
| C, defaults | 5.6 s | 18.1 s | 1.7 s | 712 MiB | 3.2 s | 17.8 s | 1248 MiB |
| C, both settings | 6.5 s | 22.1 s | 1.7 s | 407 MiB | 3.7 s | 22.0 s | 734 MiB |

- **Script objects** cause nearly all of the difference. With 4 workers their part takes A 11.6 s, B 1.2 s and
  C 1.5 s. More workers do not help A: with 3, 4 and 8 of them the sample takes 16.8, 16.4 and 16.0 s, while
  the CPU time grows from 41 to 102 s. With one worker, A needs 7.3 s for the objects and C 4.8 s.
- **Textures** alone take C with both settings about 10 % longer than A, 3.2 s instead of 2.9 s. Audio is as
  fast or a little faster.
- **FFmpeg** is a process of its own, so another allocator in Sirius changes neither its speed nor its files.
  FLAC and MP4 output is mostly its work: 612 FLAC files take 190 s of its CPU time and 8 s of Sirius. B needs
  270 s for them, because its FFmpeg takes twice the CPU time only to start.
- **Memory**: with one worker, C with both settings needs 5 % more than A (182 instead of 173 MiB), with 4
  workers 7 % more and with 8 workers 18 % more. With 3 workers it needs 312 MiB and 8.7 s, which is less than
  A needs with 4. An idle service keeps 12 MiB in A, 17 MiB in C and about 200 MiB more after each job in B.
  FFmpeg inherits `MIMALLOC_ALLOW_THP=0`; its MP4 encoder then needs 460 MiB instead of 557.
- **Files**: everything that Sirius writes itself and all Matroska files are identical in the three images.
  The FLAC and MP4 files of B differ, because FFmpeg 7.1.6 wrote them instead of 8.1.4.

jemalloc 5.4 was about as fast as mimalloc and needed more memory: at best 40 MiB more than A for the textures,
and 68 MiB instead of 28 for the objects. mimalloc for blocks below 128 KiB only, with the larger ones from
musl, needed about 10 MiB less than C with both settings, which is still more than A.

**Result**: the image is C with both settings, which the Dockerfile sets. The sample takes 60 % less time and
57 % less CPU time than in A. The peak is higher with the same number of workers; where memory is short, one
worker less gives a lower peak than A had and still about half its time. B would replace FFmpeg and holds on to
memory.

To repeat the measurement, give each image the same finished download in turn. `measure/export.yaml` is an
export configuration with `input: /sample`, `output: /bench/export`, `retain_outputs: true`,
`concurrency: 4`, `cri_key_env: SIRIUS_CRI_KEY` and `ffmpeg: /usr/bin/ffmpeg`; `measure/run.sh` tells the
program and its FFmpeg processes apart:

```sh
sirius-asset-updater export /measure/export.yaml > /bench/summary.json 2> /bench/log & pid=$!
while now=$(cat /proc/$pid/stat /proc/$pid/status 2> /dev/null); do
  case $now in *VmHWM*) last=$now ;; esac
  sleep 0.02
done
wait $pid || { cat /bench/log; exit 1; }
echo "$last" | awk '
  NR == 1  { own = ($14 + $15) / 100; ffmpeg = ($16 + $17) / 100 }
  /^VmHWM/ { peak = $2 / 1024 }
  END      { printf "Sirius %.1f CPU s, peak %.0f MiB; FFmpeg %.1f CPU s\n", own, peak, ffmpeg }'
```

```sh
time docker run --rm --network none --cpus 8 --memory 12g --tmpfs /bench -e SIRIUS_CRI_KEY \
  -v "$PWD/download:/sample:ro" -v "$PWD/measure:/measure:ro" --entrypoint sh IMAGE /measure/run.sh
```

Pass other settings of mimalloc with `-e`. To compare the files of two images, keep
`/bench/export/resources.jsonl` as well, which has the digests of all of them.
