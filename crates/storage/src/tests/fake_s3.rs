//! The fake S3 of the testkit and a configuration that publishes to it.
use super::*;
use sirius_asset_testkit::{
    env::Variable,
    s3::{ACCESS_KEY, S3, SECRET_KEY},
};

pub(super) struct Server {
    pub(super) s3: S3,
    pub(super) config: Config,
    /// Variables with the access key and the secret key.
    pub(super) env: [Variable; 2],
}
pub(super) async fn server() -> Server {
    let s3 = S3::start().await;
    let env = [
        Variable::new("STORAGE_ACCESS", ACCESS_KEY),
        Variable::new("STORAGE_SECRET", SECRET_KEY),
    ];
    let config = config(Provider {
        name: "s3".into(),
        prefix: "assets".into(),
        public_base_url: None,
        layout: Layout::Publication,
        backend: Backend::S3 {
            credentials_file: None,
            assume_role: None,
            request_payer: false,
            endpoint: s3.endpoint().into(),
            write_options: Box::default(),
            path_style: true,
            public_read: false,
            public_read_include: vec![],
            public_read_exclude: vec![],
            bucket: "synthetic-bucket".into(),
            region: "test-region".into(),
            access_key_id_env: env[0].name().into(),
            secret_access_key_env: env[1].name().into(),
            session_token_env: None,
        },
    });
    Server { s3, config, env }
}
