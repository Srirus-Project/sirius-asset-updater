//! Configuration documents for tests that need a valid one and care about few of its settings.

/// A JP download configuration for the Game API at `root`. The environment variable `secret` stands for
/// every token and password.
pub fn download(root: &str, secret: &str) -> String {
    let document = sonic_rs::json!({
        "region": "jp",
        "game_api_root": root,
        "internal_token_env": secret,
        "environment": "release",
        "client_version": "1.0.3",
        "output": "unused",
        "cdn_roots": {"https://static.example": {"username_env": secret, "credential_env": secret}}
    });
    sonic_rs::to_string(&document).unwrap()
}
