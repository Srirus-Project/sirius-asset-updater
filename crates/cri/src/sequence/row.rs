//! Rows of the tables that a block sequence uses, with the checks that every one of them needs.
use super::{
    columns::{Rule, Rules},
    Unsupported,
};
use crate::tables::{number, numbers, table, NO_ROW};
use cridecoder::acb::{UtfTable, Value};
use std::fmt::Display;

pub(super) struct Table {
    name: &'static str,
    columns: &'static Rules,
    table: UtfTable,
}
impl Table {
    pub(super) fn read(
        bank: &UtfTable,
        name: &'static str,
        columns: &'static Rules,
    ) -> Result<Self, Unsupported> {
        let table = table(bank, name);
        let table = table.ok_or_else(|| Unsupported(format!("{name} is missing or damaged")))?;
        Ok(Self {
            name,
            columns,
            table,
        })
    }
    /// A row that has only known columns, with values that the rules allow.
    pub(super) fn row(&self, row: usize) -> Result<Row<'_>, Unsupported> {
        let place = Row { table: self, row };
        let Some(values) = self.table.rows.get(row) else {
            return Err(place.refuse("does not exist"));
        };
        // The order of the columns in a row is that of a hash table.
        let mut values: Vec<_> = values.iter().collect();
        values.sort_unstable_by_key(|(column, _)| *column);
        for (column, value) in values {
            let known = self.columns.iter().find(|(name, _)| name == column);
            let allowed = match known.map(|(_, rule)| rule) {
                None => return Err(place.refuse(format!("has the unknown column {column}"))),
                Some(Rule::Read | Rule::Ignored) => true,
                Some(Rule::Is(expected)) => value.as_int() == Some(*expected),
                Some(Rule::Empty) => match value {
                    Value::Data(bytes) => bytes.is_empty(),
                    Value::String(text) => text.is_empty(),
                    _ => false,
                },
            };
            if !allowed {
                return Err(place.refuse(match value.as_int() {
                    Some(value) => format!("has an unknown value in {column}: {value}"),
                    None => format!("has an unknown value in {column}"),
                }));
            }
        }
        Ok(place)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    table: &'a Table,
    row: usize,
}
impl<'a> Row<'a> {
    pub(super) fn number(&self, column: &str) -> Result<usize, Unsupported> {
        number(&self.table.table, self.row, column).ok_or_else(|| self.invalid(column))
    }
    /// The row that a column refers to, if any.
    pub(super) fn reference(&self, column: &str) -> Result<Option<usize>, Unsupported> {
        Ok(Some(self.number(column)?).filter(|row| *row != NO_ROW))
    }
    pub(super) fn bytes(&self, column: &str) -> Result<&'a [u8], Unsupported> {
        match self.value(column) {
            None => Ok(&[]),
            Some(value) => value.as_bytes().ok_or_else(|| self.invalid(column)),
        }
    }
    pub(super) fn text(&self, column: &str) -> Result<&'a str, Unsupported> {
        match self.value(column) {
            None => Ok(""),
            Some(value) => value.as_string().ok_or_else(|| self.invalid(column)),
        }
    }
    /// The row numbers in a column. Another column has their count.
    pub(super) fn rows(&self, column: &str, count: &str) -> Result<Vec<usize>, Unsupported> {
        let count = self.number(count)?;
        numbers(self.bytes(column)?)
            .filter(|rows| rows.len() == count)
            .ok_or_else(|| self.invalid(column))
    }
    pub(super) fn has(&self, column: &str) -> bool {
        self.value(column).is_some()
    }
    /// The value is of the wrong type, refers to nothing or contradicts another one.
    pub(super) fn invalid(&self, column: &str) -> Unsupported {
        self.refuse(format!("has an invalid {column}"))
    }
    pub(super) fn refuse(&self, reason: impl Display) -> Unsupported {
        Unsupported(format!("{}[{}] {reason}", self.table.name, self.row))
    }
    fn value(&self, column: &str) -> Option<&'a Value> {
        self.table.table.rows.get(self.row)?.get(column)
    }
}
