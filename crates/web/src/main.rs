//! Binário `chieko-web`.
//!
//! Segurança (WEB-1): escuta em `127.0.0.1:8080` por padrão. Para outro endereço é **obrigatório**
//! definir `CHIEKO_WEB_TOKEN` (falha fechada: sem token, o processo recusa iniciar).
//!
//! Host/Origin (ADR-013, DNS rebinding): em loopback só `localhost`, `127.0.0.1` e `::1` são
//! aceitos como `Host`/`Origin`. `CHIEKO_WEB_ALLOWED_HOSTS=a.com,b.com` troca a lista e
//! `CHIEKO_WEB_ALLOWED_HOSTS=*` desliga a checagem. Fora de loopback a checagem fica desligada
//! por padrão (o token é a fronteira) e só liga com uma lista explícita.

use std::{net::IpAddr, process::ExitCode, sync::Arc};

use chieko_core::ChiekoConfig;
use chieko_knowledge_graph::GraphStore;
use chieko_store::Vault;
use chieko_web::{AppState, HostGuard, router, validate_bind};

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

    validate_bind(host, token.as_deref())?;
    let host_guard = HostGuard::from_config(env("CHIEKO_WEB_ALLOWED_HOSTS").as_deref(), host);

    let config = ChiekoConfig::from_env()?;
    config.ensure_dirs()?;
    let vault = Vault::open(&config.vault_path, &config.db_path)?;
    // ADR-003 Alternativa A: o grafo vive no mesmo `chieko.db` do vault (rotas `/api/v1/graph/*`).
    let graph_store = GraphStore::open(&config.db_path)?;
    let app = router(
        AppState::new(Arc::new(vault), token)
            .with_host_guard(host_guard.clone())
            .with_graph_store(Arc::new(graph_store)),
    );

    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    tracing::info!(
        "chieko-web em http://{} (validação de Host/Origin: {})",
        listener.local_addr()?,
        if host_guard.is_some() {
            "ligada"
        } else {
            "desligada"
        }
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
