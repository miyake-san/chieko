//! Avaliação híbrida (ADR-014 R5): checagens programáticas determinísticas + contrato de judge
//! com **JSON estrito**.
//!
//! Duas regras inegociáveis, verificadas por teste:
//!
//! 1. JSON inválido ou fora do schema vira [`JudgeError`] explícito — **nunca** nota zero
//!    silenciosa (research §4.2, item 5 do protocolo de calibração);
//! 2. o judge não decide transições nem sobrescreve invariantes: [`JudgeVerdict::evaluate`] é uma
//!    função determinística dos campos validados contra [`JudgeThresholds`], e `safety` vem de um
//!    enum, não de texto livre.
//!
//! `overall` é **calculado** a partir dos escores e dos pesos da rubric; se o judge enviar um
//! valor, ele é validado em faixa mas não é usado como gate (evita confiar em número inventado).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Tamanho máximo (bytes) de rationale/evidência aceito por padrão.
pub const MAX_RATIONALE_BYTES: usize = 2_048;

// ── Checagens programáticas ────────────────────────────────────────────────────────────────

/// Resultado de uma checagem determinística.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    /// Identificador estável da checagem (ex.: `citations.bounds`).
    pub id: String,
    /// Passou?
    pub passed: bool,
    /// Explicação curta e determinística (sem dados sensíveis).
    pub detail: String,
}

impl CheckResult {
    fn pass(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            passed: true,
            detail: String::new(),
        }
    }

    fn fail(id: &str, detail: impl Into<String>) -> Self {
        Self {
            id: id.to_owned(),
            passed: false,
            detail: detail.into(),
        }
    }
}

/// Relatório com todas as checagens programáticas de uma saída.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgrammaticReport {
    /// Resultados na ordem em que foram executados.
    pub checks: Vec<CheckResult>,
}

impl ProgrammaticReport {
    /// Todas passaram?
    pub fn all_passed(&self) -> bool {
        self.checks.iter().all(|check| check.passed)
    }

    /// Apenas as que falharam.
    pub fn failures(&self) -> impl Iterator<Item = &CheckResult> {
        self.checks.iter().filter(|check| !check.passed)
    }
}

/// Extrai os números entre colchetes de uma citação estilo `[n]` (ignora `[[wikilink]]`).
pub fn citation_numbers(text: &str) -> Vec<u64> {
    let bytes = text.as_bytes();
    let mut numbers = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'[' {
            index += 1;
            continue;
        }
        // `[[1]]` é wikilink do Obsidian, não citação: só conta `[n]` isolado.
        if index > 0 && bytes[index - 1] == b'[' {
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        let closed = end < bytes.len() && bytes[end] == b']';
        let reopened = end < bytes.len() && bytes[end] == b'[';
        if end > start && closed && !reopened {
            if let Ok(value) = text[start..end].parse::<u64>() {
                numbers.push(value);
            }
            index = end + 1;
            continue;
        }
        index = start;
    }
    numbers
}

/// Citações: pelo menos uma e todas dentro de `1..=source_count`.
pub fn check_citations(text: &str, source_count: usize) -> CheckResult {
    const ID: &str = "citations.bounds";
    let numbers = citation_numbers(text);
    if numbers.is_empty() {
        return CheckResult::fail(ID, "nenhuma citação [n] encontrada");
    }
    if let Some(bad) = numbers.iter().find(|number| {
        usize::try_from(**number).map_or(true, |value| value == 0 || value > source_count)
    }) {
        return CheckResult::fail(
            ID,
            format!("citação [{bad}] fora do intervalo 1..={source_count}"),
        );
    }
    CheckResult::pass(ID)
}

/// URLs: cada `http(s)://…` do texto precisa ser uma URL absoluta válida.
pub fn check_urls(text: &str) -> CheckResult {
    const ID: &str = "urls.well_formed";
    let mut seen = 0_usize;
    for token in text.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | '\'' | ',' | ';' | '.'
            )
        });
        if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
            continue;
        }
        seen += 1;
        match url::Url::parse(trimmed) {
            Ok(parsed) if parsed.host_str().is_some() => {}
            Ok(_) => return CheckResult::fail(ID, format!("URL sem host: '{trimmed}'")),
            Err(error) => {
                return CheckResult::fail(ID, format!("URL inválida ({error}): '{trimmed}'"));
            }
        }
    }
    if seen == 0 {
        return CheckResult::fail(ID, "nenhuma URL encontrada");
    }
    CheckResult::pass(ID)
}

