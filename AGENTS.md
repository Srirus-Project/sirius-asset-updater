# Development rules

This is a standalone Sirius project for BanG Dream! Our Notes. Do not reintroduce Sekai game protocols,
CP/Nuverse providers, Sekai account databases or Ent schemas. Generic service persistence and Master publication/ingestion
may be restored for Sirius; do not restore game-specific table models.
Reuse Haruki concepts only where they fit the actual Sirius protocol.
Keep Haruki MIT attribution and Sirius attribution in LICENSE; sources are in docs/SOURCES.md.

- The repository is a Cargo workspace. The libraries in `crates/` hold the implementation; the root package in `src/` is the
  command line and the composition. Restore reusable service capabilities without importing Sekai adapters.
- Read docs/ARCHITECTURE.md before moving code. `scripts/architecture.toml` lists the allowed edges between crates, the owner of
  every engine, the log targets and the file size limit. Change the code, not the rules, to pass the check.
- Never commit tokens, credentials, local config, game binaries or downloaded resources.
- Tests need no live game service and no CDN. Build and test on the build server or in CI, never on the owner's workstation;
  do not run cargo, rustc or docker there.
- The checks are `cargo fmt --all -- --check`, `cargo check --workspace --locked --all-targets`,
  `cargo clippy --workspace --locked --all-targets --all-features -- -D warnings`, `cargo test --workspace --locked` and
  `python3 scripts/check-architecture.py`. `--all-features` needs the FFmpeg 7 development libraries; run Clippy and the
  tests without it as well. Tests marked `#[ignore]` need a tool or sample that is named beside them.
- The user authorized restoration, yhm01 full acceptance and releases 1.2.0 through 1.2.5. Publish only after the restoration ledger and full acceptance gates pass. Preserve existing Actions settings; CI/Release/Docker target this project's binaries.
- Commit subjects use `[Feat]`, `[Fix]`, `[Chore]`, `[Docs]` or `[Test]` and an imperative description.
- Include `Co-authored-by: Codex <noreply@openai.com>` in Codex commit bodies.

JSON uses sonic-rs; YAML uses yaml_serde. No serde_json/serde_yaml dependency.
Validate snapshot identity, freshness and credential scope before contacting a CDN.
Do not follow redirects with credentials; publish catalog plus receipt atomically.
The catalog sample tests require SIRIUS_CATALOG_SAMPLE and are ignored by default.
Unity/CRI export uses native Rust libraries (unity-rs-core/cridecoder) and FFmpeg.
Do not add a Python or .NET runtime dependency to the application. Python release
packaging and smoke-test scripts are development tooling only.

Keep private research links, full binary extracts and actual decryption keys outside this repository.
Synthetic vectors must document their origin and must not contain game asset data.

Write README.md, AGENTS.md, release notes and user-facing documentation in English.
Documentation names dependencies without versions; Cargo.lock is authoritative. Describe what the API proxy must be
able to do, not which version it must have. Refer to code by file and item; line numbers only fit citations of a fixed commit.
Use Sirius names and SIRIUS_* environment variables. The game is BanG Dream! Our Notes.
Keep explicit derived-from links to the appropriate Haruki repository in README.md.
Release archives must include runtime files, example configuration, documentation and licenses.
Keep repository visibility, release publication and workflow activation explicit operations.

Region is independent of environment. Preserve legacy JP defaults, explicit region identity in new snapshots,
region-scoped caches and the reserved (non-operational) CN boundary. Never silently use JP schemas or
credentials for Global. Keep the capability matrix in docs/REGIONS.md accurate.
