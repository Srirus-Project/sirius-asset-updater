//! The program. Its commands are in the library of this package, so that tests can reach them.

/// The allocator of musl has one lock for all threads, which costs an export most of its time.
/// docs/DEPLOYMENT_CHECKS.md has the measurement and the settings of the image.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    sirius_asset_updater::cli::run(&arguments).await
}
