//! Regular expressions from configuration files, compiled within the limits of the option they belong to.
use crate::Error;
use regex::{Regex, RegexBuilder};

/// What one option accepts.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub patterns: usize,
    /// Length of one pattern in bytes.
    pub pattern_bytes: usize,
    /// Memory of one compiled pattern in bytes.
    pub compiled_bytes: usize,
}

/// An ordered list of compiled patterns.
#[derive(Clone, Debug, Default)]
pub struct Patterns(Vec<Regex>);

impl Patterns {
    pub fn compile(values: &[String], limits: &Limits) -> Result<Self, Error> {
        if values.len() > limits.patterns || values.iter().any(|v| v.len() > limits.pattern_bytes) {
            return Err(Error::Config);
        }
        #[cfg(any(test, feature = "testing"))]
        testing::record(values);
        values
            .iter()
            .map(|value| {
                RegexBuilder::new(value)
                    .size_limit(limits.compiled_bytes)
                    .build()
                    .map_err(|_| Error::Config)
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Whether any pattern matches.
    pub fn matches(&self, text: &str) -> bool {
        self.0.iter().any(|pattern| pattern.is_match(text))
    }
    /// Index of the first pattern that matches, or the number of patterns.
    pub fn rank(&self, text: &str) -> usize {
        self.0
            .iter()
            .position(|pattern| pattern.is_match(text))
            .unwrap_or(self.0.len())
    }
}

/// For tests that no caller compiles its patterns again for every file. The count is kept per pattern, so a
/// test with a pattern of its own is not disturbed by those beside it.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use std::{
        collections::BTreeMap,
        sync::{Mutex, PoisonError},
    };

    static COMPILED: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

    pub(super) fn record(values: &[String]) {
        let mut compiled = COMPILED.lock().unwrap_or_else(PoisonError::into_inner);
        for value in values {
            *compiled.entry(value.clone()).or_default() += 1;
        }
    }
    /// How often this process has compiled `pattern`.
    pub fn compilations(pattern: &str) -> usize {
        let compiled = COMPILED.lock().unwrap_or_else(PoisonError::into_inner);
        compiled.get(pattern).copied().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        patterns: 3,
        pattern_bytes: 8,
        compiled_bytes: 16 * 1024,
    };

    fn compile(values: &[&str]) -> Result<Patterns, Error> {
        let values: Vec<String> = values.iter().map(|v| (*v).into()).collect();
        Patterns::compile(&values, &LIMITS)
    }

    #[test]
    fn count_length_and_compiled_size_are_bounded() {
        assert!(compile(&["a", "b", "c"]).is_ok());
        assert!(matches!(compile(&["a", "b", "c", "d"]), Err(Error::Config)));
        assert!(compile(&["12345678"]).is_ok());
        assert!(matches!(compile(&["123456789"]), Err(Error::Config)));
        assert!(matches!(compile(&["a{9999}"]), Err(Error::Config)));
        assert!(matches!(compile(&["("]), Err(Error::Config)));
    }

    #[test]
    fn matching_and_rank_follow_the_order_of_the_list() {
        let patterns = compile(&["^b", "a$", "b"]).unwrap();
        assert!(patterns.matches("ba") && !patterns.matches("c"));
        assert_eq!(
            ["bx", "xa", "xb", "c"].map(|text| patterns.rank(text)),
            [0, 1, 2, 3]
        );
        let none = compile(&[]).unwrap();
        assert!(none.is_empty() && !none.matches("a"));
        assert_eq!(none.rank("a"), 0);
    }

    #[test]
    fn patterns_are_compiled_with_their_list_and_not_while_matching() {
        assert_eq!(testing::compilations("^once"), 0);
        let patterns = compile(&["^once"]).unwrap();
        for text in ["once", "twice", "once more"] {
            patterns.matches(text);
            patterns.rank(text);
        }
        assert_eq!(testing::compilations("^once"), 1);
    }
}
