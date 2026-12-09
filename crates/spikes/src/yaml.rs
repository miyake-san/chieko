//! Spike 0.6 — três parsers YAML sobre os mesmos casos de frontmatter.
//!
//! Cada backend devolve o mesmo formato normalizado (`serde_json::Value`), com as convenções do
//! oráculo Python (`yaml_oracle.py`): float especial → `{"$float": ..}`, erro → `{"$error": ..}`,
//! raiz que não é mapa → `{"$notmap": true}`. Chaves não-string viram texto (política de
//! `kit-frontmatter/src/yaml.rs`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Instant;

use serde_json::{Map, Number, Value, json};

/// Os três candidatos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// `serde_yaml_ng` 0.10 (escolha provisória atual do `kit-frontmatter`).
    YamlNg,
    /// `serde_norway` 0.9.
    Norway,
    /// `saphyr` 0.4.
    Saphyr,
}

impl Backend {
    /// Todos, na ordem das colunas da matriz.
    pub const ALL: [Self; 3] = [Self::YamlNg, Self::Norway, Self::Saphyr];

    /// Nome curto para tabelas.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::YamlNg => "serde_yaml_ng",
            Self::Norway => "serde_norway",
            Self::Saphyr => "saphyr",
        }
    }

    /// Lê um bloco de frontmatter (sem os `---`) e devolve o valor normalizado.
    #[must_use]
    pub fn parse(self, src: &str) -> Value {
        match self {
            Self::YamlNg => yaml_ng::parse(src),
            Self::Norway => norway::parse(src),
            Self::Saphyr => saphyr_backend::parse(src),
        }
    }
}

fn float_value(f: f64) -> Value {
    if f.is_nan() {
        json!({"$float": "nan"})
    } else if f.is_infinite() {
        json!({"$float": if f > 0.0 { "inf" } else { "-inf" }})
    } else {
        Number::from_f64(f).map_or_else(|| json!({"$float": "unrepresentable"}), Value::Number)
    }
}

fn finish(root: Value) -> Value {
    match root {
        Value::Null => Value::Object(Map::new()),
        Value::Object(_) => root,
        _ => json!({"$notmap": true}),
    }
}

fn error(message: &str) -> Value {
    // Só o começo da mensagem: o suficiente para distinguir a causa, sem posições longas.
    let first_line = message.lines().next().unwrap_or(message);
    json!({"$error": first_line.chars().take(90).collect::<String>()})
}

macro_rules! serde_backend {
    ($module:ident, $krate:ident) => {
        mod $module {
            use super::{Map, Number, Value, error, finish, float_value};
            use $krate::Value as Y;

            pub(super) fn parse(src: &str) -> Value {
                match $krate::from_str::<Y>(src) {
                    Ok(raw) => finish(convert(raw)),
                    Err(e) => error(&e.to_string()),
                }
            }

            fn convert(value: Y) -> Value {
                match value {
                    Y::Null => Value::Null,
                    Y::Bool(b) => Value::Bool(b),
                    Y::Number(n) => n
                        .as_i64()
                        .map(Number::from)
                        .or_else(|| n.as_u64().map(Number::from))
                        .map_or_else(
                            || {
                                n.as_f64()
                                    .map_or_else(|| Value::String(n.to_string()), float_value)
                            },
                            Value::Number,
                        ),
                    Y::String(s) => Value::String(s),
                    Y::Sequence(items) => Value::Array(items.into_iter().map(convert).collect()),
                    Y::Mapping(map) => Value::Object(
                        map.into_iter()
                            .filter_map(|(k, v)| key_text(k).map(|k| (k, convert(v))))
                            .collect::<Map<_, _>>(),
                    ),
                    Y::Tagged(tagged) => convert(tagged.value),
                }
            }

            fn key_text(key: Y) -> Option<String> {
                match key {
                    Y::String(s) => Some(s),
                    Y::Bool(b) => Some(b.to_string()),
                    Y::Number(n) => Some(n.to_string()),
                    Y::Null => Some("null".to_owned()),
                    Y::Tagged(t) => key_text(t.value),
                    Y::Sequence(_) | Y::Mapping(_) => None,
                }
            }
        }
    };
}

serde_backend!(yaml_ng, serde_yaml_ng);
serde_backend!(norway, serde_norway);

mod saphyr_backend {
    use saphyr::{LoadableYamlNode, ScalarOwned, YamlOwned};

    use super::{Map, Number, Value, error, finish, float_value, json};

    pub(super) fn parse(src: &str) -> Value {
        match YamlOwned::load_from_str(src) {
            Ok(docs) => finish(docs.into_iter().next().map_or(Value::Null, convert)),
            Err(e) => error(&e.to_string()),
        }
    }

