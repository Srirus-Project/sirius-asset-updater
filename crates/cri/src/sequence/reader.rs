//! Follows a block sequence through the tables down to the waveforms.
use super::{
    columns,
    commands::CommandList,
    row::{Row, Table},
    Block, Note, Playback, Sequence, Timing, Transition, Unsupported, Wave,
};
use crate::{
    hca::LoopRegion,
    tables::{reference, NO_ROW, WAVEFORM},
};
use cridecoder::acb::{UtfTable, Value};
use std::collections::HashSet;

/// Delays of a track are rounded one by one, the length of its block is not.
const ROUNDING_US: u64 = 10;

/// Everything that a cue with blocks can refer to.
pub(super) struct Reader<'a> {
    /// The AWB ids of the bank.
    stored: &'a HashSet<i32>,
    cues: Table,
    sequences: Table,
    blocks: Table,
    tracks: Table,
    events: Table,
    synths: Table,
    waveforms: Table,
    // Not every sequence needs one of these.
    settings: Result<Table, Unsupported>,
    layer_volumes: Result<Table, Unsupported>,
    synth_volumes: Result<Table, Unsupported>,
    loops: Result<Table, Unsupported>,
    strings: Result<Table, Unsupported>,
}
impl<'a> Reader<'a> {
    pub(super) fn new(bank: &UtfTable, stored: &'a HashSet<i32>) -> Result<Self, Unsupported> {
        let volume = bank.rows.first().and_then(|header| header.get("AcbVolume"));
        if volume.is_some_and(|volume| !matches!(volume, Value::F32(1.0))) {
            return Err(Unsupported("AcbVolume is not 1".into()));
        }
        let read = |name, columns| Table::read(bank, name, columns);
        Ok(Self {
            stored,
            cues: read("CueTable", columns::CUE)?,
            sequences: read("BlockSequenceTable", columns::SEQUENCE)?,
            blocks: read("BlockTable", columns::BLOCK)?,
            tracks: read("TrackTable", columns::TRACK)?,
            events: read("TrackEventTable", columns::COMMAND)?,
            synths: read("SynthTable", columns::SYNTH)?,
            waveforms: read("WaveformTable", columns::WAVEFORM)?,
            settings: read("SeqCommandTable", columns::COMMAND),
            layer_volumes: read("TrackCommandTable", columns::COMMAND),
            synth_volumes: read("SynthCommandTable", columns::COMMAND),
            loops: read("WaveformExtensionDataTable", columns::LOOP),
            strings: read("StringValueTable", columns::STRING),
        })
    }

    pub(super) fn cue(&self, row: usize) -> Result<Sequence, Unsupported> {
        let sequence = self.cues.row(row)?.number("ReferenceIndex")?;
        let sequence = self.sequences.row(sequence)?;
        if let Some(settings) = command_list(sequence, &self.settings)? {
            settings.check_settings()?;
        }
        let layers = sequence.rows("TrackIndex", "NumTracks")?.into_iter();
        let layers: Vec<_> = layers
            .map(|row| self.layer(row))
            .collect::<Result<_, _>>()?;
        let rows = sequence.rows("BlockIndex", "NumBlocks")?;
        if rows.is_empty() {
            return Err(sequence.refuse("has no blocks"));
        }
        let mut waves = Vec::new();
        let blocks = (0..rows.len()).map(|index| self.block(&rows, index, &layers, &mut waves));
        let blocks = blocks.collect::<Result<_, _>>()?;
        Ok(Sequence { blocks, waves })
    }
    /// The volumes of a layer. Its track in the sequence itself plays nothing.
    fn layer(&self, row: usize) -> Result<Vec<u16>, Unsupported> {
        let track = self.tracks.row(row)?;
        if track.reference("EventIndex")?.is_some() {
            return Err(track.refuse("is a layer with events"));
        }
        volumes(track, &self.layer_volumes)
    }
    fn block(
        &self,
        sequence: &[usize],
        index: usize,
        layers: &[Vec<u16>],
        waves: &mut Vec<Wave>,
    ) -> Result<Block, Unsupported> {
        let block = self.blocks.row(sequence[index])?;
        let milliseconds = u32::try_from(block.number("Length")?).ok();
        // The largest number stands for a length that is not known.
        let milliseconds = milliseconds.filter(|length| *length != u32::MAX);
        let rest = u32::try_from(block.number("LengthUs")?).ok();
        let duration_us = match milliseconds.zip(rest) {
            None | Some((0, 0)) => return Err(block.invalid("Length")),
            Some((milliseconds, rest)) => u64::from(milliseconds) * 1000 + u64::from(rest),
        };
        let (playback, next) = playback(block, sequence)?;
        let tracks = block.rows("TrackIndex", "NumTracks")?;
        if tracks.len() != layers.len() {
            let (tracks, layers) = (tracks.len(), layers.len());
            return Err(block.refuse(format!("has {tracks} tracks for {layers} layers")));
        }
        let mut notes = Vec::new();
        for (track, (row, layer)) in tracks.into_iter().zip(layers).enumerate() {
            for (at_us, synth) in self.track(row, duration_us)? {
                let synth = self.synths.row(synth)?;
                let wave = self.wave(synth)?;
                match waves.iter().find(|known| known.awb_id == wave.awb_id) {
                    None => waves.push(wave),
                    Some(known) if *known == wave => {}
                    Some(_) => {
                        return Err(synth.refuse("plays a waveform that also has other loops"))
                    }
                }
                let volumes = [&layer[..], &volumes(synth, &self.synth_volumes)?].concat();
                let group = synth.text("VoiceLimitGroupName")?;
                notes.push(Note {
                    at_us,
                    track,
                    awb_id: wave.awb_id,
                    gain: gain(&volumes),
                    voice_limit_group: (!group.is_empty()).then(|| group.to_owned()),
                });
            }
        }
        Ok(Block {
            index,
            name: self.block_name(block)?,
            duration_us,
            playback,
            loops: block.number("NumLoops")?,
            next,
            transition: transition(block)?,
            notes,
        })
    }
    /// `Name` refers to the strings of the bank.
    fn block_name(&self, block: Row<'_>) -> Result<Option<String>, Unsupported> {
        if !block.has("Name") {
            return Ok(None);
        }
        let Some(name) = block.reference("Name")? else {
            return Ok(None);
        };
        let strings = self.strings.as_ref().map_err(Clone::clone)?;
        Ok(Some(strings.row(name)?.text("StringValue")?.to_owned()))
    }
    /// Start and synth of the notes of a track in a block.
    fn track(&self, row: usize, duration_us: u64) -> Result<Vec<(u64, usize)>, Unsupported> {
        let track = self.tracks.row(row)?;
        if track.reference("CommandIndex")?.is_some() {
            return Err(track.refuse("has commands inside of a block"));
        }
        let Some(events) = track.reference("EventIndex")? else {
            return Ok(Vec::new());
        };
        let events = self.events.row(events)?;
        let (notes, length_us) = CommandList::new(events)?.notes()?;
        if length_us.abs_diff(duration_us) > ROUNDING_US {
            let reason = format!("takes {length_us} us in a block of {duration_us} us");
            return Err(events.refuse(reason));
        }
        Ok(notes)
    }
    fn wave(&self, synth: Row<'_>) -> Result<Wave, Unsupported> {
        let items = synth.bytes("ReferenceItems")?.try_into().ok();
        let waveform = items.and_then(|item| reference(item, WAVEFORM));
        let waveform = waveform.ok_or_else(|| synth.refuse("does not play a single waveform"))?;
        let waveform = self.waveforms.row(waveform)?;
        let awb_id = i32::try_from(waveform.number("MemoryAwbId")?).ok();
        let awb_id = awb_id.filter(|id| self.stored.contains(id));
        let loop_region = match waveform.number("LoopFlag")? {
            1 => None,
            2 => Some(self.loop_region(waveform)?),
            flag => return Err(waveform.refuse(format!("has the unknown LoopFlag {flag}"))),
        };
        Ok(Wave {
            awb_id: awb_id.ok_or_else(|| waveform.refuse("is not in the AWB"))?,
            loop_region,
        })
    }
    fn loop_region(&self, waveform: Row<'_>) -> Result<LoopRegion, Unsupported> {
        let loops = self.loops.as_ref().map_err(Clone::clone)?;
        let samples = loops.row(waveform.number("ExtensionData")?)?;
        let region = LoopRegion {
            start_sample: samples.number("LoopStart")? as u64,
            end_sample: samples.number("LoopEnd")? as u64,
        };
        if region.start_sample >= region.end_sample {
            return Err(samples.invalid("LoopEnd"));
        }
        Ok(region)
    }
}

