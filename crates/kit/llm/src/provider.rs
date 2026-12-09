//! Trait `LlmProvider` e o stream de eventos.

use std::future::Future;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::capabilities::Capabilities;
use crate::error::ProviderError;
use crate::ids::{ModelId, ProviderId};
use crate::types::{LlmEvent, LlmRequest, LlmResponse, ResponseBuilder};

/// Fronteira com um provider de LLM. Sem `dyn`: use genéricos (convenção do workspace).
///
/// Os métodos são declarados como `fn -> impl Future + Send` para garantir `Send` ao chamador
/// (é o que `async fn` em trait não garante em traits públicas); as implementações podem
/// escrever `async fn` normalmente.
pub trait LlmProvider: Send + Sync {
    /// Identificador do provider.
    fn id(&self) -> ProviderId;

    /// Capabilities declaradas para o modelo (`Unknown` quando não declaradas).
    fn capabilities(&self, model: &ModelId) -> Capabilities;

    /// Chamada sem streaming.
    fn complete(
        &self,
        request: LlmRequest,
    ) -> impl Future<Output = Result<LlmResponse, ProviderError>> + Send;

    /// Chamada com streaming. Erros HTTP aparecem aqui; erros no meio do stream, como `Err` nos itens.
    fn stream(
        &self,
        request: LlmRequest,
    ) -> impl Future<Output = Result<LlmEventStream, ProviderError>> + Send;
}

/// Stream de eventos. Largar o valor cancela a requisição em andamento.
#[derive(Debug)]
pub struct LlmEventStream {
    rx: mpsc::Receiver<Result<LlmEvent, ProviderError>>,
    task: Option<JoinHandle<()>>,
}

impl LlmEventStream {
    /// Cria um stream alimentado manualmente (útil para mocks e adapters próprios).
    pub fn channel(capacity: usize) -> (mpsc::Sender<Result<LlmEvent, ProviderError>>, Self) {
        let (tx, rx) = mpsc::channel(capacity.max(1));
        (tx, Self { rx, task: None })
    }

    pub(crate) fn with_task(mut self, task: JoinHandle<()>) -> Self {
        self.task = Some(task);
        self
    }

    /// Próximo evento; `None` quando o stream terminou.
    pub async fn next(&mut self) -> Option<Result<LlmEvent, ProviderError>> {
        self.rx.recv().await
    }

    /// Consome o stream inteiro e monta um [`LlmResponse`].
    pub async fn collect(mut self) -> Result<LlmResponse, ProviderError> {
        let mut builder = ResponseBuilder::new();
        while let Some(item) = self.next().await {
            builder.push(item?);
        }
        builder.finish()
    }
}

impl Drop for LlmEventStream {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
