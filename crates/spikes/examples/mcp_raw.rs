//! Imprime as respostas cruas (JSON) do cenário L4 (initialize 2025-11-25 → tools/list → tools/call)
//! de `kit_server` e `rmcp_server`, para comparar `tools/list` campo a campo.
//! Uso: `CARGO_TARGET_DIR=target-spikes cargo run -q -p chieko-spikes --example mcp_raw`
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::time::Duration;

use chieko_spikes::mcp::{Reply, run_scenario, scenarios};

#[tokio::main]
async fn main() {
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    let Some(scenario) = scenarios().into_iter().find(|s| s.id == "L4") else {
        return;
    };
    for name in ["kit_server", "rmcp_server"] {
        println!("## {name}");
        match run_scenario(
            &target.join("debug").join(name),
            &scenario,
            Duration::from_secs(3),
        )
        .await
        {
            Ok(outcome) => {
                for reply in outcome.replies {
                    match reply {
                        Reply::Json(v) => println!("{v}"),
                        other => println!("{}", other.brief()),
                    }
                }
            }
            Err(e) => println!("falha: {e}"),
        }
    }
}
