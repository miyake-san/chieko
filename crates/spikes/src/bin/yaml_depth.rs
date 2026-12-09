//! Parseia um YAML aninhado a `depth` níveis com um backend e diz o que aconteceu. Roda em
//! subprocesso porque estouro de pilha ABORTA o processo (não dá para capturar em Rust).
//! Uso: `yaml_depth <yaml_ng|norway|saphyr> <flow|block|alias> <depth>`
#![allow(clippy::print_stdout)]

use chieko_spikes::yaml::Backend;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(backend), Some(kind), Some(depth)) = (
        args.get(1),
        args.get(2),
        args.get(3).and_then(|d| d.parse::<usize>().ok()),
    ) else {
        println!("uso: yaml_depth <backend> <flow|block> <depth>");
        return;
    };
    let backend = match backend.as_str() {
        "yaml_ng" => Backend::YamlNg,
        "norway" => Backend::Norway,
        _ => Backend::Saphyr,
    };
    let src = match kind.as_str() {
        "flow" => format!("a: {}{}\n", "[".repeat(depth), "]".repeat(depth)),
        _ => {
            let mut s = String::new();
            for level in 0..depth {
                s.push_str(&" ".repeat(level));
                s.push_str("k:\n");
            }
            s.push_str(&" ".repeat(depth));
            s.push_str("v\n");
            s
        }
    };
    let result = backend.parse(&src);
    match result.get("$error") {
        Some(e) => println!("error: {e}"),
        None => println!("ok"),
    }
}
