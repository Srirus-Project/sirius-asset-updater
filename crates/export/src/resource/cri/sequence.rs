//! The sequence files of an ACB: one JSON file for each cue that plays blocks, with its structure and the
//! exported files that it needs. `docs/EXPORT.md` describes the fields.
use crate::{recorder::write_json, Exporter};
use serde::Serialize;
use sirius_asset_core::{log, Error};
use sirius_asset_cri::{
    acb::Acb,
    hca::{LoopRegion, Shape},
    sequence::{Block, BlockCue, Sequence, Wave},
};
use sirius_asset_files::digest::sha256;
use sirius_asset_journal::report::{OutputRecord, ResourceReport};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

#[derive(Serialize)]
struct SequenceFile<'a> {
    version: u8,
    acb_sha256: &'a str,
    cue_row: usize,
    cue_id: u32,
    /// The stable key is made from it.
    cue_name: &'a str,
    names: &'a [String],
    #[serde(flatten)]
    content: Content<'a>,
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Content<'a> {
    Supported {
        blocks: &'a [Block],
        waves: Vec<ExportedWave<'a>>,
    },
    Unsupported {
        reason: String,
    },
}
#[derive(Serialize)]
struct ExportedWave<'a> {
    awb_id: i32,
    /// As in the cue file of the waveform.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    sample_rate: u32,
    samples: u64,
    /// What the cue sheet says, and what the header of the waveform and the `smpl` chunk say.
    #[serde(rename = "loop", skip_serializing_if = "Option::is_none")]
    loop_region: Option<LoopRegion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_loop: Option<LoopRegion>,
    files: &'a [File],
}
#[derive(Serialize)]
struct File {
    /// Name in the directory of the sequence file.
    path: String,
    sha256: String,
}

/// The names that a waveform has by its id in the AWB and by the row of the cue that plays it.
type Names<'a> = HashMap<(i32, usize), &'a str>;

fn names(acb: &Acb) -> Names<'_> {
    let mut names = HashMap::new();
    for cue in acb.all_cues() {
        if let Ok(row) = usize::try_from(cue.id) {
            names.entry((cue.waveform, row)).or_insert(cue.name);
        }
    }
    names
}

/// The exported waveforms of an ACB by their id in the AWB.
#[derive(Default)]
pub(super) struct Waves(BTreeMap<i32, (Option<Shape>, Vec<File>)>);
impl Waves {
    /// A waveform that is not HCA has no shape.
    pub(super) fn insert(&mut self, awb_id: i32, shape: Option<Shape>, records: &[OutputRecord]) {
        let file = |record: &OutputRecord| File {
            path: match record.path.rsplit_once('/') {
                Some((_, name)) => name.to_owned(),
                None => record.path.clone(),
            },
            sha256: record.sha256.clone(),
        };
        let files = records.iter().map(file).collect();
        self.0.entry(awb_id).or_insert((shape, files));
    }
    fn content<'a>(&'a self, names: &Names<'a>, cue: &'a BlockCue) -> Content<'a> {
        let supported = |sequence: &'a Sequence| {
            let waves = sequence.waves.iter();
            let waves = waves.map(|wave| self.exported(names, cue.row, wave));
            Ok(Content::Supported {
                blocks: &sequence.blocks,
                waves: waves.collect::<Result<_, String>>()?,
            })
        };
        let sequence = cue.sequence.as_ref().map_err(|reason| reason.to_string());
        sequence
            .and_then(supported)
            .unwrap_or_else(|reason| Content::Unsupported { reason })
    }
    fn exported<'a>(
        &'a self,
        names: &Names<'a>,
        row: usize,
        wave: &Wave,
    ) -> Result<ExportedWave<'a>, String> {
        let Wave {
            awb_id,
            loop_region,
        } = *wave;
        let Some((Some(shape), files)) = self.0.get(&awb_id) else {
            return Err(format!("AWB waveform {awb_id} is not HCA"));
        };
        if loop_region.is_some_and(|region| region.end_sample > shape.samples) {
            return Err(format!("AWB waveform {awb_id} is shorter than its loop"));
        }
        Ok(ExportedWave {
            awb_id,
            name: names.get(&(awb_id, row)).copied(),
            sample_rate: shape.sample_rate,
            samples: shape.samples,
            loop_region,
            file_loop: shape.loop_region,
            files,
        })
    }
}

impl Exporter {
    /// Writes them after the waveforms of the ACB `bytes`. A structure that is not understood gives a file
    /// that says so and a warning; the waveforms are of use without it.
    pub(super) fn sequence_files(
        &self,
        bytes: &[u8],
        acb: &Acb,
        waves: &Waves,
        output: &Path,
        root: &Path,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        if acb.block_cues().is_empty() {
            return Ok(());
        }
        let acb_sha256 = sha256(bytes);
        let names = names(acb);
        for cue in acb.block_cues() {
            self.admission().check_cancelled()?;
            let file = SequenceFile {
                version: 1,
                acb_sha256: &acb_sha256,
                cue_row: cue.row,
                cue_id: cue.id,
                cue_name: &cue.name,
                names: &cue.names,
                content: waves.content(&names, cue),
            };
            if let Content::Unsupported { .. } = file.content {
                tracing::warn!(
                    target: log::EXPORT,
                    stage = "cue_sequence_unsupported",
                    "Structure of a cue is not supported; its sequence file has the reason"
                );
            }
            // The key planner takes files of the form 00000.* for waveforms.
            let target = output.join(format!("cue-{:05}.sequence.json", cue.row));
            write_json(&target, &file)?;
            self.record(root, &target, "cue_sequence_json", report)?;
        }
        Ok(())
    }
}