fn playback(block: Row<'_>, sequence: &[usize]) -> Result<(Playback, Option<usize>), Unsupported> {
    let destinations = block.rows("DestinationBlocks", "NumDestinationBlocks")?;
    match (block.number("PlaybackType")?, &destinations[..]) {
        (0, []) => Ok((Playback::Once, None)),
        (1, []) => Ok((Playback::Loop, None)),
        // The table names the row of the block, a reader needs its position.
        (2, [row]) => match sequence.iter().position(|block| block == row) {
            Some(next) => Ok((Playback::Jump, Some(next))),
            None => Err(block.refuse("jumps out of the sequence")),
        },
        (kind, to) => {
            let count = to.len();
            Err(block.refuse(format!("has PlaybackType {kind} with {count} destinations")))
        }
    }
}
fn transition(block: Row<'_>) -> Result<Transition, Unsupported> {
    let (timing, divisions) = match block.number("TransitionTiming")? {
        0 => (Timing::BlockEnd, None),
        1 => match block.number("TransitionTimingValue")? {
            0 | 1 | NO_ROW => return Err(block.invalid("TransitionTimingValue")),
            divisions => (Timing::Division, Some(divisions)),
        },
        2 => (Timing::Immediate, None),
        other => return Err(block.refuse(format!("has the unknown TransitionTiming {other}"))),
    };
    let mode = match block.number("TransitionMode")? {
        0 => None,
        1 => Some(1),
        other => return Err(block.refuse(format!("has the unknown TransitionMode {other}"))),
    };
    Ok(Transition {
        timing,
        divisions,
        mode,
    })
}

/// The command list that a row refers to, if any.
fn command_list<'a>(
    row: Row<'_>,
    lists: &'a Result<Table, Unsupported>,
) -> Result<Option<CommandList<'a>>, Unsupported> {
    let Some(list) = row.reference("CommandIndex")? else {
        return Ok(None);
    };
    let lists = lists.as_ref().map_err(Clone::clone)?;
    CommandList::new(lists.row(list)?).map(Some)
}
fn volumes(row: Row<'_>, lists: &Result<Table, Unsupported>) -> Result<Vec<u16>, Unsupported> {
    let list = command_list(row, lists)?;
    list.map_or(Ok(Vec::new()), |list| list.volumes())
}
/// The product of volumes in percent. Dividing once keeps decimals short: 70 and 10 give 0.07.
fn gain(volumes: &[u16]) -> f64 {
    let product: f64 = volumes.iter().map(|volume| f64::from(*volume)).product();
    let scale: f64 = volumes.iter().map(|_| 100.0).product();
    product / scale
}
