# Stable readable layout

A storage provider publishes in one of two layouts. The default writes every publication to a new
`PREFIX/REGION/publications/UUID/` tree with numbered resource directories. `layout: {type: stable}`
publishes the same verified files under readable keys that are updated in place, like the original
updater's `export.by_category` output
(`Haruki-Sekai-Asset-Updater@3d33ed03:crates/sekai-asset-pipeline/src/export/paths.rs`). Its keys
have no `REGION/publications/UUID` segments and no numbered resource directories.

[STORAGE.md](STORAGE.md) describes everything both layouts share: backends, credentials, limits,
retries, read-back verification, content types and S3 policies.

## Configuration

```yaml
providers:
  - name: garage
    prefix: hk            # keys are hk/<path>; {region} templates still work
    layout:
      type: stable
      strip_prefixes: [Assets/AddressableResources]   # default
      lowercase: true                                  # default
      prune: false                                     # default
      max_failed_resources: 0                          # default; see Partial publication
    backend: {type: s3, ...}
```

- `strip_prefixes`: up to 16 container prefixes of at most 256 bytes. The comparison is
  case-sensitive and the first match is removed. A container that would become empty keeps its full
  path.
- `lowercase`: Unity containers mix case; lowercase keys cannot collide for case-insensitive
  consumers.