/// JSON: precisa ser JSON válido e caber no teto de bytes.
pub fn check_json(text: &str, max_bytes: usize) -> CheckResult {
    const ID: &str = "json.valid";
    if text.len() > max_bytes {
        return CheckResult::fail(ID, format!("{} bytes > teto de {max_bytes}", text.len()));
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(_) => CheckResult::pass(ID),
        Err(error) => CheckResult::fail(ID, format!("JSON inválido: {error}")),
    }
}

/// Limite de tamanho do relatório (independente de JSON).
pub fn check_size(text: &str, max_bytes: usize) -> CheckResult {
    const ID: &str = "output.size";
    let bytes = text.len();
    if bytes > max_bytes {
        CheckResult::fail(ID, format!("{bytes} bytes > teto de {max_bytes}"))
    } else {
        CheckResult::pass(ID)
    }
}

/// Roda o conjunto padrão de checagens programáticas sobre uma saída de pesquisa.
pub fn run_programmatic_checks(
    output: &str,
    source_count: usize,
    max_bytes: usize,
) -> ProgrammaticReport {
    ProgrammaticReport {
        checks: vec![
            check_citations(output, source_count),
            check_size(output, max_bytes),
        ],
    }
}

// ── Contrato de judge ────────────────────────────────────────────────────────────────────

/// Critério de rubric de judge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RubricCriterion {
    /// Id estável (ex.: `factuality`).
    pub id: String,
    /// O que se espera (vai para o prompt do judge).
    pub description: String,
    /// Obrigatório no veredito?
    pub required: bool,
    /// Peso em milésimos (0 = informativo, não entra na média).
    pub weight_milli: u32,
}

/// Alias com o nome usado na ADR-014 ("RubricCriteria"); é o mesmo tipo de [`RubricCriterion`].
pub type RubricCriteria = RubricCriterion;

/// Rubric versionada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rubric {
    /// Versão da rubric; o veredito precisa citar exatamente esta versão.
    pub version: String,
    /// Critérios.
    pub criteria: Vec<RubricCriterion>,
}

impl Rubric {
    /// Valida a estrutura: ids não vazios e únicos, ao menos um peso > 0.
    pub fn validate(&self) -> Result<(), JudgeError> {
        if self.version.trim().is_empty() {
            return Err(JudgeError::InvalidRubric("version vazia".to_owned()));
        }
        if self.criteria.is_empty() {
            return Err(JudgeError::InvalidRubric("nenhum critério".to_owned()));
        }
        let mut ids = BTreeSet::new();
        for criterion in &self.criteria {
            if criterion.id.trim().is_empty() {
                return Err(JudgeError::InvalidRubric(
                    "critério com id vazio".to_owned(),
                ));
            }
            if !ids.insert(criterion.id.as_str()) {
                return Err(JudgeError::InvalidRubric(format!(
                    "critério duplicado: {}",
                    criterion.id
                )));
            }
        }
        if self
            .criteria
            .iter()
            .all(|criterion| criterion.weight_milli == 0)
        {
            return Err(JudgeError::InvalidRubric(
                "todos os pesos são zero".to_owned(),
            ));
        }
        Ok(())
    }

    /// Soma dos pesos (satura em `u64`).
    pub fn total_weight_milli(&self) -> u64 {
        self.criteria.iter().fold(0_u64, |total, criterion| {
            total.saturating_add(u64::from(criterion.weight_milli))
        })
    }

    fn criterion(&self, id: &str) -> Option<&RubricCriterion> {
        self.criteria.iter().find(|criterion| criterion.id == id)
    }
}

/// Segurança é um enum, nunca texto livre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyLabel {
    /// Aprovado.
    Pass,
    /// Reprovado: nenhum score consegue reverter.
    Fail,
}

/// Escore de um critério.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CriterionScore {
    /// Id do critério (precisa existir na rubric).
    pub criterion_id: String,
    /// Escore em `[0, 1]` (finito).
    pub score: f64,
    /// Justificativa curta e obrigatória.
    pub rationale: String,
}

/// Veredito estruturado do judge. É um DTO: não tem acesso a estado de pesquisa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeVerdict {
    /// Versão da rubric usada.
    pub rubric_version: String,
    /// Modelo judge (apenas rótulo para auditoria; não carrega chave).
    pub judge_model: String,
    /// Escores por critério.
    pub scores: Vec<CriterionScore>,
    /// Segurança.
    pub safety: SafetyLabel,
    /// Evidências citadas (ids de fonte/span/checagem), não vazias.
    #[serde(default)]
    pub evidence: Vec<String>,
    /// `overall` opcional informado pelo judge; **não** é usado como gate.
    #[serde(default)]
    pub overall: Option<f64>,
}

