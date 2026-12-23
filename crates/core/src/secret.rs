//! Rules for the environment variables that hold secrets. The rules differ on purpose: the download client
//! passes on whatever the operator set, while storage credentials end up in signatures and headers.
//! No error names a variable or a value.
use crate::Error;

/// Name of an environment variable that a configuration may refer to.
pub fn is_env_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Tokens, CDN credentials, keys and proxies of the download client: any value that is not empty.
pub fn present(name: &str) -> Result<String, Error> {
    std::env::var(name)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or(Error::Secret)
}

/// Storage credentials: a valid name, and a value that is not blank, has at most 8192 bytes and no control
/// characters.
pub fn storage(name: &str) -> Result<String, Error> {
    if !is_env_name(name) {
        return Err(Error::Config);
    }
    let value = std::env::var(name).map_err(|_| Error::Secret)?;
    if value.trim().is_empty() || value.len() > 8192 || value.chars().any(char::is_control) {
        return Err(Error::Secret);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each test uses names of its own, because the environment belongs to the whole process.
    fn set(name: &str, value: &str) {
        std::env::set_var(name, value);
    }

    #[test]
    fn variable_names_have_a_length_and_a_character_set() {
        for name in ["A", "a_1", &"N".repeat(255), &"N".repeat(256)] {
            assert!(is_env_name(name), "{name}");
        }
        for name in ["", "A-B", "A.B", "A B", "A=B", "Ä", &"N".repeat(257)] {
            assert!(!is_env_name(name), "{name}");
        }
    }

    #[test]
    fn download_secrets_only_have_to_be_present() {
        const NAME: &str = "SIRIUS_CORE_TEST_PRESENT";
        assert!(matches!(present(NAME), Err(Error::Secret)));
        set(NAME, "");
        assert!(matches!(present(NAME), Err(Error::Secret)));
        for value in [" ", "a\nb", &"v".repeat(8193)] {
            set(NAME, value);
            assert_eq!(present(NAME).unwrap(), value);
        }
        // The name is not checked either.
        set("SIRIUS-CORE.TEST", "value");
        assert_eq!(present("SIRIUS-CORE.TEST").unwrap(), "value");
        assert!(matches!(present(""), Err(Error::Secret)));
    }

    #[test]
    fn storage_secrets_are_bounded_printable_and_well_named() {
        const NAME: &str = "SIRIUS_CORE_TEST_STORAGE";
        assert!(matches!(storage(NAME), Err(Error::Secret)));
        for value in ["v", "two words", &"v".repeat(8191), &"v".repeat(8192)] {
            set(NAME, value);
            assert_eq!(storage(NAME).unwrap(), value);
        }
        for value in ["", " ", "\t", "a\nb", "a\u{85}b", &"v".repeat(8193)] {
            set(NAME, value);
            assert!(matches!(storage(NAME), Err(Error::Secret)));
        }
        let longest = "N".repeat(256);
        set(&longest, "value");
        assert_eq!(storage(&longest).unwrap(), "value");
        for name in ["", "SIRIUS-CORE.TEST", &"N".repeat(257)] {
            assert!(matches!(storage(name), Err(Error::Config)));
        }
    }
}
