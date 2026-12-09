//! Spike 0.6 (ADR-011): fatos medidos que o relatório cita. Se um parser mudar de comportamento,
//! estes testes quebram e o relatório precisa ser revisto.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use chieko_spikes::emit_check::{corpus, render_doc};
use chieko_spikes::yaml::{Backend, Row, Verdict, run_matrix};
use serde_json::Value;

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn matrix() -> Vec<Row> {
    run_matrix(&data_dir()).unwrap()
}

fn row<'a>(rows: &'a [Row], case: &str) -> &'a Row {
    rows.iter().find(|r| r.case == case).unwrap()
}

#[test]
fn realistic_frontmatter_reads_the_same_in_all_three_parsers_and_in_pyyaml() {
    let rows = matrix();
    for case in [
        "basic_python_dump",
        "quoted_dates",
        "uuid_unquoted",
        "tags_scalar",
        "tags_flow_list",
        "tags_block_list",
        "tags_comma_string",
        "tags_empty",
        "unicode",
        "multiline_block",
        "multiline_flow_scalars",
        "empty_values",
        "anchors_python_dump",
        "inline_comments",
        "sources_extended",
        "string_edge",
        "null_forms",
        "special_floats",
        "wikilink_unquoted",
        "top_level_list",
        "empty_block",
    ] {
        for (i, backend) in Backend::ALL.iter().enumerate() {
            let (value, vs_py, _) = &row(&rows, case).cells[i];
            assert_eq!(
                *vs_py,
                Verdict::Same,
                "{case} em {}: {value}",
                backend.name()
            );
        }
    }
}

#[test]
fn unquoted_dates_stay_text_in_every_parser_while_pyyaml_makes_them_dates() {
    let rows = matrix();
    for case in [
        "unquoted_date",
        "unquoted_datetime",
        "unquoted_datetime_micro_space",
    ] {
        let r = row(&rows, case);
        assert!(
            r.oracle.to_string().contains("$ts"),
            "PyYAML deveria ver data em {case}"
        );
        for (i, backend) in Backend::ALL.iter().enumerate() {
            assert_eq!(
                r.cells[i].1,
                Verdict::DateAsText,
                "{case} em {}",
                backend.name()
            );
            assert_eq!(
                r.cells[i].2,
                Verdict::Same,
                "{case} em {} vs 1.2",
                backend.name()
            );
        }
    }
}

#[test]
fn yaml_11_words_are_strings_in_every_rust_parser_but_booleans_in_pyyaml() {
    let rows = matrix();
    let r = row(&rows, "bools_11");
    assert_eq!(r.oracle["a"], Value::Bool(true), "PyYAML: yes → True");
    for (i, backend) in Backend::ALL.iter().enumerate() {
        assert_eq!(r.cells[i].0["a"], "yes", "{}", backend.name());
        assert_eq!(r.cells[i].0["f"], "n", "{}", backend.name());
        assert_eq!(r.cells[i].2, Verdict::Same, "{} vs 1.2", backend.name());
    }
}

#[test]
fn number_forms_split_the_parsers() {
    let rows = matrix();
    let r = row(&rows, "number_forms_11_vs_12");
    // serde_yaml_ng e serde_norway: `0755`/`010` ficam texto (não corrompem), mas `0b101` vira 5.
    for i in [0, 1] {
        assert_eq!(r.cells[i].0["a"], "0755");
        assert_eq!(r.cells[i].0["m"], "010");
        assert_eq!(r.cells[i].0["l"], 5);
        assert_eq!(r.cells[i].2, Verdict::Diff, "diverge do core schema 1.2");
    }
    // saphyr segue o core schema 1.2 à risca: `0755` → 755 (perde o zero), `0b101` → texto.
    assert_eq!(r.cells[2].0["a"], 755);
    assert_eq!(r.cells[2].0["l"], "0b101");
    assert_eq!(r.cells[2].2, Verdict::Same);
    // PyYAML (1.1): octal, sexagesimal, `1_000`, binário.
    assert_eq!(r.oracle["a"], 493);
    assert_eq!(r.oracle["e"], 90);
    assert_eq!(r.oracle["d"], 1000);
}

#[test]
fn integers_beyond_u64_break_serde_backends_but_not_saphyr() {
    let rows = matrix();
    let r = row(&rows, "big_numbers");
    for i in [0, 1] {
        assert!(r.cells[i].0.get("$error").is_some(), "serde_* rejeita u128");
    }
    assert!(
        r.cells[2].0.get("$error").is_none(),
        "saphyr lê (como float, com perda)"
    );
    assert_eq!(r.oracle["b"]["$bigint"], "18446744073709551616");
}

