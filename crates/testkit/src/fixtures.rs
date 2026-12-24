//! Files of `tests/fixtures`; their origin is documented beside them.

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/",
            $name
        ))
    };
}

/// An encrypted bundle that [`crate::bundle::encrypt`] did not produce.
pub const BUNDLE_PREFIX: &[u8] = fixture!("bundle-prefix.bin");
/// Eight 16x16 MPEG-2 frames and an HCA tone from the golden download, encrypted with [`MOVIE_KEY`].
pub const MOVIE: &[u8] = fixture!(
    "golden/download/assets/cri_assets_cri/movie/opening_00000000000000000000000000000002"
);
pub const MOVIE_KEY: u64 = 305419896;
pub const LISTENER_CERT: &[u8] = fixture!("listener-cert.pem");
pub const LISTENER_KEY: &[u8] = fixture!("listener-key.pem");
/// A valid certificate that does not belong to [`LISTENER_KEY`].
pub const LISTENER_OTHER_CERT: &[u8] = fixture!("listener-other-cert.pem");

#[test]
fn every_fixture_is_documented_and_the_documents_name_existing_code() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixtures = repository.join("tests/fixtures");
    let mut text = String::new();
    for document in ["README.md", "LISTENER_TLS.md"] {
        text += &std::fs::read_to_string(fixtures.join(document)).unwrap();
    }
    let quoted: Vec<&str> = text.split('`').skip(1).step_by(2).collect();
    let mut paths = 0;
    for path in &quoted {
        if ["crates/", "src/", "tests/"]
            .iter()
            .any(|root| path.starts_with(root))
        {
            assert!(repository.join(path).exists(), "{path}");
            paths += 1;
        }
    }
    assert!(paths > 0);
    for entry in std::fs::read_dir(fixtures).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let documented = quoted
            .iter()
            .any(|quoted| quoted.trim_end_matches('/').ends_with(&name));
        assert!(documented || name == "README.md", "{name}");
    }
}
