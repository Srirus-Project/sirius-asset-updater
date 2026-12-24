//! `check`, `probe` and the download itself, which use the main configuration.
use super::{args::Action, print};
use crate::IDENTITY;
use sirius_asset_client::{CatalogClient, Config};
use sirius_asset_config::Document;
use sirius_asset_core::Error;

/// `text` is the configuration before the overrides from the environment.
pub(super) async fn run(action: Action, text: &str) -> Result<(), Error> {
    let config: Config = sirius_asset_config::from_str(text, Document::Download)?;
    let check = config.check()?;
    if action == Action::Check || !check.ready {
        print(&check, Error::Config)?;
        return if check.ready {
            Ok(())
        } else {
            Err(Error::Preflight)
        };
    }
    let client = CatalogClient::new(config, IDENTITY)?;
    let work = async {
        if action == Action::Probe {
            return print(&client.probe().await?, Error::Snapshot);
        }
        println!("{}", client.fetch().await?.display());
        Ok(())
    };
    // An unfinished download leaves nothing behind, so it needs no time to stop.
    tokio::select! {
        result = work => result,
        signal = tokio::signal::ctrl_c() => {
            signal.map_err(|_| Error::Io)?;
            Err(Error::Cancelled)
        }
    }
}
