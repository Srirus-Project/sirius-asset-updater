//! Reads what the layout planner needs from an export directory: the journal and the cue files.
use sirius_asset_core::Error;
use sirius_asset_journal::{directory, report::ResourceReport};
use sirius_asset_layout::{plan_resources, Options, Plan};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::{io::BufRead, path::Path};

const MAX_CUE_FILE: usize = 1024 * 1024;

/// Plan stable keys for a verified export directory from its `resources.jsonl`.
pub(super) fn plan(export: &Path, options: &Options) -> Result<Plan, Error> {
    plan_resources(&records(export)?, options, &|path| {
        cue_names(&export.join(path))
    })
}

fn records(export: &Path) -> Result<Vec<ResourceReport>, Error> {
    let journal = std::fs::File::open(export.join(directory::RESOURCES)).map_err(|_| Error::Io)?;
    let mut resources = Vec::new();
    for line in std::io::BufReader::new(journal).lines() {
        let line = line.map_err(|_| Error::Io)?;
        if line.trim().is_empty() {
            continue;
        }
        resources.push(sonic_rs::from_str(&line).map_err(|_| Error::Verification)?);
    }
    Ok(resources)
}

/// The cue names of a `NNNNN.cues.json` (`[[name, cue_id, ...], ...]`) in file order, or the one of a
/// `cue-NNNNN.sequence.json` (`{"cue_name": name, ...}`). A file that is missing, too large or not of
/// these forms has none: its track then keeps the index as its name, and the sequence file its own.
fn cue_names(path: &Path) -> Vec<String> {
    let Some(cues) = std::fs::read(path)
        .ok()
        .filter(|bytes| bytes.len() <= MAX_CUE_FILE)
        .and_then(|bytes| sonic_rs::from_slice::<sonic_rs::Value>(&bytes).ok())
    else {
        return Vec::new();
    };
    if let Some(name) = cues.as_object().and_then(|cue| cue.get(&"cue_name")) {
        return name.as_str().map(str::to_owned).into_iter().collect();
    }
    cues.as_array()
        .into_iter()
        .flat_map(|cues| cues.iter())
        .filter_map(|cue| Some(cue.as_array()?.first()?.as_str()?.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An export of one ACB with one track, whose cue file holds `cues`.
    fn export(cues: Option<&[u8]>) -> tempfile::TempDir {
        export_with_sequence(cues, None)
    }
    /// The ACB can also have a cue with blocks, whose sequence file holds `sequence`.
    fn export_with_sequence(cues: Option<&[u8]>, sequence: Option<&[u8]>) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("00000")).unwrap();
        for (name, content) in [("00000.cues.json", cues), (SEQUENCE, sequence)] {
            if let Some(content) = content {
                std::fs::write(root.path().join("00000").join(name), content).unwrap();
            }
        }
        let output = |path: &str, kind: &str, digest: &str| sonic_rs::json!({"path": path, "kind": kind, "bytes": 1, "sha256": digest.repeat(64)});
        let mut outputs = vec![
            output("00000.wav", "hca_wav", "b"),
            output("00000.cues.json", "cue_metadata", "c"),
        ];
        outputs.extend(sequence.map(|_| output(SEQUENCE, "cue_sequence_json", "d")));
        let report = sonic_rs::json!({
            "source": "cri_assets_cri/sound/voice_0123456789abcdef0123456789abcdef",
            "source_sha256": "a".repeat(64), "output_directory": "00000", "objects": 0,
            "selected_objects": 0, "skipped_objects": 0, "errors": [],
            "outputs": outputs
        });
        // Blank lines are ignored.
        let journal = format!("\n{}\n\n", sonic_rs::to_string(&report).unwrap());
        std::fs::write(root.path().join("resources.jsonl"), journal).unwrap();
        root
    }
    fn keys(export: &Path) -> Vec<String> {
        let plan = plan(export, &Options::default()).unwrap();
        plan.entries.into_iter().map(|e| e.path).collect()
    }
    const SEQUENCE: &str = "cue-00007.sequence.json";
    const BY_INDEX: [&str; 2] = [
        "cri/sound/voice/00000.wav",
        "cri/sound/voice/00000.cues.json",
    ];

    #[test]
    fn cue_files_name_every_alias_of_a_track() {
        let root = export(Some(
            br#"[["voice_001",0,0],["Intro",1,0],["INTRO",2,0],"other",[],[7],["",3,0]]"#,
        ));
        assert_eq!(
            keys(root.path()),
            [
                "cri/sound/voice/voice_001.wav",
                "cri/sound/voice/intro.wav",
                "cri/sound/voice/voice_001.cues.json",
            ]
        );
    }

    #[test]
    fn unusable_cue_files_silently_fall_back_to_the_track_index() {
        for cues in [
            None,
            Some(b"".as_slice()),
            Some(b"not json"),
            Some(b"{}"),
            Some(b"[]"),
            Some(br#"[["voice_001",0,0]"#),
        ] {
            assert_eq!(keys(export(cues).path()), BY_INDEX, "{cues:?}");
        }
        // Unreadable: a directory has the name of the cue file.
        let root = export(None);
        std::fs::create_dir(root.path().join("00000/00000.cues.json")).unwrap();
        assert_eq!(keys(root.path()), BY_INDEX);
    }

    #[test]
    fn oversized_cue_files_silently_fall_back_to_the_track_index() {
        let mut cues = br#"[["voice_001",0,0]]"#.to_vec();
        cues.resize(MAX_CUE_FILE, b' ');
        assert_eq!(
            keys(export(Some(&cues)).path())[0],
            "cri/sound/voice/voice_001.wav"
        );
        cues.push(b' ');
        assert_eq!(keys(export(Some(&cues)).path()), BY_INDEX);
    }

    #[test]
    fn sequence_files_name_their_cue() {
        let key = |sequence: &[u8]| {
            let cues = br#"[["first",3,0],["bgm-2",7,0]]"#;
            let root = export_with_sequence(Some(cues), Some(sequence));
            let mut keys = keys(root.path());
            assert_eq!(keys[0], "cri/sound/voice/first.wav");
            keys.pop().unwrap()
        };
        let unnamed = "cri/sound/voice/cue-00007.sequence.json";
        for (sequence, expected) in [
            (
                &br#"{"version":1,"cue_row":7,"cue_name":"bgm","names":["other"]}"#[..],
                "cri/sound/voice/bgm.sequence.json",
            ),
            (br#"{"cue_row":7}"#, unnamed),
            (br#"{"cue_name":7}"#, unnamed),
            (br#"{"cue_name":""}"#, unnamed),
            (b"broken", unnamed),
        ] {
            assert_eq!(key(sequence), expected);
        }
    }

    #[test]
    fn missing_and_malformed_journals_are_errors() {
        let root = tempfile::tempdir().unwrap();
        let plan = |root: &Path| plan(root, &Options::default());
        assert!(matches!(plan(root.path()), Err(Error::Io)));
        std::fs::write(root.path().join("resources.jsonl"), "{\n").unwrap();
        assert!(matches!(plan(root.path()), Err(Error::Verification)));
    }

    /// Plan a real export directory without publishing. `SIRIUS_STABLE_JOURNAL_DIR` names it:
    /// `cargo test --locked -p sirius-asset-storage real_journal -- --ignored --nocapture`
    /// `SIRIUS_STABLE_PLAN_FILE=<file>` also writes every planned pair as `<local path>\t<key>`,
    /// so that the complete key lists of two versions can be compared.
    #[test]
    #[ignore]
    fn plan_real_journal() {
        let dir = std::env::var("SIRIUS_STABLE_JOURNAL_DIR").unwrap();
        let plan = plan(Path::new(&dir), &Options::default()).unwrap();
        println!(
            "entries {} deduplicated {} renamed {}",
            plan.entries.len(),
            plan.deduplicated,
            plan.renamed
        );
        let mut tops = std::collections::BTreeMap::new();
        for e in &plan.entries {
            *tops
                .entry(e.path.split('/').next().unwrap_or_default().to_string())
                .or_insert(0usize) += 1;
        }
        println!("top-level directories {tops:?}");
        if let Ok(file) = std::env::var("SIRIUS_STABLE_PLAN_FILE") {
            let pairs = plan.entries.iter();
            let pairs: String = pairs
                .map(|e| format!("{}\t{}\n", e.local, e.path))
                .collect();
            std::fs::write(file, pairs).unwrap();
        }
    }
}
