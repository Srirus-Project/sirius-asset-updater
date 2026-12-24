# Preparing and publishing a release

Release preparation does not change repository visibility, enable Actions, create a tag or
publish an image. Keep these operations explicit. The public history should contain
only reviewed source, synthetic fixtures and documentation. Never include real configuration,
credentials, game assets or private research.

Below, `X.Y.Z` is the version in `Cargo.toml` and `vX.Y.Z` its tag. A version with a hyphen, such as
`X.Y.Z-rc.1`, is a pre-release.

## Changelog

The section `## X.Y.Z` of `CHANGELOG.md` becomes the text of the GitHub release, followed by a link that
compares the tag with the version before it. Many people read only that page before an upgrade, so
rename the heading `## Unreleased` when the version is set, and make sure that the section:

- begins with what an operator has to check before the update;
- names every changed default, new configuration key and changed output, and what an upgrade costs once,
  such as a new download or export;
- names the advisory of a security update (for example RUSTSEC-2026-0382) and says whether the updater
  was affected;
- contains no host names, private addresses, server paths, accounts or bucket names.

`python3 scripts/release-notes.py` prints the text for the version in `Cargo.toml`. It joins the wrapped lines
of a paragraph or list item, because GitHub shows every line break of a release text. A release stops when
the section is missing, empty or there twice.

## Local gates

1. Run the checks of `.github/workflows/ci.yml`: format, build, every crate alone, Clippy and the complete
   test suite with the default features and with `media-ffi`, the architecture check, and the tests of the
   scripts (`python3 -m unittest discover --start-directory scripts --pattern 'test_*.py'`).
2. Build with `cargo build --release --locked -p sirius-asset-updater` using the Rust version in `Cargo.toml`
   or later. `Cargo.toml` and the root package in `Cargo.lock` must both identify `X.Y.Z`. Do not package an
   executable from a target directory in which `cargo test --release` ran later: the tests link it again with
   the features of the development dependencies.
3. Run `python3 scripts/package-release.py --target macos-arm64` on the matching host;
   use linux-x64, linux-arm64 or windows-x64 on those matching build hosts. The script
   packages an explicit allowlist, not the checkout. Python 3.12+ is release tooling only.
4. Run `python3 scripts/smoke-release.py dist/ARCHIVE`. It extracts into a fresh directory,
   verifies the exact manifest/file hashes and starts the packaged application offline: it validates the
   example configuration with synthetic environment secrets and publishes a synthetic export to a local
   directory.
5. Build the image with `docker build --pull --no-cache-filter runtime --build-arg VERSION=vX.Y.Z -t IMAGE .`.
   The two cache options bring current root certificates and FFmpeg packages; the compiled dependencies
   stay cached. Validate non-root startup, mounted configuration and runtime dependencies with
   `python3 scripts/smoke-container.py IMAGE`.
6. Audit the tracked tree and every public branch/tag for credentials, private paths and
   unnecessary history. Keep any development-history backup outside the repository.

## CI

Every push to main and every pull request runs `ci.yml`. Its last job, `CI OK`, passes only when every other
job has passed; a failed, cancelled or skipped job fails it. A new push to a pull request cancels the older
run. Runs on main are never cancelled, so every push gets a result.

`docker.yml` builds the image and tests it offline for every push to main and for pull requests that touch the code,
the Dockerfile or the scripts. It is not part of `CI OK`, and these runs publish nothing.

## Publication gate

After review, explicitly configure Actions and registry permissions and create `vX.Y.Z` at the reviewed commit.
The tag starts the release and the Docker workflow. Both begin with the same gate, `release-gate.yml`:

- the tag has to match the version in `Cargo.toml`;
- `CHANGELOG.md` has to contain the section of that version;
- `CI OK` has to pass on the tagged commit. The gate waits up to 30 minutes. One success is enough, from the push
  to main or from a manual run on a branch, even when another run of the same commit has failed, was cancelled or
  still goes on. Pull request runs do not count, because they test the merge with main and not the commit itself.

When the gate fails, its message names the reason. If CI never started on the commit, start the CI workflow by hand
on the tag; if CI failed, rerun its failed jobs. After it has passed, rerun the failed jobs of the release and
the Docker workflow.

Behind the gate, the release workflow tests, builds, packages and smoke-tests the archive of every advertised host,
and creates the GitHub release only when all of them have succeeded. An archive includes the example
configuration, documentation, licenses and a per-file manifest; FFmpeg is an external dependency. A tag with a
hyphen becomes a pre-release and never the latest one.

The Docker workflow builds and smoke-tests the image in a job that cannot write to the registry. It hands the tested
image to a second job, which pushes exactly this file and builds nothing. The registry tags `latest` and `X.Y` do
not move for a pre-release.

A manual run of the release workflow is a rehearsal: it checks the changelog section of the current version, builds
and packages, and publishes nothing. A manual run of the Docker workflow publishes only with the input `publish` or
on a version tag, and then waits for `CI OK` as well.

All external actions are pinned to a full commit ID with the version in a comment. `scripts/test_workflows.py` checks
this and the other rules of the workflow files.

## Repository settings

These settings are not part of the repository, and only its owner can change them:

- Require the status check `CI OK` for main. Until then the result is a convention: the gate stops a release of an
  unchecked commit, but nothing stops a push or a merge.
- Turn on Dependabot alerts and Dependabot security updates. `.github/dependabot.yml` only covers the weekly version
  updates, which start as soon as the file is on the default branch. They arrive as pull requests that run CI and
  publish nothing. Crates pinned with `=` have a pull request of their own, because a new version can change exported
  files: compare the output before merging it.

Repository visibility remains a separate owner decision. No internal development history is required in the public
release branch. The pre-release codename has changed: migrate old configuration names and environment references to
the Sirius examples. No aliases for the previous names are provided. Application, game client, protocol and resource
versions are independent.
