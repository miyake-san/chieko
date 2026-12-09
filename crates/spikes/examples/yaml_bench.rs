//! Tempo de parse por backend: frontmatter típico e um frontmatter grande (2000 sources).
//! Uso: `CARGO_TARGET_DIR=target-spikes cargo run -q --release -p chieko-spikes --example yaml_bench`
#![allow(clippy::print_stdout)]

use std::fmt::Write as _;

use chieko_spikes::yaml::time_micros;

fn main() {
    let typical = "created_at: '2025-01-01T00:00:00+00:00'\nid: 550e8400-e29b-41d4-a716-446655440000\nsources:\n- title: A\n  url: http://a.example/x\nsummary: Resumo\ntags:\n- rust\n- mcp\ntitle: Hello\nupdated_at: '2025-01-01T00:00:00+00:00'\n";
    let mut large = String::from("sources:\n");
    for i in 0..2000 {
        let _ = write!(
            large,
            "- id: 550e8400-e29b-41d4-a716-{i:012}\n  source_type: web\n  title: 'Fonte número {i}'\n  url: https://example.com/a/{i}?q=1\n  accessed_at: '2025-01-01T00:00:00+00:00'\n"
        );
    }
    println!("| entrada | bytes | parser | melhor de N (µs) |");
    println!("|---|---|---|---|");
    for (name, src, reps) in [
        ("típico", typical.to_owned(), 2000),
        ("2000 sources", large, 50),
    ] {
        for (backend, micros) in time_micros(&src, reps) {
            println!("| {name} | {} | {} | {micros} |", src.len(), backend.name());
        }
    }
}
