//! Access to the tables of a sound bank. A column can be declared without a value, which means zero. The
//! decoder drops such a column, so a missing number is read as zero.
use cridecoder::acb::{UtfTable, Value};
use std::io::Cursor;

/// No row, in a column that refers to one.
pub(crate) const NO_ROW: usize = 0xFFFF;
/// Kind of a reference to a row of the WaveformTable.
pub(crate) const WAVEFORM: u16 = 1;
/// Kind of a reference to a row of the SynthTable.
pub(crate) const SYNTH: u16 = 2;
/// Track command that starts a note. Its parameters refer to what sounds.
pub(crate) const NOTE_ON: u16 = 2000;
/// Track command after which nothing counts.
pub(crate) const END: u16 = 0;

/// The table in a column of the header.
pub(crate) fn table(bank: &UtfTable, name: &str) -> Option<UtfTable> {
    UtfTable::new(Cursor::new(bytes(bank, 0, name)?)).ok()
}
pub(crate) fn number(table: &UtfTable, row: usize, column: &str) -> Option<usize> {
    let value = table.rows.get(row)?.get(column);
    usize::try_from(value.map_or(Some(0), Value::as_int)?).ok()
}
pub(crate) fn bytes<'a>(table: &'a UtfTable, row: usize, column: &str) -> Option<&'a [u8]> {
    table.rows.get(row)?.get(column)?.as_bytes()
}
pub(crate) fn text<'a>(table: &'a UtfTable, row: usize, column: &str) -> Option<&'a str> {
    table.rows.get(row)?.get(column)?.as_string()
}

/// Row numbers, or pairs of the kind and the row of a reference.
pub(crate) fn numbers(bytes: &[u8]) -> Option<Vec<usize>> {
    let (numbers, rest) = bytes.as_chunks();
    let number = |&number| usize::from(u16::from_be_bytes(number));
    rest.is_empty()
        .then(|| numbers.iter().map(number).collect())
}
/// The row that a reference of the expected kind names.
pub(crate) fn reference(bytes: &[u8; 4], expected: u16) -> Option<usize> {
    let [kind, row] = [[bytes[0], bytes[1]], [bytes[2], bytes[3]]].map(u16::from_be_bytes);
    (kind == expected).then_some(usize::from(row))
}
/// The commands of a command column with their parameters. A list that breaks off ends with `None`.
pub(crate) fn commands(mut bytes: &[u8]) -> impl Iterator<Item = Option<(u16, &[u8])>> {
    std::iter::from_fn(move || {
        let command = match bytes {
            [] => return None,
            [high, low, length, rest @ ..] => {
                rest.split_at_checked(usize::from(*length))
                    .map(|(parameters, next)| {
                        bytes = next;
                        (u16::from_be_bytes([*high, *low]), parameters)
                    })
            }
            _ => None,
        };
        if command.is_none() {
            bytes = &[];
        }
        Some(command)
    })
}
