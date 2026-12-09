//! Modelos de dados do roteador. Nada aqui carrega segredos: candidatos têm apenas identificadores,
//! custo e limites (endpoints e chaves ficam no adapter de provider, fora deste crate).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::cooldown::CooldownState;
use crate::fallback::AttemptRecord;

/// Onde o modelo executa. Sem valor padrão: um candidato precisa declarar explicitamente — rotular
/// errado um modelo cloud como `local` furaria a regra de privacidade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locality {
    /// Roda na máquina/rede do usuário.
    Local,
    /// Serviço de terceiros.
    Cloud,
}

/// Restrição de privacidade da tarefa.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyClass {
    /// Qualquer candidato.
    #[default]
    Any,
    /// Só candidatos `Locality::Local` (restrição rígida).
    LocalOnly,
}

/// Tipo de tarefa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// Resposta/resumo rápido.
    Quick,
    /// Pesquisa detalhada.
    Deep,
    /// Código.
    Code,
    /// Extração estruturada.
    Extraction,
    /// Avaliação (judge).
    Judge,
    /// Qualquer outra.
    Other,
}

fn yes() -> bool {
    true
}

/// Modelo candidato. Custos em **micro-unidades** inteiras (1 USD = 1_000_000) para evitar
/// ponto flutuante nas decisões.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCandidate {
    /// Id único dentro do contexto (ex.: `"openai/gpt-x"`).
    pub id: String,
    /// Provider (rótulo livre).
    pub provider: String,
    /// Modelo.
    pub model: String,
    /// Localidade.
    pub locality: Locality,
    /// Prioridade base: menor vence.
    pub priority: u32,
    /// Janela de contexto (tokens de entrada + saída).
    pub context_window: u32,
    /// Custo por 1000 tokens de entrada.
    #[serde(default)]
    pub input_cost_per_1k_micros: u64,
    /// Custo por 1000 tokens de saída.
    #[serde(default)]
    pub output_cost_per_1k_micros: u64,
    /// Latência estimada (p95) por chamada.
    #[serde(default)]
    pub latency_p95_ms: u64,
    /// Tarefas atendidas; vazio = todas.
    #[serde(default)]
    pub tasks: BTreeSet<TaskKind>,
    /// Capabilities declaradas (strings livres, ex.: `"tool_calling"`).
    #[serde(default)]
    pub capabilities: BTreeSet<String>,
    /// Desabilitado manualmente.
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl ModelCandidate {
    /// Custo máximo estimado: assume que a saída chega ao teto `max_output_tokens`. Arredonda para cima
    /// e satura (nunca estoura).
    pub fn estimated_cost_micros(&self, input_tokens: u32, max_output_tokens: u32) -> u64 {
        let part =
            |tokens: u32, per_1k: u64| u64::from(tokens).saturating_mul(per_1k).div_ceil(1000);
        part(input_tokens, self.input_cost_per_1k_micros)
            .saturating_add(part(max_output_tokens, self.output_cost_per_1k_micros))
    }
}

/// Entrada da decisão. Tudo que a política precisa vem aqui (relógio inclusive: `now_ms`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteContext {
    /// Tarefa.
    pub task: TaskKind,
    /// Privacidade.
    #[serde(default)]
    pub privacy: PrivacyClass,
    /// Tokens de entrada estimados.
    pub estimated_input_tokens: u32,
    /// Teto de tokens de saída desta chamada.
    pub max_output_tokens: u32,
    /// Orçamento restante em micro-unidades; `None` = sem teto.
    #[serde(default)]
    pub budget_remaining_micros: Option<u64>,
    /// Teto de latência por chamada; `None` = sem teto.
    #[serde(default)]
    pub max_latency_ms: Option<u64>,
    /// Capabilities que o candidato precisa ter.
    #[serde(default)]
    pub required_capabilities: BTreeSet<String>,
    /// Candidatos.
    pub candidates: Vec<ModelCandidate>,
    /// Cooldowns vigentes (persistidos pelo chamador).
    #[serde(default)]
    pub cooldowns: Vec<CooldownState>,
    /// Tentativas que já falharam NESTA requisição, em ordem.
    #[serde(default)]
    pub history: Vec<AttemptRecord>,
    /// Relógio injetado pelo chamador (ms).
    pub now_ms: u64,
}