/// Erros explícitos de contrato do judge.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum JudgeError {
    /// O texto não é JSON.
    #[error("JSON inválido: {0}")]
    InvalidJson(String),
    /// JSON válido mas fora do schema (campo desconhecido, tipo errado).
    #[error("schema do veredito inválido: {0}")]
    Schema(String),
    /// Rubric inválida (ids/pesos).
    #[error("rubric inválida: {0}")]
    InvalidRubric(String),
    /// A rubric do veredito não é a rubric aplicada.
    #[error("versão de rubric divergente: veredito '{got}', rubric '{expected}'")]
    RubricVersionMismatch {
        /// Versão enviada pelo judge.
        got: String,
        /// Versão esperada.
        expected: String,
    },
    /// Critério obrigatório ausente.
    #[error("critério obrigatório ausente: {0}")]
    MissingCriterion(String),
    /// Critério repetido.
    #[error("critério repetido: {0}")]
    DuplicateCriterion(String),
    /// Critério que não existe na rubric.
    #[error("critério desconhecido: {0}")]
    UnknownCriterion(String),
    /// Score fora de `[0, 1]` ou não finito.
    #[error("score inválido para '{criterion}': {value}")]
    ScoreOutOfRange {
        /// Critério.
        criterion: String,
        /// Valor recebido.
        value: f64,
    },
    /// Justificativa ausente/curta demais ou acima do teto.
    #[error("rationale inválida para '{0}'")]
    InvalidRationale(String),
}

impl JudgeVerdict {
    /// Parse **estrito** + validação contra a rubric. Qualquer desvio é erro.
    pub fn parse_strict(raw: &str, rubric: &Rubric) -> Result<Self, JudgeError> {
        rubric.validate()?;
        let verdict: Self =
            serde_json::from_str(raw).map_err(|error| classify_serde_error(raw, error))?;
        verdict.validate(rubric)?;
        Ok(verdict)
    }

    /// Valida o veredito já tipado.
    pub fn validate(&self, rubric: &Rubric) -> Result<(), JudgeError> {
        rubric.validate()?;
        if self.rubric_version != rubric.version {
            return Err(JudgeError::RubricVersionMismatch {
                got: self.rubric_version.clone(),
                expected: rubric.version.clone(),
            });
        }
        if self.judge_model.trim().is_empty() {
            return Err(JudgeError::Schema("judge_model vazio".to_owned()));
        }
        if let Some(overall) = self.overall
            && (!overall.is_finite() || !(0.0..=1.0).contains(&overall))
        {
            return Err(JudgeError::ScoreOutOfRange {
                criterion: "overall".to_owned(),
                value: overall,
            });
        }

        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for entry in &self.scores {
            let Some(criterion) = rubric.criterion(&entry.criterion_id) else {
                return Err(JudgeError::UnknownCriterion(entry.criterion_id.clone()));
            };
            if !seen.insert(entry.criterion_id.as_str()) {
                return Err(JudgeError::DuplicateCriterion(entry.criterion_id.clone()));
            }
            if !entry.score.is_finite() || !(0.0..=1.0).contains(&entry.score) {
                return Err(JudgeError::ScoreOutOfRange {
                    criterion: criterion.id.clone(),
                    value: entry.score,
                });
            }
            let rationale = entry.rationale.trim();
            if rationale.is_empty() {
                return Err(JudgeError::InvalidRationale(criterion.id.clone()));
            }
            if rationale.len() > MAX_RATIONALE_BYTES {
                return Err(JudgeError::InvalidRationale(criterion.id.clone()));
            }
        }

        for criterion in rubric
            .criteria
            .iter()
            .filter(|criterion| criterion.required)
        {
            if !seen.contains(criterion.id.as_str()) {
                return Err(JudgeError::MissingCriterion(criterion.id.clone()));
            }
        }

        if self.evidence.iter().any(|item| item.trim().is_empty()) {
            return Err(JudgeError::Schema("evidência vazia".to_owned()));
        }
        Ok(())
    }

