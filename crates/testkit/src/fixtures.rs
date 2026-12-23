//! Files of `tests/fixtures`; their origin is documented beside them.
pub const BUNDLE_PREFIX: &[u8] = include_bytes!("../../../tests/fixtures/bundle-prefix.bin");
pub const LISTENER_CERT: &[u8] = include_bytes!("../../../tests/fixtures/listener-cert.pem");
pub const LISTENER_KEY: &[u8] = include_bytes!("../../../tests/fixtures/listener-key.pem");
/// A valid certificate that does not belong to [`LISTENER_KEY`].
pub const LISTENER_OTHER_CERT: &[u8] =
    include_bytes!("../../../tests/fixtures/listener-other-cert.pem");