- `prune`: delete keys of the previous manifest that this export no longer produces.
- `max_failed_resources`: see [partial publication](#partial-publication).

The region is not added to the keys. Give every region its own prefix, for example with the template
`{region}`, because two exports under one prefix would replace each other's manifest. The provider's
`public_url` is its base URL followed by the prefix.

## Keys

The export itself keeps numbered local directories; game names only become keys.

| Output | Key |
| --- | --- |
| Unity object | container without the first matching `strip_prefixes` entry, output extension: `Assets/AddressableResources/Adv/Chat/back.png` → `adv/chat/back.png` |
| Other objects of that container | `<container stem>.assets/<type dir>/<object name>.<ext>` (`sprite`, `gameobject`, `transform`, `recttransform`, `monobehaviour`, `mesh_renderer`, …) |
| Flat exceptions | MonoBehaviour named like its container; the single MonoBehaviour of an `.asset`, whatever its name; the single Texture2D named like its container, ignoring case; fonts next to the container; AudioClip, VideoClip, MovieTexture, SpriteAtlas and classes without a known name |
| TextAsset | container file name; `x.bytes` → `x`, `x.acb.bytes` → `x.acb`. TextAssets that are not named like their container go to `<stem>.assets/text_asset/<name>.bytes` if there are several or if the container is an asset that refers to them (`.asset`, `.prefab`, `.playable`, `.controller`, `.signal`, `.unity`) |
| MonoBehaviours of a `.playable` container | merged into one file at the container path: `timeline/x.playable` → `timeline/x.json`, `{container, object_count, objects: [{name, asset_type, data}]}` sorted by name, then bundle order (the original's `payload/playable.rs`) |
| Texture2DArray | `<container stem>.assets/texture2d_array/<name>/layer_0000.png`, one image per layer |
| ACB embedded in a Unity object | `<object key without extension>/<cue>.wav` and `<cue>.cues.json` |
| Unnamed object | `<Type>_<n>`, numbered per container and type in the order of [contested keys](#contested-keys) (the original's `_#` would start a URL fragment) |
| Object without container | `_bundles/<bundle>/<type dir>/<name>.<ext>` |
| CRI ACB (`x_assets_x/dir/name_<hash>`) | `x/dir/name/<cue>.wav` and `<cue>.cues.json`, named by the first cue of each track; a track played by several cues is also published under each further cue name (same content, as the original wrote one file per cue); tracks without a cue keep their index (`00001.wav`). Non-HCA tracks (ADX and others) are published as stored (`.adx`/`.bin`) |
| CRI USM | `x/dir/name/name.mkv`, `name.ivf`/`name.m2v`, `name.wav`, `name.usm.json`, `name.container-mask.json`; the alpha stream of a masked movie is `name.alpha.<ext>` |
| Raw bundle | its path in the export, `<output_prefix>/<bundle path>`: `raw/dir/name_<hash>.bundle`. The hash belongs to the name, so a new version of a bundle has a new key |

"Single" counts objects, not files. MonoBehaviours and TextAssets are counted in one bundle, so a
partial export gives them the same keys; textures are counted in all exported bundles.

Object names are sanitized like the original (`<>:"/\|?*`, plus `#` and `%`, and control characters
become `_`; repeated `(Clone)` becomes `__cloneN`; stems over 220 characters are truncated).
Container components keep only normal path segments. A key has at most 1024 bytes and a segment at
most 255; an output that needs a longer one fails the publication before any upload.

Tracks are named from their `.cues.json` file. A cue file that is larger than 1 MiB or not usable
gives no names, so its tracks keep their index.

A cue that plays several tracks names the first one `<cue>` and every further one `<cue>-<AWB id>`. A cue
that plays a sequence of blocks (`ReferenceType` 8) names the tracks of its blocks, in the order of the
blocks. When the tables of the blocks do not lead to tracks of the same ACB, such a cue keeps the names
that cridecoder gives; these can belong to the tracks of another cue.

### Contested keys

Two outputs can ask for the same key, for example when two bundles contain objects of one container.
Byte-identical content is written once; different content gets `__dup2`, `__dup3`, … Keys are compared
case-insensitively, also with `lowercase: false`.

The bundles take their keys in the order of their paths without the content hash
(`dir/name_<32 hex>.bundle` → `dir/name`), then of their whole paths; the files of one bundle in the
order of the export. `_sirius/files.jsonl` has the same order. So two exports of one release give the
same keys and the same manifest, although `resources.jsonl` lists the bundles as the workers finished
them, and a new version of one bundle does not change which file has the name without a suffix.

## What a publication writes

Each publication reads the previous `_sirius/files.jsonl` and then works in this order:

1. Upload new and changed files. A file with the same key, size, SHA-256 and content type is
   skipped.
2. With `prune: true`, delete the keys that only the previous manifest lists. Other objects under
   the prefix are never deleted.
3. Write `_sirius/files.jsonl`, one line per key: `path`, `bytes`, `sha256`, `content_type`,
   `source`, `kind` and, for Unity objects, `class_id`, `container` and `name`.
4. Write `_sirius/summary.json`, the export summary.
5. Write `_sirius/version.json`: publication ID, region, the manifest it belongs to, counts,
   completion time and the verification report. A service job adds `release` with the resource
   version, platform hash and catalog SHA-256.

There is no `complete.json`; `version.json` takes its place. Without `prune`, files the export no
longer produces stay in storage, but the new manifest does not list them.

Unlike the versioned layout, a stable prefix changes in place. Readers can see a mix of old and new
files while a publication runs and after one that failed, as with the original. An interrupted
publication keeps the previous manifest, so the next one compares with that manifest and uploads
every difference again.

### Reading a consistent manifest

`version.json` names its manifest: `manifest: {key, bytes, sha256}`, where `key` is a path below the
prefix like the keys in the manifest. Version 1.2.9 and earlier did not write the field. Read
`version.json` first, then the manifest, and compare its size and SHA-256. If they differ, another
publication is running or was interrupted; read both again later. The manifest gives the size and
digest of every file, so a consumer can check each file in the same way.

### Counts

The counts in `version.json`, and in the provider entry of `publication.json`, are:

| Field | Meaning |
| --- | --- |
| `files` | Keys. In `version.json` this includes `carried_forward`, in `publication.json` it does not |
| `uploaded`, `unchanged` | Files sent and files skipped |
| `pruned` | Deleted keys |
| `deduplicated` | Outputs whose content already had the same key |
| `renamed` | Outputs that got a `__dupN` suffix |
| `failed_resources`, `carried_forward` | See below; `version.json` omits them when they are zero |

## Partial publication

By default one failed resource fails the job and nothing is published, so a single broken bundle
holds back a whole resource version. The original updater logged failed objects and published the
rest. `max_failed_resources: N` (stable layout only, default `0`) restores that for up to `N` failed
resources per export:

- The export must have finished: every resource either succeeded or failed, at least one succeeded,
  and at most `N` failed. Anything else (cancellation, a failed download or catalog check, more
  failures) still publishes nothing.
- A failed resource contributes no new files. Its keys from the previous manifest stay in storage
  and are carried into the new `_sirius/files.jsonl` (so `prune` keeps them), unless another
  resource's new output now claims the same key.
- `_sirius/version.json` records `failed_resources` (count) and `carried_forward`, and
  `verification.failed_resources` lists the failed sources. The job completes; its
  `outcome.export.failed` is the count (omitted when zero), and the application log has a warning.
  The export cache has no entry for a failed resource, so the next job retries only it.
- Every provider of the storage configuration must allow partial publication: with a versioned
  provider (or any `0`) the limit is `0`, because an immutable publication tree cannot be partial.
- Do not combine it with `remove_local_after_upload`. The check before the removal accepts no failed
  resource: the files are published, but the local export stays, the `publish` command ends with
  `verification_failed` and a service job fails with `pipeline_failed`.
