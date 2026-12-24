//! Fake servers of one region, with the configuration and the secrets of a client that uses them.
use super::{config, global_config};
use crate::{AssetConfig, CatalogClient, CdnAuth, Config, DecryptConfig};
use sirius_asset_catalog::CdnAuthorization;
use sirius_asset_core::{identity::AppIdentity, region::Region};
use sirius_asset_testkit::{
    bundle,
    cdn::Cdn,
    env::Variable,
    game_api::GameApi,
    snapshot::{Snapshot, GLOBAL_BUNDLES, GLOBAL_HASH, JP_BUNDLES},
};
use std::collections::BTreeMap;

pub(in crate::tests) const IDENTITY: AppIdentity = AppIdentity {
    name: "fixture-updater",
    version: "7.8.9",
};
/// The `Authorization` header of each scope.
pub(in crate::tests) const API: &str = "Bearer api-fixture";
pub(in crate::tests) const INTERNAL: &str = "Bearer internal-fixture";
pub(in crate::tests) const BASIC: &str = "Basic dXNlcm5hbWU6Y2RuLWZpeHR1cmU=";

pub(in crate::tests) struct Upstream {
    pub(in crate::tests) api: GameApi,
    pub(in crate::tests) cdn: Cdn,
    /// What the Game API reports until a test changes it.
    pub(in crate::tests) snapshot: Snapshot,
    /// Downloads the catalog only, without a refresh.
    pub(in crate::tests) config: Config,
    variables: Vec<Variable>,
}
impl Upstream {
    /// JP has a CDN with Basic credentials, the other regions an anonymous one in the Global layout.
    pub(in crate::tests) async fn start(region: Region) -> Self {
        Self::serve(region, false).await
    }
    /// The same behind a proxy that serves several regions.
    pub(in crate::tests) async fn start_regional(region: Region) -> Self {
        Self::serve(region, true).await
    }
    async fn serve(region: Region, regional_routes: bool) -> Self {
        let mut variables = Vec::new();
        let (cdn, snapshot, mut config) = if region == Region::Jp {
            jp(&mut variables).await
        } else {
            let cdn = Cdn::start(GLOBAL_BUNDLES).await;
            let snapshot = Snapshot::global(region.name(), cdn.root());
            let config = global_config(region, cdn.root());
            (cdn, snapshot, config)
        };
        let api = if regional_routes {
            GameApi::start_regional(snapshot.clone()).await
        } else {
            GameApi::start(snapshot.clone()).await
        };
        let token = Variable::new("INTERNAL", "internal-fixture");
        config.regional_routes = regional_routes;
        config.game_api_root = api.root().into();
        config.internal_token_env = token.name().into();
        variables.push(token);
        Self {
            api,
            cdn,
            snapshot,
            config,
            variables,
        }
    }

    /// Sets a variable for as long as the servers live and returns its name.
    pub(in crate::tests) fn secret(&mut self, purpose: &str, value: &str) -> String {
        let variable = Variable::new(purpose, value);
        let name = variable.name().to_owned();
        self.variables.push(variable);
        name
    }

    pub(in crate::tests) fn enable_refresh(&mut self) {
        self.config.refresh_token_env = Some(self.secret("REFRESH", "api-fixture"));
    }

    /// Downloads the resources one by one, see [`assets`].
    pub(in crate::tests) fn enable_assets(&mut self, decrypt: bool) -> &mut AssetConfig {
        let key = decrypt.then(bundle_key);
        self.config.assets = Some(assets(key.as_ref()));
        self.variables.extend(key.into_iter().flatten());
        self.config.assets.as_mut().unwrap()
    }

    /// Serves the catalog of the snapshot, for Global with the hash that the Game API reports.
    pub(in crate::tests) fn put_catalog(&self, bytes: Vec<u8>) {
        if self.config.region == Region::Jp {
            self.cdn.put("catalog_main.bin", bytes);
        } else {
            self.cdn.put("catalog_1.0.0.104.bin", bytes);
            self.cdn
                .put("catalog_1.0.0.104.hash", format!("{GLOBAL_HASH}\n"));
        }
    }

    /// A client for the servers, which only the constructor without validation accepts.
    pub(in crate::tests) fn client(&self) -> CatalogClient {
        CatalogClient::build(self.config.clone(), IDENTITY).unwrap()
    }

    /// The last segment of each requested route of the Game API: `system` or `snapshot`.
    pub(in crate::tests) fn api_calls(&self) -> Vec<String> {
        let requests = self.api.requests();
        let names = requests.iter().map(|request| request.path.rsplit('/'));
        names.map(|mut path| path.next().unwrap().into()).collect()
    }

    /// How often a file was requested from the CDN.
    pub(in crate::tests) fn downloads(&self, name: &str) -> usize {
        let requested = self.cdn.requested();
        requested.iter().filter(|path| *path == name).count()
    }

    /// Every request carries the credentials of its own scope and no others.
    pub(in crate::tests) fn check_scopes(&self) {
        for request in self.api.requests() {
            let system = request.path.ends_with("/system");
            let token = if system { API } else { INTERNAL };
            assert_eq!(request.header("authorization"), Some(token));
        }
        let basic = (self.config.region == Region::Jp).then_some(BASIC);
        for request in self.cdn.requests() {
            assert_eq!(request.header("authorization"), basic);
        }
    }
}

async fn jp(variables: &mut Vec<Variable>) -> (Cdn, Snapshot, Config) {
    let cdn = Cdn::start(JP_BUNDLES).await;
    let user = Variable::new("CDN_USER", "username");
    let password = Variable::new("CDN_PASSWORD", "cdn-fixture");
    let mut snapshot = Snapshot::jp(cdn.root());
    snapshot.credential_ref = password.name().into();
    let auth = CdnAuth {
        authorization: CdnAuthorization::Basic,
        username_env: user.name().into(),
        credential_env: password.name().into(),
    };
    let mut config = config();
    config.cdn_roots = BTreeMap::from([(cdn.root().into(), auth)]);
    variables.extend([user, password]);
    (cdn, snapshot, config)
}

/// The key and the nonce seed of the encrypted bundles of the testkit.
pub(in crate::tests) fn bundle_key() -> [Variable; 2] {
    [
        Variable::new("BUNDLE_KEY", bundle::KEY_HEX),
        Variable::new("BUNDLE_SEED", bundle::NONCE_SEED_HEX),
    ]
}

/// One worker and small limits; bundles are decrypted if there is a key.
pub(in crate::tests) fn assets(key: Option<&[Variable; 2]>) -> AssetConfig {
    AssetConfig {
        selection: Default::default(),
        concurrency: 1,
        cache_directory: None,
        max_file_bytes: 1024 * 1024,
        max_total_bytes: 4 * 1024 * 1024,
        decrypt: key.map(|[key, seed]| DecryptConfig {
            key_hex_env: key.name().into(),
            nonce_seed_hex_env: seed.name().into(),
        }),
    }
}