    fn convert(value: YamlOwned) -> Value {
        match value {
            YamlOwned::Value(scalar) => match scalar {
                ScalarOwned::Null => Value::Null,
                ScalarOwned::Boolean(b) => Value::Bool(b),
                ScalarOwned::Integer(i) => Value::Number(Number::from(i)),
                ScalarOwned::FloatingPoint(f) => float_value(f.into_inner()),
                ScalarOwned::String(s) => Value::String(s),
            },
            YamlOwned::Representation(s, _, _) => Value::String(s),
            YamlOwned::Sequence(items) => Value::Array(items.into_iter().map(convert).collect()),
            YamlOwned::Mapping(map) => Value::Object(
                map.into_iter()
                    .filter_map(|(k, v)| key_text(k).map(|k| (k, convert(v))))
                    .collect::<Map<_, _>>(),
            ),
            YamlOwned::Tagged(_, inner) => convert(*inner),
            YamlOwned::Alias(n) => json!({"$alias": n}),
            YamlOwned::BadValue => json!({"$badvalue": true}),
        }
    }

    fn key_text(key: YamlOwned) -> Option<String> {
        match key {
            YamlOwned::Value(ScalarOwned::String(s)) | YamlOwned::Representation(s, _, _) => {
                Some(s)
            }
            YamlOwned::Value(ScalarOwned::Boolean(b)) => Some(b.to_string()),
            YamlOwned::Value(ScalarOwned::Integer(i)) => Some(i.to_string()),
            YamlOwned::Value(ScalarOwned::FloatingPoint(f)) => Some(f.into_inner().to_string()),
            YamlOwned::Value(ScalarOwned::Null) => Some("null".to_owned()),
            YamlOwned::Tagged(_, inner) => key_text(*inner),
            YamlOwned::Sequence(_)
            | YamlOwned::Mapping(_)
            | YamlOwned::Alias(_)
            | YamlOwned::BadValue => None,
        }
    }
}

/// Um caso de frontmatter.
#[derive(Debug, Clone)]
pub struct Case {
    /// Nome estável.
    pub name: String,
    /// O bloco YAML (sem os `---`).
    pub src: String,
}

/// Divide `data/yaml-cases.txt` (`#### nome` separa os casos).
#[must_use]
pub fn split_cases(text: &str) -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    for line in text.split_inclusive('\n') {
        if let Some(name) = line.strip_prefix("#### ") {
            cases.push(Case {
                name: name.trim().to_owned(),
                src: String::new(),
            });
        } else if let Some(last) = cases.last_mut() {
            last.src.push_str(line);
        }
    }
    cases
}

/// Conta folhas expandidas (para a bomba de aliases, que não deve virar um JSON gigante).
#[must_use]
pub fn leaves(value: &Value) -> u64 {
    match value {
        Value::Array(items) => items.iter().map(leaves).sum(),
        Value::Object(map) => map.values().map(leaves).sum(),
        _ => 1,
    }
}

/// Resultado comparável de um caso: bombas de alias viram `{"$leaves": n}`.
#[must_use]
pub fn summarize(case: &str, value: Value) -> Value {
    if case.starts_with("alias_bomb") && value.get("$error").is_none() {
        json!({"$leaves": leaves(&value)})
    } else {
        value
    }
}

/// Como o resultado de um parser se compara a uma referência.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Igual.
    Same,
    /// Diferente.
    Diff,
    /// Sem referência para esse caso.
    NoReference,
    /// Referência é uma data/hora (`$ts`) e o parser devolveu o texto (tolerância KB-4).
    DateAsText,
}

impl Verdict {
    /// Símbolo para a tabela.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Same => "=",
            Self::Diff => "≠",
            Self::NoReference => "·",
            Self::DateAsText => "≈",
        }
    }
}

fn is_error(v: &Value) -> bool {
    v.get("$error").is_some()
}

/// Compara `got` com `reference`. Qualquer `$error` casa com qualquer `$error`.
#[must_use]
pub fn compare(reference: &Value, got: &Value) -> Verdict {
    if reference == &Value::String("$na".to_owned()) {
        return Verdict::NoReference;
    }
    if is_error(reference) && is_error(got) {
        return Verdict::Same;
    }
    if reference == got {
        return Verdict::Same;
    }
    if has_timestamp(reference) && equal_modulo_timestamps(reference, got) {
        return Verdict::DateAsText;
    }
    Verdict::Diff
}

fn has_timestamp(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.contains_key("$ts") || m.values().any(has_timestamp),
        Value::Array(a) => a.iter().any(has_timestamp),
        _ => false,
    }
}

fn equal_modulo_timestamps(reference: &Value, got: &Value) -> bool {
    match (reference, got) {
        (Value::Object(r), g) if r.contains_key("$ts") => g.is_string(),
        (Value::Object(r), Value::Object(g)) => {
            r.len() == g.len()
                && r.iter()
                    .all(|(k, rv)| g.get(k).is_some_and(|gv| equal_modulo_timestamps(rv, gv)))
        }
        (Value::Array(r), Value::Array(g)) => {
            r.len() == g.len() && r.iter().zip(g).all(|(a, b)| equal_modulo_timestamps(a, b))
        }
        (r, g) => r == g,
    }
}

