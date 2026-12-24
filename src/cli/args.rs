//! What the arguments of the program ask for.
use std::path::PathBuf;

pub(super) const USAGE: &str = "usage: sirius-asset-updater [serve CONFIG | check | probe | verify DIRECTORY | verify-export DIRECTORY REGION(jp|hk|en|kr) | inspect-catalog FILE | inspect-keys FILE | export CONFIG | publish CONFIG | plan-storage CONFIG]";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Help,
    Version,
    /// Everything that uses the main configuration.
    Download(Action),
    Serve(PathBuf),
    Export(PathBuf),
    Publish(PathBuf),
    PlanStorage(PathBuf),
    Verify(PathBuf),
    /// The region is judged when the command runs, because its old name is worth a line in the log.
    VerifyExport {
        directory: PathBuf,
        region: String,
    },
    InspectCatalog(PathBuf),
    InspectKeys(PathBuf),
    /// No known command, or one with too few or too many arguments.
    Unknown,
}

/// How far a download goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// Reads configuration and secrets only.
    Check,
    /// Asks the Game API, but not the CDN.
    Probe,
    Fetch,
}

impl Command {
    pub(super) fn parse(arguments: &[String]) -> Self {
        let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
        match arguments[..] {
            [] => Self::Download(Action::Fetch),
            ["check"] => Self::Download(Action::Check),
            ["probe"] => Self::Download(Action::Probe),
            ["--help"] => Self::Help,
            ["--version"] => Self::Version,
            ["serve", config] => Self::Serve(config.into()),
            ["export", config] => Self::Export(config.into()),
            ["publish", config] => Self::Publish(config.into()),
            ["plan-storage", config] => Self::PlanStorage(config.into()),
            ["verify", directory] => Self::Verify(directory.into()),
            ["verify-export", directory, region] => Self::VerifyExport {
                directory: directory.into(),
                region: region.into(),
            },
            ["inspect-catalog", file] => Self::InspectCatalog(file.into()),
            ["inspect-keys", file] => Self::InspectKeys(file.into()),
            _ => Self::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Command {
        Command::parse(&arguments.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn commands_need_exactly_their_arguments() {
        let known: [(&[&str], Command); 13] = [
            (&[], Command::Download(Action::Fetch)),
            (&["check"], Command::Download(Action::Check)),
            (&["probe"], Command::Download(Action::Probe)),
            (&["--help"], Command::Help),
            (&["--version"], Command::Version),
            (&["serve", "a"], Command::Serve("a".into())),
            (&["export", "a"], Command::Export("a".into())),
            (&["publish", "a"], Command::Publish("a".into())),
            (&["plan-storage", "a"], Command::PlanStorage("a".into())),
            (&["verify", "a"], Command::Verify("a".into())),
            (
                &["verify-export", "a", "tw"],
                Command::VerifyExport {
                    directory: "a".into(),
                    region: "tw".into(),
                },
            ),
            (
                &["inspect-catalog", "a"],
                Command::InspectCatalog("a".into()),
            ),
            (&["inspect-keys", "a"], Command::InspectKeys("a".into())),
        ];
        for (arguments, command) in known {
            assert_eq!(parse(arguments), command);
            assert_eq!(parse(&[arguments, &["more"]].concat()), Command::Unknown);
            if let [command, _, ..] = arguments {
                assert_eq!(parse(&[command]), Command::Unknown);
            }
        }
        for arguments in [&[""][..], &["Check"], &["download"], &["--help", "serve"]] {
            assert_eq!(parse(arguments), Command::Unknown);
        }
    }
}
