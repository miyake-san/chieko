//! Imprime a matriz do spike YAML em Markdown (stdout). Uso:
//! `CARGO_TARGET_DIR=target-spikes cargo run -q -p chieko-spikes --example yaml_matrix`
#![allow(clippy::print_stdout)]

use std::path::Path;

use chieko_spikes::yaml::{self, Backend};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
    let rows = match yaml::run_matrix(&dir) {
        Ok(rows) => rows,
        Err(e) => {
            println!("erro: {e}");
            return;
        }
    };
    println!("{}", yaml::render_markdown(&rows));
    println!("## Placar\n");
    println!("| parser | = PyYAML (inclui data→texto) | ≠ PyYAML | = YAML 1.2 | ≠ YAML 1.2 |");
    println!("|---|---|---|---|---|");
    for (b, py_same, py_diff, y12_same, y12_diff) in yaml::scoreboard(&rows) {
        println!(
            "| {} | {py_same} | {py_diff} | {y12_same} | {y12_diff} |",
            b.name()
        );
    }
    println!("\n## Resultados por caso (o que cada parser devolveu)\n");
    for row in &rows {
        println!("### {}", row.case);
        println!("- PyYAML : {}", row.oracle);
        println!("- 1.2    : {}", row.expected_12);
        for (i, b) in Backend::ALL.iter().enumerate() {
            println!("- {:<13}: {}", b.name(), row.cells[i].0);
        }
    }
}