/// Uma linha da matriz: caso × (resultado, vs PyYAML, vs YAML 1.2) por backend.
#[derive(Debug)]
pub struct Row {
    /// Nome do caso.
    pub case: String,
    /// Por backend, na ordem de [`Backend::ALL`]: (resultado, vs Python, vs 1.2).
    pub cells: Vec<(Value, Verdict, Verdict)>,
    /// O que o PyYAML (oráculo) entendeu.
    pub oracle: Value,
    /// O que o YAML 1.2 core schema manda.
    pub expected_12: Value,
}

/// Carrega o oráculo e a expectativa 1.2 e roda todos os backends.
///
/// # Errors
///
/// Texto descrevendo o arquivo de dados ausente ou inválido.
pub fn run_matrix(dir: &std::path::Path) -> Result<Vec<Row>, String> {
    let read =
        |file: &str| std::fs::read_to_string(dir.join(file)).map_err(|e| format!("{file}: {e}"));
    let cases = split_cases(&read("yaml-cases.txt")?);
    let oracle: BTreeMap<String, Value> =
        serde_json::from_str(&read("yaml-oracle.json")?).map_err(|e| e.to_string())?;
    let expect: BTreeMap<String, Value> =
        serde_json::from_str(&read("yaml-expect-1.2.json")?).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for case in cases {
        let oracle_value = oracle
            .get(&case.name)
            .cloned()
            .ok_or_else(|| format!("oráculo sem o caso {}", case.name))?;
        let expected = expect
            .get(&case.name)
            .cloned()
            .ok_or_else(|| format!("expectativa 1.2 sem o caso {}", case.name))?;
        let cells = Backend::ALL
            .iter()
            .map(|b| {
                let got = summarize(&case.name, b.parse(&case.src));
                let vs_py = compare(&oracle_value, &got);
                let vs_12 = compare(&expected, &got);
                (got, vs_py, vs_12)
            })
            .collect();
        rows.push(Row {
            case: case.name,
            cells,
            oracle: oracle_value,
            expected_12: expected,
        });
    }
    Ok(rows)
}

/// Placar: quantos casos cada backend acerta contra o PyYAML e contra o YAML 1.2.
#[must_use]
pub fn scoreboard(rows: &[Row]) -> Vec<(Backend, usize, usize, usize, usize)> {
    Backend::ALL
        .iter()
        .enumerate()
        .map(|(i, backend)| {
            let count = |pick: fn(&(Value, Verdict, Verdict)) -> Verdict, want: &[Verdict]| {
                rows.iter()
                    .filter(|r| want.contains(&pick(&r.cells[i])))
                    .count()
            };
            (
                *backend,
                count(|c| c.1, &[Verdict::Same, Verdict::DateAsText]),
                count(|c| c.1, &[Verdict::Diff]),
                count(|c| c.2, &[Verdict::Same]),
                count(|c| c.2, &[Verdict::Diff]),
            )
        })
        .collect()
}

/// Tabela Markdown (um caso por linha; só mostra o valor quando difere da referência 1.2).
#[must_use]
pub fn render_markdown(rows: &[Row]) -> String {
    let mut out = String::from("| caso | PyYAML (oráculo) | YAML 1.2 |");
    for b in Backend::ALL {
        let _ = write!(out, " {} (py/1.2) |", b.name());
    }
    out.push_str("\n|---|---|---|---|---|---|\n");
    for row in rows {
        let _ = write!(
            out,
            "| `{}` | {} | {} |",
            row.case,
            short(&row.oracle),
            short(&row.expected_12)
        );
        for (_, py, y12) in &row.cells {
            let _ = write!(out, " {}/{} |", py.symbol(), y12.symbol());
        }
        out.push('\n');
    }
    out
}

fn short(v: &Value) -> String {
    let text = v.to_string().replace('|', "\\|");
    if text.chars().count() > 70 {
        let cut: String = text.chars().take(67).collect();
        format!("`{cut}…`")
    } else {
        format!("`{text}`")
    }
}

/// Tempo (µs) para parsear `src` com cada backend, melhor de `reps`.
#[must_use]
pub fn time_micros(src: &str, reps: u32) -> Vec<(Backend, u128)> {
    Backend::ALL
        .iter()
        .map(|b| {
            let best = (0..reps)
                .map(|_| {
                    let start = Instant::now();
                    let _ = b.parse(src);
                    start.elapsed().as_micros()
                })
                .min()
                .unwrap_or(0);
            (*b, best)
        })
        .collect()
}
