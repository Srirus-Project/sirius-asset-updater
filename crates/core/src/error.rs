//! The one error type of the project. Its codes are part of the interface: job records, receivers and
//! operators match on them.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("storage publication failed")]
    Storage,
    #[error("unknown or empty catalog selection key")]
    Selection,
    #[error("cn is reserved; no verified endpoint or protocol is available")]
    ReservedRegion,
    #[error("export failed: {0}")]
    Export(String),
    #[error("published output failed offline integrity verification")]
    Verification,
    #[error("another updater is using this cache directory")]
    Busy,
    #[error("preflight failed; run the check command to inspect configuration fields")]
    Preflight,
    #[error("game service is unavailable or under maintenance")]
    Unavailable,
    #[error("job execution deadline exceeded")]
    JobTimeout,
    #[error("operation cancelled")]
    Cancelled,
    #[error("unsupported resource provider")]
    Provider,
    #[error("unsafe or unrecognized resource path")]
    AssetPath,
    #[error("invalid Unity bundle or incorrect decryption configuration")]
    Bundle,
    #[error("invalid configuration")]
    Config,
    #[error("required secret is unavailable")]
    Secret,
    #[error("snapshot is stale or incompatible")]
    Snapshot,
    #[error("request failed")]
    Transport,
    #[error("upstream HTTP status {0}")]
    Status(u16),
    #[error("response exceeds configured size limit")]
    Size,
    #[error("unsupported catalog format (expected Addressables binary v2)")]
    Catalog,
    #[error("local file operation failed")]
    Io,
    #[error("remote configuration source is unavailable")]
    RemoteConfig,
    #[error("the list of pending keys, _sirius/pending.jsonl, is unreadable; docs/STABLE_LAYOUT.md describes the repair")]
    PendingList,
    /// Names the two targets.
    #[error("stable storage targets overlap: {0}")]
    TargetOverlap(String),
    #[error("the stable storage target belongs to another region, or its _sirius/version.json is unreadable; docs/STORAGE.md describes the repair")]
    TargetRegion,
    #[error("the raw bundle {bundle} needs {dependency}, which {}", absence(*.downloaded))]
    MissingDependency {
        bundle: String,
        dependency: String,
        /// Whether only the selection of the export leaves the dependency out.
        downloaded: bool,
    },
}
fn absence(downloaded: bool) -> &'static str {
    if downloaded {
        "this export does not select"
    } else {
        "was not downloaded"
    }
}
impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Storage => "storage_failed",
            Self::Selection | Self::MissingDependency { .. } => "invalid_selection",
            Self::ReservedRegion => "reserved_region",
            Self::Export(_) => "export_failed",
            Self::Verification => "verification_failed",
            Self::Busy => "cache_busy",
            Self::Preflight => "preflight_failed",
            Self::Unavailable => "upstream_unavailable",
            Self::JobTimeout => "job_timeout",
            Self::Cancelled => "cancelled",
            Self::Provider => "unsupported_provider",
            Self::AssetPath => "invalid_asset_path",
            Self::Bundle => "invalid_bundle",
            Self::Config => "invalid_config",
            Self::Secret => "secret_unavailable",
            Self::Snapshot => "invalid_snapshot",
            Self::Transport => "transport_failed",
            Self::Status(_) => "upstream_http_status",
            Self::Size => "size_limit",
            Self::Catalog => "invalid_catalog",
            Self::Io => "io_failed",
            Self::RemoteConfig => "remote_config_unavailable",
            Self::PendingList => "invalid_pending_list",
            Self::TargetOverlap(_) => "storage_target_overlap",
            Self::TargetRegion => "storage_region_mismatch",
        }
    }
    pub fn http_status(&self) -> Option<u16> {
        if let Self::Status(code) = self {
            Some(*code)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists every variant once. A new variant does not compile here until the table has a line for it.
    fn position(error: &Error) -> usize {
        match error {
            Error::Storage => 0,
            Error::Selection => 1,
            Error::ReservedRegion => 2,
            Error::Export(_) => 3,
            Error::Verification => 4,
            Error::Busy => 5,
            Error::Preflight => 6,
            Error::Unavailable => 7,
            Error::JobTimeout => 8,
            Error::Cancelled => 9,
            Error::Provider => 10,
            Error::AssetPath => 11,
            Error::Bundle => 12,
            Error::Config => 13,
            Error::Secret => 14,
            Error::Snapshot => 15,
            Error::Transport => 16,
            Error::Status(_) => 17,
            Error::Size => 18,
            Error::Catalog => 19,
            Error::Io => 20,
            Error::RemoteConfig => 21,
            Error::PendingList => 22,
            Error::TargetOverlap(_) => 23,
            Error::TargetRegion => 24,
            Error::MissingDependency { .. } => 25,
        }
    }

    #[test]
    fn codes_and_messages_are_frozen() {
        let table = [
            (
                Error::Storage,
                "storage_failed",
                "storage publication failed",
            ),
            (
                Error::Selection,
                "invalid_selection",
                "unknown or empty catalog selection key",
            ),
            (
                Error::ReservedRegion,
                "reserved_region",
                "cn is reserved; no verified endpoint or protocol is available",
            ),
            (
                Error::Export("decoder text".into()),
                "export_failed",
                "export failed: decoder text",
            ),
            (
                Error::Verification,
                "verification_failed",
                "published output failed offline integrity verification",
            ),
            (
                Error::Busy,
                "cache_busy",
                "another updater is using this cache directory",
            ),
            (
                Error::Preflight,
                "preflight_failed",
                "preflight failed; run the check command to inspect configuration fields",
            ),
            (
                Error::Unavailable,
                "upstream_unavailable",
                "game service is unavailable or under maintenance",
            ),
            (
                Error::JobTimeout,
                "job_timeout",
                "job execution deadline exceeded",
            ),
            (Error::Cancelled, "cancelled", "operation cancelled"),
            (
                Error::Provider,
                "unsupported_provider",
                "unsupported resource provider",
            ),
            (
                Error::AssetPath,
                "invalid_asset_path",
                "unsafe or unrecognized resource path",
            ),
            (
                Error::Bundle,
                "invalid_bundle",
                "invalid Unity bundle or incorrect decryption configuration",
            ),
            (Error::Config, "invalid_config", "invalid configuration"),
            (
                Error::Secret,
                "secret_unavailable",
                "required secret is unavailable",
            ),
            (
                Error::Snapshot,
                "invalid_snapshot",
                "snapshot is stale or incompatible",
            ),
            (Error::Transport, "transport_failed", "request failed"),
            (
                Error::Status(503),
                "upstream_http_status",
                "upstream HTTP status 503",
            ),
            (
                Error::Size,
                "size_limit",
                "response exceeds configured size limit",
            ),
            (
                Error::Catalog,
                "invalid_catalog",
                "unsupported catalog format (expected Addressables binary v2)",
            ),
            (Error::Io, "io_failed", "local file operation failed"),
            (
                Error::RemoteConfig,
                "remote_config_unavailable",
                "remote configuration source is unavailable",
            ),
            (
                Error::PendingList,
                "invalid_pending_list",
                "the list of pending keys, _sirius/pending.jsonl, is unreadable; docs/STABLE_LAYOUT.md describes the repair",
            ),
            (
                Error::TargetOverlap("a and b".into()),
                "storage_target_overlap",
                "stable storage targets overlap: a and b",
            ),
            (
                Error::TargetRegion,
                "storage_region_mismatch",
                "the stable storage target belongs to another region, or its _sirius/version.json is unreadable; docs/STORAGE.md describes the repair",
            ),
            (
                Error::MissingDependency {
                    bundle: "a.bundle".into(),
                    dependency: "b.bundle".into(),
                    downloaded: false,
                },
                "invalid_selection",
                "the raw bundle a.bundle needs b.bundle, which was not downloaded",
            ),
        ];
        assert_eq!(table.len(), 26);
        for (index, (error, code, message)) in table.iter().enumerate() {
            assert_eq!(position(error), index);
            assert_eq!(error.code(), *code);
            assert_eq!(error.to_string(), *message);
            let status = matches!(error, Error::Status(_)).then_some(503);
            assert_eq!(error.http_status(), status);
        }
        let unselected = Error::MissingDependency {
            bundle: "a.bundle".into(),
            dependency: "b.bundle".into(),
            downloaded: true,
        };
        assert_eq!(
            unselected.to_string(),
            "the raw bundle a.bundle needs b.bundle, which this export does not select"
        );
    }
}
