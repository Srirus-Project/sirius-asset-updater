//! Which client and protocol versions of a snapshot a configuration accepts.
use serde::{Deserialize, Serialize};

/// Longer versions than any client has; they bound what a snapshot can make this code compare.
const MAX_NUMBERS: usize = 8;
const MAX_DIGITS: usize = 9;

/// How the versions of a snapshot must agree with the configured ones.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VersionPolicy {
    /// Both are the configured text.
    #[default]
    Exact,
    /// Neither is lower than the configured one. Every version must consist of numbers.
    AtLeast,
}
impl VersionPolicy {
    /// Whether any snapshot can agree with `configured`.
    pub fn supports(self, configured: &str) -> bool {
        self.accepts(configured, configured)
    }
    pub(super) fn accepts(self, configured: &str, reported: &str) -> bool {
        match self {
            Self::Exact => reported == configured,
            Self::AtLeast => numbers(configured)
                .zip(numbers(reported))
                .is_some_and(|(least, reported)| reported >= least),
        }
    }
}

/// The numbers of a version such as `1.10.3`, without zeros at the end: 1.1 and 1.1.0 are the same.
fn numbers(version: &str) -> Option<Vec<u32>> {
    if version.split('.').count() > MAX_NUMBERS {
        return None;
    }
    let mut numbers = version.split('.').map(number).collect::<Option<Vec<_>>>()?;
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some(numbers)
}
/// Digits only, because the parser of the standard library also takes a sign.
fn number(part: &str) -> Option<u32> {
    if part.len() > MAX_DIGITS || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::VersionPolicy::{AtLeast, Exact};

    #[test]
    fn exact_versions_are_the_same_text() {
        assert!(Exact.accepts("1.0.4", "1.0.4"));
        for reported in ["1.0.5", "1.0.3", "1.0.4.0", "01.0.4", ""] {
            assert!(!Exact.accepts("1.0.4", reported), "{reported}");
        }
        assert!(Exact.supports("1.0.4-beta"));
    }

    #[test]
    fn at_least_compares_numbers_and_refuses_everything_else() {
        for reported in ["1.0.4", "1.0.4.0", "1.0.5", "1.0.10", "1.1", "2", "1.0.4.1"] {
            assert!(AtLeast.accepts("1.0.4", reported), "{reported}");
        }
        for reported in ["1.0.3", "1.0.3.9", "1.0", "1", "0.9.9", "0"] {
            assert!(!AtLeast.accepts("1.0.4", reported), "{reported}");
        }
        assert!(AtLeast.accepts("1.1.0", "1.1"));
        for unparsable in [
            "",
            ".",
            "1.",
            ".5",
            "1..5",
            "v1.0.5",
            "1.0.5-beta",
            "1.0.+5",
            "1.0.-5",
            " 1.0.5",
            "1.0.5 ",
            "1.0.\u{661}",
            "9999999999",
            "1.2.3.4.5.6.7.8.9",
        ] {
            assert!(!AtLeast.accepts("1.0.4", unparsable), "{unparsable:?}");
            // Not even the same text is accepted when nothing can be compared.
            assert!(!AtLeast.accepts(unparsable, unparsable), "{unparsable:?}");
            assert!(!AtLeast.supports(unparsable), "{unparsable:?}");
        }
        assert!(AtLeast.supports("1.2.3.4.5.6.7.999999999"));
    }
}
