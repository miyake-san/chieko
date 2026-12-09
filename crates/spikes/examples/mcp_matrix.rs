//! Roda a matriz do spike 0.5 contra `kit_server` e `rmcp_server` e imprime Markdown.
//! Uso: `CARGO_TARGET_DIR=target-spikes cargo run -q -p chieko-spikes --example mcp_matrix`
//! (os binários `kit_server`/`rmcp_server` precisam estar compilados: `cargo build -p chieko-spikes`).
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::time::Duration;

use chieko_spikes::mcp::{run_scenario, scenarios};

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from)
}

#[tokio::main]
async fn main() {
    let dir = target_dir().join("debug");
    let kit = dir.join("kit_server");
    let rmcp = dir.join("rmcp_server");
    println!("| cenário | o que | kit-mcp | rmcp 3.13 |");
    println!("|---|---|---|---|");
    for scenario in scenarios() {
        let mut cells = Vec::new();
        for binary in [&kit, &rmcp] {
            match run_scenario(binary, &scenario, Duration::from_secs(3)).await {
                Ok(outcome) => {
                    let replies: Vec<String> = outcome
                        .replies
                        .iter()
                        .map(|r| r.brief().replace('|', "\\|"))
                        .collect();
                    let eof = if outcome.exited_on_eof {
                        ""
                    } else {
                        " ⚠ não saiu no EOF"
                    };
                    cells.push(format!("{}{eof}", replies.join(" ⏵ ")));
                }
                Err(e) => cells.push(format!("falha ao subir: {e}")),
            }
        }
        println!(
            "| {} | {} | {} | {} |",
            scenario.id, scenario.what, cells[0], cells[1]
        );
    }
}
