//! From the command line to the crates: which command runs, with which document and log, what it prints and
//! how the program ends.
mod args;
mod download;
mod export;
mod inspect;
mod interrupt;
mod publish;
mod publish_document;
mod verify;

pub use publish_document::PublishDocument;

use crate::{config_source, IDENTITY};
use args::{Command, USAGE};
use serde::Serialize;
use sirius_asset_config::Document;
use sirius_asset_core::{log, Error};
use std::process::ExitCode;

/// Runs the command that `arguments`, without the name of the program, stand for. Its result goes to
/// standard output and the reason of a failure to standard error. An interrupted command ends with 130,
/// every other failure with 1.
pub async fn run(arguments: &[String]) -> ExitCode {
    let command = Command::parse(arguments);
    // The download configuration (local or SIRIUS_ASSET_CONFIG_URI) is read exactly once, so
    // logging and the command decode the same snapshot. It stays empty for all other commands.
    let mut download = String::new();
    if matches!(command, Command::Download(_)) {
        download = match config_source::read_download_config().await {
            Ok(text) => text,
            Err(error) => return refused(&error),
        };
    }
    let _logging = match logging(&command, &download).and_then(|config| config.init()) {
        Ok(guard) => guard,
        Err(error) => return refused(&error),
    };
    match execute(command, &download).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(
                target: log::ROOT,
                error_code = error.code(),
                "Sirius asset command failed"
            );
            eprintln!("{error}");
            ExitCode::from(if matches!(error, Error::Cancelled) {
                130
            } else {
                1
            })
        }
    }
}

/// The program cannot even log, so only the terminal gets the reason.
fn refused(error: &dyn std::error::Error) -> ExitCode {
    eprintln!("{error}");
    ExitCode::FAILURE
}

/// The log is a part of the document of a command. Commands without a document get the default.
fn logging(
    command: &Command,
    download: &str,
) -> Result<sirius_asset_logging::Config, sirius_asset_logging::InvalidConfig> {
    use sirius_asset_logging::Config;
    match command {
        Command::Download(_) => Config::from_text(download, Document::Download),
        Command::Serve(path) => Config::from_file(path, Document::Service),
        Command::Export(path) => Config::from_file(path, Document::Export),
        Command::Publish(path) | Command::PlanStorage(path) => {
            Config::from_file(path, Document::Publish)
        }
        _ => Ok(Config::default()),
    }
}

async fn execute(command: Command, download: &str) -> Result<(), Error> {
    match command {
        Command::Version => {
            println!("{} {}", IDENTITY.name, IDENTITY.version);
            Ok(())
        }
        Command::Help => {
            println!("{USAGE}\ncheck: offline config/secrets validation\nprobe: refresh/read Game API snapshot without CDN requests\nno arguments: execute configured downloads");
            Ok(())
        }
        Command::Unknown => {
            eprintln!("{USAGE}");
            Err(Error::Config)
        }
        Command::Download(action) => download::run(action, download).await,
        Command::Serve(path) => sirius_asset_http::run_file(&path, IDENTITY).await,
        Command::Export(path) => export::run(&path).await,
        Command::Publish(path) => publish::run(&path).await,
        Command::PlanStorage(path) => publish::plan(&path),
        Command::Verify(directory) => verify::download(&directory).await,
        Command::VerifyExport { directory, region } => verify::export(&directory, &region).await,
        Command::InspectCatalog(file) => inspect::catalog(&file),
        Command::InspectKeys(file) => inspect::keys(&file),
    }
}

/// Prints the result of a command as JSON. `failure` is the error if it cannot be written as such.
fn print(result: &impl Serialize, failure: Error) -> Result<(), Error> {
    println!(
        "{}",
        sonic_rs::to_string_pretty(result).map_err(|_| failure)?
    );
    Ok(())
}
