//! Escreve `{nome: {original, rendered}}` (o que o emissor do `kit-frontmatter` produz) para o
//! oráculo Python reler. Uso:
//! `CARGO_TARGET_DIR=target-spikes cargo run -q -p chieko-spikes --example yaml_emit_dump -- <saida.json>`
#![allow(clippy::print_stdout)]

use chieko_spikes::emit_check::{corpus, render_doc};
use serde_json::{Map, Value, json};

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        println!("uso: yaml_emit_dump <saida.json>");
        return;
    };
    let mut out = Map::new();
    for (name, meta) in corpus() {
        let (rendered, _) = render_doc(&meta);
        out.insert(
            name,
            json!({"original": Value::Object(meta), "rendered": rendered}),
        );
    }
    let text = serde_json::to_string(&Value::Object(out)).unwrap_or_default();
    match std::fs::write(&path, text) {
        Ok(()) => println!("escrito {path}"),
        Err(e) => println!("falha ao escrever {path}: {e}"),
    }
}
