//! The program. Its commands are in the library of this package, so that tests can reach them.
#[tokio::main]
async fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    sirius_asset_updater::cli::run(&arguments).await
}