#[test]
fn duplicate_keys_and_alias_bombs_are_errors_everywhere() {
    let rows = matrix();
    for case in ["dup_keys", "alias_bomb_6_levels"] {
        for (i, backend) in Backend::ALL.iter().enumerate() {
            assert!(
                row(&rows, case).cells[i].0.get("$error").is_some(),
                "{case} em {}",
                backend.name()
            );
        }
    }
    // PyYAML: a última chave vence e a bomba é aceita (objetos compartilhados).
    assert_eq!(row(&rows, "dup_keys").oracle["a"], 2);
    assert_eq!(row(&rows, "alias_bomb_6_levels").oracle["$leaves"], 597_870);
}

#[test]
fn merge_keys_are_not_applied_by_any_rust_parser() {
    let rows = matrix();
    let r = row(&rows, "merge_key");
    assert_eq!(r.oracle["other"]["x"], 1, "PyYAML aplica `<<`");
    for (i, backend) in Backend::ALL.iter().enumerate() {
        assert!(
            r.cells[i].0["other"].get("<<").is_some(),
            "{} deixa `<<` como chave comum (1.2)",
            backend.name()
        );
    }
}

#[test]
fn saphyr_mishandles_a_quoted_scalar_under_an_int_tag() {
    let rows = matrix();
    let r = row(&rows, "explicit_tags");
    assert_eq!(r.cells[0].0["b"], 7);
    assert_eq!(r.cells[1].0["b"], 7);
    assert_eq!(r.cells[2].0["b"], "7");
}

/// Achado medido: `kit-frontmatter` emite `\u{2028}` em chaves (`key_074`) e `\u{7f}` sem escape
/// em strings (`*_075`); `saphyr` aceita 100% do corpus, enquanto `serde_yaml_ng` e `serde_norway`
/// rejeitam exatamente esses 4 casos (8 falhas).
#[test]
fn the_emitter_output_round_trips_in_saphyr_and_exposes_ctrl_char_gap_in_serde() {
    let mut serde_failures = Vec::new();
    let mut saphyr_failures = Vec::new();
    for (name, meta) in corpus() {
        let (_, yaml) = render_doc(&meta);
        let expected = Value::Object(meta);
        for backend in Backend::ALL {
            let got = backend.parse(&yaml);
            if got != expected {
                let entry = format!("{name} [{}]: {yaml:?} → {got}", backend.name());
                match backend {
                    Backend::Saphyr => saphyr_failures.push(entry),
                    Backend::YamlNg | Backend::Norway => serde_failures.push(entry),
                }
            }
        }
    }
    assert!(
        saphyr_failures.is_empty(),
        "saphyr deveria aceitar todo o corpus: {saphyr_failures:?}"
    );
    assert_eq!(
        serde_failures.len(),
        8,
        "esperadas exatamente 8 falhas (4 casos × 2 backends serde): {serde_failures:?}"
    );
    for msg in &serde_failures {
        assert!(
            msg.contains("074") || msg.contains("075"),
            "falha inesperada fora de \\u{{2028}}/\\u{{7f}}: {msg}"
        );
    }
}

fn depth_outcome(backend: &str, kind: &str, depth: usize) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_yaml_depth"))
        .args([backend, kind, &depth.to_string()])
        .output()
        .unwrap();
    if out.status.success() {
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .chars()
            .take(60)
            .collect()
    } else {
        format!("CRASH ({})", out.status)
    }
}

#[test]
fn deep_nesting_is_survivable_at_realistic_depths() {
    for backend in ["yaml_ng", "norway", "saphyr"] {
        for kind in ["flow", "block"] {
            for depth in [10, 100] {
                let outcome = depth_outcome(backend, kind, depth);
                assert!(
                    outcome == "ok" || outcome.starts_with("error"),
                    "{backend} {kind} {depth}: {outcome}"
                );
            }
        }
    }
}

/// Medição (não afirmação): escreve `target-spikes/yaml-depth.md` com o que cada parser faz em
/// profundidades absurdas. Estouro de pilha derruba o processo; aqui só registramos.
#[test]
fn record_extreme_nesting_outcomes() {
    let mut table =
        String::from("| parser | forma | profundidade | resultado |\n|---|---|---|---|\n");
    for backend in ["yaml_ng", "norway", "saphyr"] {
        // Em bloco a entrada cresce com o quadrado da profundidade (indentação): 10k níveis ≈ 50 MB.
        for (kind, depths) in [
            ("flow", [1_000, 10_000, 100_000]),
            ("block", [1_000, 3_000, 10_000]),
        ] {
            for depth in depths {
                let outcome = depth_outcome(backend, kind, depth);
                table.push_str(&format!("| {backend} | {kind} | {depth} | {outcome} |\n"));
            }
        }
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target-spikes");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("yaml-depth.md"), table).unwrap();
}