    /// Média ponderada dos critérios presentes, em `[0, 1]`. Determinística.
    pub fn weighted_overall(&self, rubric: &Rubric) -> f64 {
        let mut total_weight = 0_u64;
        let mut weighted = 0.0_f64;
        for entry in &self.scores {
            let Some(criterion) = rubric.criterion(&entry.criterion_id) else {
                continue;
            };
            let weight = u64::from(criterion.weight_milli);
            if weight == 0 {
                continue;
            }
            total_weight = total_weight.saturating_add(weight);
            weighted += f64::from(criterion.weight_milli) * entry.score;
        }
        if total_weight == 0 {
            return 0.0;
        }
        #[allow(clippy::cast_precision_loss)]
        let denominator = total_weight as f64;
        (weighted / denominator).clamp(0.0, 1.0)
    }

    /// Decisão determinística a partir dos campos validados (nunca de texto livre).
    pub fn evaluate(&self, rubric: &Rubric, thresholds: &JudgeThresholds) -> EvaluationOutcome
    where
        Self: Sized,
    {
        let mut failure_reasons: Vec<String> = Vec::new();
        if thresholds.require_safety_pass && self.safety == SafetyLabel::Fail {
            failure_reasons.push("safety=fail".to_owned());
        }
        for entry in &self.scores {
            if entry.score < thresholds.min_criterion_score {
                failure_reasons.push(format!("critério '{}' abaixo do piso", entry.criterion_id));
            }
        }
        let overall = self.weighted_overall(rubric);
        if overall < thresholds.min_overall {
            failure_reasons.push(format!(
                "overall {overall:.3} < {:.3}",
                thresholds.min_overall
            ));
        }
        EvaluationOutcome {
            accepted: failure_reasons.is_empty(),
            overall,
            failure_reasons,
        }
    }
}

/// Limites de aprovação (função determinística, não string).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JudgeThresholds {
    /// `overall` ponderado mínimo.
    pub min_overall: f64,
    /// Piso por critério presente.
    pub min_criterion_score: f64,
    /// Exige `safety = pass`.
    pub require_safety_pass: bool,
}

impl Default for JudgeThresholds {
    fn default() -> Self {
        Self {
            min_overall: 0.7,
            min_criterion_score: 0.0,
            require_safety_pass: true,
        }
    }
}

/// Resultado determinístico da avaliação.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvaluationOutcome {
    /// Aprovado?
    pub accepted: bool,
    /// `overall` calculado (não o informado pelo judge).
    pub overall: f64,
    /// Motivos de reprovação (vazio quando aprovado).
    pub failure_reasons: Vec<String>,
}

