//! How a remote resource is stored on the CDN.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// Unity bundle whose first bytes are encrypted.
    EncryptedBundle,
    UnityBundle,
    Cri,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_names_are_frozen() {
        for (provider, name) in [
            (Provider::EncryptedBundle, r#""encrypted_bundle""#),
            (Provider::UnityBundle, r#""unity_bundle""#),
            (Provider::Cri, r#""cri""#),
        ] {
            assert_eq!(sonic_rs::to_string(&provider).unwrap(), name);
            assert_eq!(sonic_rs::from_str::<Provider>(name).unwrap(), provider);
        }
    }
}
