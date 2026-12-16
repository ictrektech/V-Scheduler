mod agent;
mod bootstrap;
mod cluster_runtime;
mod contract;
mod controller;
mod gpu;
mod identity;
mod keepalived_runtime;
mod inference_runtime;
mod image_hub_runtime;
mod image_hub_client;
mod pgv_handoff;
mod provider_adapter;
mod local;
mod managed_nodes;
mod model;
mod modelhub;
mod modelinfer;
mod node_backend;
mod router;
mod statistics;
mod voice;
mod vos;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Mode,
}
#[derive(Subcommand)]
enum Mode {
    PreparePgv,
    #[command(hide = true)]
    Keepalived,
    #[command(hide = true)]
    KeepalivedCheck { kind: String },
    #[command(hide = true)]
    KeepalivedNotify { state: String, file: String },
    #[command(hide = true)]
    BedrockProvider,
    #[command(hide = true)]
    PrepareImageCatalogConfig { input: PathBuf, output: PathBuf },
    SyncProviderCatalog {
        snapshot: PathBuf,
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
    Controller {
        #[arg(long)]
        config: PathBuf,
        #[arg(long, env = "SCHEDULER_DATABASE_URL")]
        database_url: Option<String>,
        #[arg(long, default_value = "127.0.0.1:38120")]
        listen: String,
        #[arg(long)]
        ui_dir: Option<PathBuf>,
    },
    #[command(alias = "node-backend")]
    ModelHub {
        #[arg(long, default_value = "0.0.0.0:6005")]
        listen: String,
    },
    #[command(hide = true)]
    PeerAgent {
        #[arg(long)]
        directory: PathBuf,
    },
    ImportPeer {
        #[arg(long)]
        config: PathBuf,
    },
    Agent {
        #[arg(long)]
        config: PathBuf,
    },
}
async fn shutdown_signal() -> std::io::Result<()> {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = terminate.recv() => Ok(()),
    }
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Mode::Keepalived => keepalived_runtime::start(),
        Mode::KeepalivedCheck { kind } => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(keepalived_runtime::check(&kind)),
        Mode::KeepalivedNotify { state, file } => keepalived_runtime::notify(&state, &file),
        command => run(command),
    }
}

