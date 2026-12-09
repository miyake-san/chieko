//! Contrato entre o executor e o harness (o agente que dirige a pesquisa).
//!
//! O harness só vê **tarefas** e responde com **submissões**. Cada tarefa tem um `task_id`
//! determinístico: o mesmo trabalho, no mesmo estado, tem sempre o mesmo id (idempotência após
//! reinício); depois de uma falha o id muda (o harness não confunde com a tentativa anterior).

use chieko_research::{Effect, Hit, LlmRequest, ResearchState};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Algo que o executor **não** sabe fazer sozinho e pede ao harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Task {
    /// Pesquisar `query` com a ferramenta de busca do harness e devolver URLs.
    Search {
        /// Identificador a devolver na submissão.
        task_id: String,
        /// Consulta.
        query: String,
    },
    /// Responder ao pedido estruturado com **JSON** que siga o schema do pedido.
    Llm {
        /// Identificador a devolver na submissão.
        task_id: String,
        /// Pedido (`GapCheck` → `{need_more, questions}`; `Synthesize` → `{report}`).
        request: LlmRequest,
    },
}

impl Task {
    /// Id da tarefa.
    #[must_use]
    pub fn task_id(&self) -> &str {
        match self {
            Self::Search { task_id, .. } | Self::Llm { task_id, .. } => task_id,
        }
    }
}

/// Resposta do harness a uma [`Task`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Submission {
    /// Resultado de uma busca.
    Search {
        /// Id recebido na tarefa.
        task_id: String,
        /// Resultados.
        hits: Vec<Hit>,
    },
    /// Saída JSON da LLM.
    Llm {
        /// Id recebido na tarefa.
        task_id: String,
        /// Saída (validada contra o schema pela máquina).
        output: serde_json::Value,
    },
    /// O harness não conseguiu cumprir a tarefa.
    Error {
        /// Id recebido na tarefa.
        task_id: String,
        /// Motivo (vai para o log).
        error: String,
    },
}

impl Submission {
    /// Id da tarefa respondida.
    #[must_use]
    pub fn task_id(&self) -> &str {
        match self {
            Self::Search { task_id, .. }
            | Self::Llm { task_id, .. }
            | Self::Error { task_id, .. } => task_id,
        }
    }
}

/// Situação da pesquisa após cada passo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Status {
    /// Aguardando o harness cumprir estas tarefas (em qualquer ordem; todas são independentes).
    Waiting {
        /// Tarefas em aberto.
        tasks: Vec<Task>,
    },
    /// Concluída; o relatório já foi gravado.
    Done {
        /// Relatório Markdown com citações `[n]`.
        report: String,
    },
    /// Encerrada sem resultado.
    Failed {
        /// Motivo.
        reason: String,
    },
}

/// Id determinístico de uma tarefa: `sha256(run, rodada, tentativa, chave do efeito)`.
#[must_use]
pub fn task_id(run_id: &str, state: &ResearchState, effect: &Effect) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"chieko-task\0");
    hasher.update(run_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(state.iteration().to_be_bytes());
    hasher.update(state.attempt_of(effect).to_be_bytes());
    hasher.update(effect.key().as_bytes());
    let digest = hasher.finalize();
    digest.iter().take(12).map(|b| format!("{b:02x}")).collect()
}
