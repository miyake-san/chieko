//! Binário `chieko-web`.
//!
//! Segurança (WEB-1): escuta em `127.0.0.1:8080` por padrão. Para outro endereço é **obrigatório**
//! definir `CHIEKO_WEB_TOKEN` (falha fechada: sem token, o processo recusa iniciar).

use std::{net::IpAddr, process::ExitCode, sync::Arc};

use chieko_core::ChiekoConfig;
use chieko_store::Vault;
use chieko_web::{AppState, router};

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("{err}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let env = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    let host: IpAddr = env("CHIEKO_WEB_HOST")
        .as_deref()
        .unwrap_or("127.0.0.1")
        .parse()?;
    let port: u16 = env("CHIEKO_WEB_PORT")
        .as_deref()
        .unwrap_or("8080")
        .parse()?;
    let token = env("CHIEKO_WEB_TOKEN");

    if !host.is_loopback() && token.is_none() {
        return Err(format!(
            "recusando escutar em {host} sem autenticação: defina CHIEKO_WEB_TOKEN (WEB-1)"
        )
        .into());
    }

    let config = ChiekoConfig::from_env()?;
    config.ensure_dirs()?;
    let vault = Vault::open(&config.vault_path, &config.db_path)?;
    let app = router(AppState::new(Arc::new(vault), token));

    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    tracing::info!("chieko-web em http://{}", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