#[tokio::main]
async fn run(command: Mode) -> anyhow::Result<()> {
    match command {
        Mode::Keepalived | Mode::KeepalivedCheck { .. } | Mode::KeepalivedNotify { .. } => unreachable!(),
        Mode::BedrockProvider => router::run_bedrock_provider().await,
        Mode::PrepareImageCatalogConfig { input, output } => controller::prepare_image_catalog_config(&input, &output),
        Mode::PreparePgv => pgv_handoff::run(),
        Mode::SyncProviderCatalog { snapshot, root } => router::sync_snapshot(&root, &snapshot),
        Mode::Controller {
            config,
            database_url,
            listen,
            ui_dir,
        } => {
            agent::peers::supervise(&config);
            let shutdown = shutdown_signal();
            tokio::pin!(shutdown);
            let model_hub =
                if std::env::var("SCHEDULER_EMBEDDED_MODEL_HUB").as_deref() == Ok("true") {
                    let listen =
                        std::env::var("MODEL_HUB_LISTEN").unwrap_or_else(|_| "0.0.0.0:6005".into());
                    Some(modelhub::start(listen).await?)
                } else {
                    None
                };
            let gateway = router::start(bootstrap::waiting(None), ui_dir.clone()).await?;
            let _node_backend_control = node_backend::start_controller_control().await?;
            let _model_hub_compat = router::start_model_hub_compat().await?;
            let managed = database_url.is_none();
            let mut url = if managed {
                bootstrap::database(&config)
            } else {
                Ok(database_url)
            };
            let has_config = config.try_exists();
            if managed && !matches!((&url, &has_config), (Ok(Some(_)), Ok(true))) {
                let can_setup = match (&url, has_config) {
                    (Ok(Some(url)), Ok(_)) => bootstrap::pending_matches(&config, url),
                    (Ok(None), Ok(has_config)) => !has_config || bootstrap::pending_url(&config).is_some(),
                    _ => false,
                };
                if !can_setup {
                    if let Some(gateway) = gateway.as_ref() {
                        gateway.set_controller(
                            bootstrap::waiting(Some("SCHEDULER_DATABASE_RECOVERY_REQUIRED")),
                            false,
                        );
                    }
                    eprintln!("Scheduler initialization: SCHEDULER_DATABASE_RECOVERY_REQUIRED");
                    shutdown.as_mut().await?;
                    return Ok(());
                }
                tokio::select! {
                    result = bootstrap::wait(config.clone(), &listen, ui_dir.clone(), gateway.as_ref()) => result?,
                    _ = &mut shutdown => return Ok(()),
                }
                url = bootstrap::database(&config);
            }
            let url = url?.ok_or_else(|| anyhow::anyhow!("database setup incomplete"))?;
            let node_manager = managed_nodes::start(&url);
            let inference = inference_runtime::start(&url);
            let cluster = cluster_runtime::start(&url);
            let image_hub = image_hub_runtime::start();
            let mut previous_failure = None;
            let result = loop {
                let result = tokio::select! {
                    result=controller::serve(config.clone(),url.clone(),listen.clone(),ui_dir.clone(),gateway.as_ref(),managed)=>result,
                    _=&mut shutdown=>break Ok(()),
                };
                if result.is_ok() || gateway.as_ref().is_none_or(router::Runtime::is_ready) {
                    break result;
                }
                let error = result.unwrap_err();
                let credentials_failed = bootstrap::database_credentials_failed(&error);
                let failure = if credentials_failed {
                    Some("SCHEDULER_DATABASE_RECOVERY_REQUIRED")
                } else {
                    None
                };
                if managed && credentials_failed && bootstrap::pending_matches(&config, &url) {
                    // Only an unfinished setup from this release can recreate its own database.
                    tokio::select! {
                        result = bootstrap::wait(config.clone(), &listen, ui_dir.clone(), gateway.as_ref()) => result?,
                        _ = &mut shutdown => break Ok(()),
                    }
                    if let Some(gateway) = gateway.as_ref() {
                        gateway.set_controller(bootstrap::waiting(None), false);
                    }
                    previous_failure = None;
                    continue;
                }
                if previous_failure != Some(failure) {
                    if let Some(gateway) = gateway.as_ref() {
                        gateway.set_controller(bootstrap::waiting(failure), false);
                    }
                    eprintln!(
                        "Scheduler initialization: {}; retrying database startup",
                        failure.unwrap_or("temporarily unavailable")
                    );
                    previous_failure = Some(failure);
                }
                let delay = if credentials_failed { 30 } else { 5 };
                tokio::select! {_=tokio::time::sleep(std::time::Duration::from_secs(delay))=>{},_=&mut shutdown=>break Ok(())};
            };
            if let Some(gateway) = gateway {
                gateway.abort();
            }
            if let Some(model_hub) = model_hub {
                model_hub.abort();
            }
            if let Some(node_manager) = node_manager {
                node_manager.abort();
            }
            if let Some(inference) = inference {
                inference.abort();
            }
            if let Some(image_hub) = image_hub {
                image_hub.stop().await;
            }
            if let Some(cluster) = cluster {
                cluster.abort();
            }
            result
        }
        Mode::ModelHub { listen } => {
            let _aliases = node_backend::start_ollama_aliases().await?;
            modelhub::serve(listen).await
        }
        Mode::PeerAgent { directory } => agent::peers::run(directory).await,
        Mode::ImportPeer { config } => agent::peers::import(&config, std::path::Path::new("/config/peer-agents")),
        Mode::Agent { config } => agent::run(config).await,
    }
}
