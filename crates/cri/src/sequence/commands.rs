//! The command lists that a block sequence uses. Every command must be known.
use super::{row::Row, Unsupported};
use crate::tables::{commands, reference, END, NOTE_ON, SYNTH};

/// Adds milliseconds to the time of a track.
const WAIT_MS: u16 = 2001;
/// Adds microseconds to the time of a track.
const WAIT_US: u16 = 2005;
/// Stands without parameters before the end of a track.
const LAST: u16 = 4050;
/// Volume in percent.
const VOLUME: u16 = 0x57;

/// Bytes of a command without parameters.
pub(super) const COMMAND_LENGTH: usize = 3;

/// The commands in a row of a command table.
pub(super) struct CommandList<'a> {
    row: Row<'a>,
    bytes: &'a [u8],
}
impl<'a> CommandList<'a> {
    pub(super) fn new(row: Row<'a>) -> Result<Self, Unsupported> {
        let bytes = row.bytes("Command")?;
        Ok(Self { row, bytes })
    }
    /// Accepts the four settings that every known sequence has. The first one assigns categories; the
    /// others are only known with these values.
    pub(super) fn check_settings(&self) -> Result<(), Unsupported> {
        for command in self.commands() {
            match command? {
                (0x41, _)
                | (0x44, [0x3f, 0x80, 0, 0])
                | (0x45, [0x43, 0xfa, 0, 0])
                | (0x6f, [0, 0, 0x27, 0x10]) => {}
                (kind, parameters) => return Err(self.unknown(kind, parameters)),
            }
        }
        Ok(())
    }
    /// The volumes that a layer or a synth sets, in percent. They multiply.
    pub(super) fn volumes(&self) -> Result<Vec<u16>, Unsupported> {
        let mut volumes = Vec::new();
        for command in self.commands() {
            match command? {
                (VOLUME, &[high, low]) => volumes.push(u16::from_be_bytes([high, low])),
                (kind, parameters) => return Err(self.unknown(kind, parameters)),
            }
        }
        Ok(volumes)
    }
    /// Start and synth of the notes of a track, and the length of the track. Times are in microseconds.
    pub(super) fn notes(&self) -> Result<(Vec<(u64, usize)>, u64), Unsupported> {
        let mut notes = Vec::new();
        let mut time = 0_u64;
        for command in self.commands() {
            let (kind, parameters) = command?;
            let known = match (kind, parameters) {
                (END, []) => break,
                (NOTE_ON, parameters) => parameters
                    .try_into()
                    .ok()
                    .and_then(|synth| reference(synth, SYNTH))
                    .map(|synth| notes.push((time, synth))),
                (WAIT_MS, &[a, b, c, d]) => {
                    let wait = u64::from(u32::from_be_bytes([a, b, c, d])) * 1000;
                    time = time.saturating_add(wait);
                    Some(())
                }
                (WAIT_US, &[high, low]) => {
                    time = time.saturating_add(u64::from(u16::from_be_bytes([high, low])));
                    Some(())
                }
                (LAST, []) => Some(()),
                _ => None,
            };
            known.ok_or_else(|| self.unknown(kind, parameters))?;
        }
        Ok((notes, time))
    }

    fn commands(&self) -> impl Iterator<Item = Result<(u16, &[u8]), Unsupported>> {
        commands(self.bytes).map(|command| command.ok_or_else(|| self.row.refuse("breaks off")))
    }
    fn unknown(&self, kind: u16, parameters: &[u8]) -> Unsupported {
        let reason = format!("has the unknown command {kind:#x} with {parameters:02x?}");
        self.row.refuse(reason)
    }
}
