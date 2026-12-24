//! Which events are written: a default level and exceptions for single targets.
use crate::InvalidConfig;
use serde::Deserialize;
use sirius_asset_core::log;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Off,
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}
impl Level {
    fn accepts(self, level: &tracing::Level) -> bool {
        match self {
            Self::Off => false,
            Self::Error => *level == tracing::Level::ERROR,
            Self::Warn => *level <= tracing::Level::WARN,
            Self::Info => *level <= tracing::Level::INFO,
            Self::Debug => *level <= tracing::Level::DEBUG,
            Self::Trace => true,
        }
    }
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "off" => Self::Off,
            "error" => Self::Error,
            "warn" => Self::Warn,
            "info" => Self::Info,
            "debug" => Self::Debug,
            "trace" => Self::Trace,
            _ => return None,
        })
    }
}
/// A single level or `default[,target=level...]`; the longest matching target wins.
/// Targets match exactly or at a `::` module boundary; `filter::Targets` uses raw prefixes.
#[derive(Clone, Default, Deserialize)]
#[serde(try_from = "String")]
pub struct Levels {
    default: Level,
    targets: Vec<(String, Level)>,
}
impl From<Level> for Levels {
    fn from(default: Level) -> Self {
        Self {
            default,
            targets: vec![],
        }
    }
}
impl TryFrom<String> for Levels {
    type Error = InvalidConfig;
    fn try_from(value: String) -> Result<Self, InvalidConfig> {
        value.parse()
    }
}
impl std::str::FromStr for Levels {
    type Err = InvalidConfig;
    fn from_str(value: &str) -> Result<Self, InvalidConfig> {
        if value.len() > 1024 {
            return Err(InvalidConfig);
        }
        let mut items = value.split(',');
        let default = items.next().and_then(Level::parse).ok_or(InvalidConfig)?;
        let mut targets: Vec<(String, Level)> = vec![];
        for item in items {
            let (target, level) = item.split_once('=').ok_or(InvalidConfig)?;
            let level = Level::parse(level).ok_or(InvalidConfig)?;
            // Only application targets are ever emitted; a dependency target such as
            // `hyper` could never match, so accepting it would be a silently ignored setting.
            if !covers(log::ROOT, target)
                || !target
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
                || targets.len() == 64
                || targets.iter().any(|(t, _)| t == target)
            {
                return Err(InvalidConfig);
            }
            targets.push((target.into(), level));
        }
        targets.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
        Ok(Self { default, targets })
    }
}
impl Levels {
    /// Whether an event is written. Only application targets are, at any level.
    pub(crate) fn enabled(&self, target: &str, level: &tracing::Level) -> bool {
        covers(log::ROOT, target) && self.level(target).accepts(level)
    }
    fn level(&self, target: &str) -> Level {
        self.targets
            .iter()
            .find(|(t, _)| covers(t, target))
            .map_or(self.default, |(_, level)| *level)
    }
}
/// Whether `target` is `module` or something inside it.
fn covers(module: &str, target: &str) -> bool {
    target
        .strip_prefix(module)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}
