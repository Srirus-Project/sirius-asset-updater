//! What the program calls itself towards servers.

/// Name and version of the program. Only the root package knows them and hands them down; `CARGO_PKG_*` in
/// any other crate names that crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppIdentity {
    pub name: &'static str,
    pub version: &'static str,
}
impl AppIdentity {
    pub fn user_agent(&self) -> String {
        format!("{}/{}", self.name, self.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_is_name_and_version() {
        let identity = AppIdentity {
            name: "updater",
            version: "1.2.3",
        };
        assert_eq!(identity.user_agent(), "updater/1.2.3");
    }
}