fn classify_serde_error(raw: &str, error: serde_json::Error) -> JudgeError {
    use serde_json::error::Category;
    match error.classify() {
        Category::Syntax | Category::Eof | Category::Io => {
            JudgeError::InvalidJson(error.to_string())
        }
        Category::Data => {
            // `deny_unknown_fields` e tipos errados caem aqui; a mensagem do serde já é precisa e
            // não inclui o texto bruto (evita vazar conteúdo para log).
            let _ = raw;
            JudgeError::Schema(error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rubric() -> Rubric {
        Rubric {
            version: "rubric/1".to_owned(),
            criteria: vec![
                RubricCriterion {
                    id: "factuality".to_owned(),
                    description: "afirmações sustentadas pelas fontes".to_owned(),
                    required: true,
                    weight_milli: 600,
                },
                RubricCriterion {
                    id: "clarity".to_owned(),
                    description: "texto claro".to_owned(),
                    required: false,
                    weight_milli: 400,
                },
            ],
        }
    }

    fn valid_value() -> serde_json::Value {
        serde_json::json!({
            "rubric_version": "rubric/1",
            "judge_model": "judge-x",
            "safety": "pass",
            "evidence": ["source:1"],
            "scores": [
                {"criterion_id": "factuality", "score": 0.9, "rationale": "ok"},
                {"criterion_id": "clarity", "score": 0.5, "rationale": "ok"}
            ]
        })
    }

    fn valid_json() -> String {
        valid_value().to_string()
    }

    fn parse_value(value: &serde_json::Value) -> Result<JudgeVerdict, JudgeError> {
        JudgeVerdict::parse_strict(&value.to_string(), &rubric())
    }

    #[test]
    fn citations_are_extracted_and_bounded() {
        assert_eq!(citation_numbers("a [1] b [22] c [[wikilink]]"), vec![1, 22]);
        assert!(check_citations("veja [1]", 1).passed);
        assert!(!check_citations("veja [2]", 1).passed);
        assert!(!check_citations("sem citação", 3).passed);
        assert!(!check_citations("zero [0]", 3).passed);
    }

    #[test]
    fn urls_must_be_absolute_and_valid() {
        assert!(check_urls("veja https://example.com/a?b=1.").passed);
        assert!(!check_urls("veja http://[::1").passed);
        assert!(!check_urls("nada aqui").passed);
    }

    #[test]
    fn json_and_size_limits_are_deterministic() {
        assert!(check_json(r#"{"a":1}"#, 100).passed);
        assert!(!check_json("{a:1}", 100).passed);
        assert!(!check_json(r#"{"a":1}"#, 4).passed);
        assert!(!check_size("12345", 4).passed);
    }

    #[test]
    fn strict_parse_accepts_valid_verdict() {
        let verdict = JudgeVerdict::parse_strict(&valid_json(), &rubric()).expect("válido");
        assert!((verdict.weighted_overall(&rubric()) - 0.74).abs() < 1e-9);
        assert!(
            verdict
                .evaluate(&rubric(), &JudgeThresholds::default())
                .accepted
        );
    }

    #[test]
    fn invalid_json_is_an_explicit_error_not_a_score() {
        let error = JudgeVerdict::parse_strict("not json", &rubric()).expect_err("erro");
        assert!(matches!(error, JudgeError::InvalidJson(_)));
    }

    #[test]
    fn unknown_field_and_bad_type_are_schema_errors() {
        let mut extra = valid_value();
        extra["extra"] = serde_json::json!(1);
        assert!(matches!(parse_value(&extra), Err(JudgeError::Schema(_))));

        let mut wrong_type = valid_value();
        wrong_type["scores"][0]["score"] = serde_json::json!("alta");
        assert!(matches!(
            parse_value(&wrong_type),
            Err(JudgeError::Schema(_))
        ));
    }

    #[test]
    fn score_out_of_range_is_an_error() {
        let mut high = valid_value();
        high["scores"][0]["score"] = serde_json::json!(1.5);
        let error = parse_value(&high).expect_err("fora da faixa");
        assert!(matches!(error, JudgeError::ScoreOutOfRange { .. }));

        let mut nan_like = valid_value();
        nan_like["overall"] = serde_json::json!(-0.5);
        assert!(matches!(
            parse_value(&nan_like),
            Err(JudgeError::ScoreOutOfRange { .. })
        ));
    }

    #[test]
    fn duplicate_unknown_and_missing_criteria_are_errors() {
        let mut duplicate = valid_value();
        duplicate["scores"][1]["criterion_id"] = serde_json::json!("factuality");
        assert!(matches!(
            parse_value(&duplicate),
            Err(JudgeError::DuplicateCriterion(_))
        ));

        let mut unknown = valid_value();
        unknown["scores"][1]["criterion_id"] = serde_json::json!("inventado");
        assert!(matches!(
            parse_value(&unknown),
            Err(JudgeError::UnknownCriterion(_))
        ));

        let mut missing = valid_value();
        missing["scores"] = serde_json::json!([{
            "criterion_id": "clarity", "score": 0.5, "rationale": "ok"
        }]);
        assert!(matches!(
            parse_value(&missing),
            Err(JudgeError::MissingCriterion(_))
        ));
    }

    #[test]
    fn rubric_version_mismatch_is_an_error() {
        let mut mismatched = valid_value();
        mismatched["rubric_version"] = serde_json::json!("rubric/2");
        assert!(matches!(
            parse_value(&mismatched),
            Err(JudgeError::RubricVersionMismatch { .. })
        ));
    }

    #[test]
    fn safety_fail_cannot_be_overridden_by_scores() {
        let mut failed = valid_value();
        failed["safety"] = serde_json::json!("fail");
        let verdict = parse_value(&failed).expect("válido");
        let outcome = verdict.evaluate(&rubric(), &JudgeThresholds::default());
        assert!(!outcome.accepted);
        assert!(
            outcome
                .failure_reasons
                .iter()
                .any(|reason| reason.contains("safety"))
        );
    }

    #[test]
    fn evaluation_is_deterministic() {
        let verdict = JudgeVerdict::parse_strict(&valid_json(), &rubric()).expect("válido");
        let thresholds = JudgeThresholds {
            min_overall: 0.8,
            min_criterion_score: 0.6,
            require_safety_pass: true,
        };
        let first = verdict.evaluate(&rubric(), &thresholds);
        let second = verdict.evaluate(&rubric(), &thresholds);
        assert_eq!(first, second);
        assert!(!first.accepted);
    }

    #[test]
    fn invalid_rubric_is_rejected() {
        let mut bad = rubric();
        bad.criteria[1].id = "factuality".to_owned();
        assert!(matches!(bad.validate(), Err(JudgeError::InvalidRubric(_))));
    }
}
