# Update triggers

The asset updater deliberately has no background scheduling. No timer in it looks for new game
versions or starts a download or an export. Work begins in two ways only:

- a command, for example from cron or a systemd timer;
- an authenticated HTTP request to the [job service](JOB_SERVICE.md).

The service has background workers, but they only run jobs that were submitted before and deliver
[completion notifications](JOB_SERVICE.md#completion-notifications). An interrupted job is not
started again on its own; retrying it is an explicit request.

## Why one owner

The owner of the game version decides when an update is needed. It observes the version already, so
it knows the catalog identity, and it can record which target has processed which catalog. A second
timer inside the updater could only guess: it would export the same version again, or compete with
the owner for the same region.

Reading a snapshot must therefore never start a job. The updater refreshes the snapshot of the API
proxy during a download, and a proxy that answered such a refresh with a new job would create a
loop.

The original project splits the work in the same way. The paths below belong to the original
repositories, at Haruki-Sekai-API `07da6b80e6a59ece89251f4694afe94bea72e131` and
Haruki-Sekai-Asset-Updater `3d33ed037f0ef5009e361e0535b3b19f8c239947`:

- The asset service has HTTP routes to submit, list, show and cancel jobs
  (`Haruki-Sekai-Asset-Updater@3d33ed03:src/service/http.rs`). It has no recurring timer and no
  WebSocket notification route.
- The API owns the cron schedule (`Haruki-Sekai-API@07da6b80:src/updater/scheduler.rs`), detects
  changes and sends HTTP requests to the configured asset updaters (`call_all_asset_updaters` in
  `Haruki-Sekai-API@07da6b80:src/updater/master.rs`).

The export scheduler of the original limits resources. It does not check for versions.

## Who does what

| Task | Owner |
| --- | --- |
| Detect a new resource version | Sirius API Proxy, or an external scheduler |
| Record per region and target which catalog was submitted, acknowledged and completed | Sirius API Proxy |
| Choose the profile, the operation and the idempotency key | Sirius API Proxy, or an external scheduler |
| Queue, run and record a job; keep its outcome | Asset updater |
| Compare the outcome with the wanted catalog | Sirius API Proxy, or an external scheduler |
| Notify receivers of a completed job | Asset updater |

Sirius API Proxy implements its side as an optional background worker for each region, called asset
dispatch. Its documentation describes the configuration (`docs/ASSET_DISPATCH.md` in that
repository). With another scheduler, follow the same rules:

- Submit only a configured region, profile and operation. Send a deterministic `Idempotency-Key`
  without secrets, so that a repeated request finds the same job.
- An accepted request is not a finished update. Poll the job and compare its `outcome` with the
  environment, platform, resource version and platform hash you wanted. Check
  `verification.full_catalog`, `export.full_export` and `export.failed` when you need every file.
- Treat a job that failed, was cancelled or is no longer in the ledger as an explicit case. Do not
  submit without a limit.
- Use a dry run to check a profile without starting a job.

## What the updater guarantees to the owner

Concurrent retries, a full queue and a restart keep the same acknowledged job for one idempotency
key while its record is retained. A successful job stores its outcome (catalog, export and
publication identity, without credentials) in the same write as its completion. The owner can
therefore reconcile without access to the updater's files. [JOB_SERVICE.md](JOB_SERVICE.md) has the
exact limits, the behavior for finished jobs and the retention rules.

Which part of a catalog a job downloads is a matter of its profile; see [catalog
selection](SELECTION.md).
