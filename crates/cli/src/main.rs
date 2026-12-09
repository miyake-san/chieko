//! Binário `chieko`. Toda a lógica está em `chieko_cli` (lib), para ser testável.

use std::process::ExitCode;

use chieko_cli::{Cli, run};
use chieko_core::ChiekoConfig;
use clap::Parser;

fn main() -> ExitCode {
    // clap sai com código 2 em erro de uso (CLI-4/CLI-6) e imprime `--help`/`--version`.
    let cli = Cli::parse();
    let result = ChiekoConfig::from_env()
        .map_err(chieko_cli::CliError::from)
        .and_then(|config| {
            run(
                &cli,
                &config,
                &mut std::io::stdout().lock(),
                chrono::Utc::now(),
            )
        });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}"); // erros em stderr, saída ≠ 0 (CLI-3)
            ExitCode::FAILURE
        }
    }
}
