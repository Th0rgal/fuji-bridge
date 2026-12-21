use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use fuji_daemon::Config;
use fuji_daemon::server::{FujiDaemon, RpcRequest};

#[derive(Parser)]
#[command(name = "fuji-bridged", about = "Fuji Bridge v2 local NixOS/Linux daemon")]
struct Args {
    #[arg(long)]
    socket: Option<PathBuf>,
    #[arg(long)]
    photos_dir: Option<PathBuf>,
    #[arg(long)]
    self_test: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "fuji_daemon=info".into()),
        )
        .init();

    let args = Args::parse();
    let mut cfg = Config::default();
    if let Some(s) = args.socket {
        cfg.socket_path = s;
    }
    if let Some(p) = args.photos_dir {
        cfg.photos_dir = p;
    }

    let daemon = Arc::new(FujiDaemon::new(cfg));
    if args.self_test {
        let resp = daemon
            .dispatch(RpcRequest {
                id: serde_json::json!(1),
                method: "ping".into(),
                params: serde_json::Value::Null,
            })
            .await;
        if resp.error.is_some() {
            eprintln!("fuji-bridged self-test failed: {:?}", resp.error);
            std::process::exit(1);
        }
        println!("fuji-bridged self-test ok");
        return Ok(());
    }

    daemon.start_background_tasks();
    daemon.run_unix_server().await?;
    Ok(())
}
