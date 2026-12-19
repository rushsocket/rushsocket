#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

use anyhow::Context;
use clap::Parser;
use tracing::info;
use tracing_subscriber::EnvFilter;

use rushsocket::config::Config;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Path to config file
    #[arg(short, long)]
    config: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = match Cli::parse().config {
        Some(path) => {
            Config::load(&path).with_context(|| format!("Could not load config file '{path}'"))?
        }
        None => Config::default(),
    };

    let filter = if config.debug {
        EnvFilter::new("rushsocket=debug,tower_http=debug")
    } else {
        EnvFilter::new("rushsocket=info")
    };

    tracing_subscriber::fmt().with_env_filter(filter).init();

    info!(
        "Starting rushsocket v{} on {}:{}",
        env!("CARGO_PKG_VERSION"),
        config.host,
        config.port
    );

    for app in &config.apps {
        info!("App registered: id={}, key={}", app.id, app.key);
    }

    rushsocket::server::run(config).await
}
