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
- `prune`: delete keys of the previous manifest that this export no longer produces. The credentials
  then need the permission to delete objects.
- `max_failed_resources`: see [partial publication](#partial-publication).

The region is not added to the keys. Give every region its own prefix, for example with the template
`{region}`, because two exports under one prefix would replace each other's manifest. The service
refuses [overlapping prefixes](STORAGE.md#one-tree-for-one-region) of different regions, and a
publication refuses a prefix that was published for another region. The provider's `public_url` is
its base URL followed by the prefix.

## Keys

The export itself keeps numbered local directories; game names only become keys.

| Output | Key |
| --- | --- |
| Unity object | container without the first matching `strip_prefixes` entry, output extension: `Assets/AddressableResources/Adv/Chat/back.png` → `adv/chat/back.png` |
| Other objects of that container | `<container stem>.assets/<type dir>/<object name>.<ext>` (`sprite`, `gameobject`, `transform`, `recttransform`, `monobehaviour`, `mesh_renderer`, …) |
| Flat exceptions | MonoBehaviour named like its container; the single MonoBehaviour of an `.asset`, whatever its name; the single Texture2D named like its container, ignoring case; fonts next to the container; AudioClip, VideoClip, MovieTexture, SpriteAtlas and classes without a known name |
| TextAsset | container file name; `x.bytes` → `x`, `x.acb.bytes` → `x.acb`. TextAssets that are not named like their container go to `<stem>.assets/text_asset/<name>.bytes` if there are several or if the container is an asset that refers to them (`.asset`, `.prefab`, `.playable`, `.controller`, `.signal`, `.unity`) |
| MonoBehaviours of a `.playable` container | merged into one file at the container path: `timeline/x.playable` → `timeline/x.json`, `{container, object_count, objects: [{name, asset_type, data}]}` sorted by name, then bundle order (the original's `payload/playable.rs`) |
| [Motion file](EXPORT.md#live2d-motions) of a MonoBehaviour | beside the JSON of the object, without the `.fade` of its name: `tomori.assets/monobehaviour/wave.fade.json` → `tomori.assets/monobehaviour/wave.motion3.json`. A [contested key](#contested-keys) keeps this ending: `wave__dup2.motion3.json` |
| Texture2DArray | `<container stem>.assets/texture2d_array/<name>/layer_0000.png`, one image per layer |
| ACB embedded in a Unity object | `<object key without extension>/<cue>.wav`, `<cue>.cues.json` and, for a cue with blocks, `<cue>.sequence.json` |
| Unnamed object | `<Type>_<n>`, numbered per container and type in the order of [contested keys](#contested-keys) (the original's `_#` would start a URL fragment) |
| Object without container | `_bundles/<bundle>/<type dir>/<name>.<ext>` |
| CRI ACB (`x_assets_x/dir/name_<hash>`) | `x/dir/name/<cue>.wav` and `<cue>.cues.json`, named by the first cue of each track; a track played by several cues is also published under each further cue name (same content, as the original wrote one file per cue); tracks without a cue keep their index (`00001.wav`). Non-HCA tracks (ADX and others) are published as stored (`.adx`/`.bin`). A [cue with blocks](EXPORT.md#cues-with-blocks) has `<cue>.sequence.json` |
| CRI USM | `x/dir/name/name.mkv`, `name.ivf`/`name.m2v`, `name.wav`, `name.usm.json`, `name.container-mask.json`; the alpha stream of a masked movie is `name.alpha.<ext>` |
| Raw bundle | its path in the export, `<output_prefix>/<bundle path>`: `raw/dir/name_<hash>.bundle`. The hash belongs to the name, so a new version of a bundle has a new key |

"Single" counts objects, not files. MonoBehaviours and TextAssets are counted in one bundle, so a
partial export gives them the same keys; textures are counted in all exported bundles.

Object names are sanitized like the original (`<>:"/\|?*`, plus `#` and `%`, and control characters
become `_`; repeated `(Clone)` becomes `__cloneN`; stems over 220 characters are truncated).
Container components keep only normal path segments. A key has at most 1024 bytes and a segment at
most 255; an output that needs a longer one fails the publication before any upload.

Tracks are named from their `.cues.json` file. A cue file that is larger than 1 MiB or not usable
gives no names, so its tracks keep their index. A `<cue>.sequence.json` is named by the `cue_name` in
the file itself. Under the same conditions it has the row of its cue, `cue-00007.sequence.json`.

A cue that plays several tracks names the first one `<cue>` and every further one `<cue>-<AWB id>`. A cue
that plays a sequence of blocks (`ReferenceType` 8) names the tracks of its blocks, in the order of the
blocks. When the tables of the blocks do not lead to tracks of the same ACB, such a cue keeps the names
that cridecoder gives; these can belong to the tracks of another cue. The files that a
`<cue>.sequence.json` lists have their local names, so find their keys with the SHA-256 in
`_sirius/files.jsonl`.

A cue that refers to a waveform without a sequence (`ReferenceType` 1) names this waveform like any other.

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

Each publication makes sure that `_sirius/version.json`, if there is one, names its region. It reads
the previous `_sirius/files.jsonl` and what an interrupted one left in `_sirius/pending.jsonl`. Then
it works in this order:

1. Write `_sirius/pending.jsonl`, the keys that this publication uploads or deletes, one
   `{"path": KEY}` per line. A publication that changes no file needs no list.
2. Upload new and changed files. A file with the same key, size, SHA-256 and content type is
   skipped.
3. Write `_sirius/files.jsonl`, the manifest, with one line per key: `path`, `bytes`, `sha256`,
   `content_type`, `source`, `kind` and, for Unity objects, `class_id`, `container` and `name`.
4. Write `_sirius/summary.json`, the export summary.
5. Write `_sirius/version.json`: publication ID, region, the manifest it belongs to, counts,
   completion time and the verification report. A service job adds `release` with the resource
   version, platform hash and catalog SHA-256.
6. With `prune: true`, delete the keys that only the previous manifest lists. Other objects under
   the prefix are never deleted, except what an [interrupted
   publication](#interrupted-publications) left.
7. Remove `_sirius/pending.jsonl`.

There is no `complete.json`; `version.json` takes its place. Without `prune`, files the export no
longer produces stay in storage, but the new manifest [does not list them](#objects-that-no-manifest-lists).

Unlike the versioned layout, a stable prefix changes in place. Readers can see a mix of old and new
files while a publication runs and after one that failed, as with the original.

The first publication finds neither a manifest nor a list. S3 reports a missing object as forbidden
unless the credentials have `s3:ListBucket`, and then every publication fails before it writes.

### Reading a consistent manifest

`version.json` names its manifest: `manifest: {key, bytes, sha256}`, where `key` is a path below the
prefix like the keys in the manifest. Version 1.2.9 and earlier did not write the field. Read
`version.json` first, then the manifest, and compare its size and SHA-256. If they differ, another
publication is running or was interrupted; read both again later. The manifest gives the size and
digest of every file, so a consumer can check each file in the same way.

### Interrupted publications

A publication that fails or is cancelled leaves `_sirius/pending.jsonl`. The objects at its keys may
be old, new or missing, whatever the manifest says, so the next publication trusts no entry for them:

- It uploads every key of the list that it produces, also when the manifest already has the same
  content.
- With `prune: true` it deletes the keys of the list that it does not produce. Without `prune` they
  stay in storage, like other files the export no longer produces.
- A key that it only [carries forward](#partial-publication) is read from storage. The new manifest
  gets the size and digest of the object as it is; if there is no object, the entry goes.
- Its own keys join the list, so several interruptions in a row lose nothing. The list goes when a
  publication completes.

Running the same or any other publication again is therefore the whole repair. An interruption after
`version.json` leaves too many files at worst, never too few.

The [public-read rules](STORAGE.md#s3-public-read-policy) never apply to the list; a public bucket
policy does. A provider without `prune` needs no permission to delete. When the store refuses to
remove the list, it is replaced by an empty one, which means the same. If that fails too, the
publication still succeeds and the log has a warning; the next publication then uploads those files
once more.

If the list is damaged, the publication stops with `invalid_pending_list` before it changes anything,
because nobody knows which files are wrong. Delete both `_sirius/pending.jsonl` and
`_sirius/files.jsonl` and publish again: without a manifest every file is uploaded. That run does not
know the earlier keys, so it neither prunes them nor carries them forward. Deleting only the list
would hide the damage.

Version 1.2.9 and earlier ignore the list and trust the manifest. After an interruption, complete a
publication before you go back to one of them.

### Objects that no manifest lists

`prune` compares the export with the previous manifest only. Objects that an earlier publication without
`prune` left behind are in no manifest any more, so switching the option on later does not delete them.
This matters above all when an update of the program moves keys, as its changelog says: with `prune: true`
the first publication after the update deletes the old keys, and no later one does.

To clean up such a tree, delete every object below the prefix that is neither in `_sirius/files.jsonl`
nor below `_sirius/`. Do it while no publication runs, only when the last one has completed, and only if
nothing else is stored below the prefix. For a local tree, these commands print the keys in question:

```sh
(
  set -e
  export LC_ALL=C
  cd /path/to/prefix
  jq -er .path _sirius/files.jsonl > /tmp/listed
  sort -o /tmp/listed /tmp/listed
  find . -type f ! -path './_sirius/*' | cut -c 3- | sort | comm -13 /tmp/listed -
)
```

They stop at the first step that fails, because a list made from half a manifest would name published files.
Do not use the list if there was any error message. A published file that is deleted by mistake does not come
back with the next publication, which skips it as unchanged. In that case delete `_sirius/files.jsonl` as well
and publish again: without a manifest every file is uploaded.

### Counts

The counts in `version.json`, and in the provider entry of `publication.json`, are:

| Field | Meaning |
| --- | --- |
| `files` | Keys. In `version.json` this includes `carried_forward`, in `publication.json` it does not |
| `uploaded`, `unchanged` | Files sent and files skipped |
| `pruned` | Keys to delete with `prune`. The deletion follows `version.json`, so there it is the planned number; a publication that cannot delete them all fails |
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
  resource's new output now claims the same key. After an [interrupted
  publication](#interrupted-publications) their entries are checked against the stored files.
- What failed is usually a new version of a published bundle, so its path has another content hash than the
  published one. The two are therefore compared without the hash, as for [contested keys](#contested-keys).
  A carried entry keeps the `source` of the old version. If the export has another version of the same bundle
  that did not fail, only entries with exactly the failed path are carried.
- A file that [the CDN did not have](NETWORK.md#missing-files) is a failed resource like any other, and so is
  each bundle that cannot be decoded without it. A job that may leave out more files than `N` does
  not start. `verification.missing_resources` lists the missing files once more; the field is omitted
  when there are none.
- `_sirius/version.json` records `failed_resources` (count) and `carried_forward`, and
  `verification.failed_resources` lists the failed sources. The job completes; its
  `outcome.export.failed` is the count (omitted when zero), and the application log has a warning.
  The export cache has no entry for a failed resource, so the next job retries only it.
- Every provider of the storage configuration must allow partial publication: with a versioned
  provider (or any `0`) the limit is `0`, because an immutable publication tree cannot be partial.
- Do not combine it with `remove_local_after_upload`. The check before the removal accepts no failed
  resource: the files are published, but the local export stays, the `publish` command ends with
  `verification_failed` and so does a service job.
