//! Gravação do resultado (efeito `Persist`).
//!
//! O driver chama [`Persister::persist_async`]. A implementação padrão roda o `persist` síncrono
//! **na própria thread** (bom para persisters em memória e testes); [`VaultPersister`] a
//! sobrescreve para rodar a gravação (Markdown + SQLite/FTS) em [`tokio::task::spawn_blocking`],
//! sem bloquear o runtime async. Para outros persisters donos dos seus dados, envolva-os em
//! [`OffThread`].

use std::future::Future;
use std::sync::Arc;

use chieko_core::{KnowledgeItem, Source, Tag};
use chieko_research::PersistOp;
use chieko_store::Vault;
use uuid::Uuid;

/// Porta de persistência. **At-least-once**: o executor pode chamar de novo após uma queda, então
/// a implementação precisa ser idempotente por `run_id`.
pub trait Persister {
    /// Grava o resultado da pesquisa `run_id`.
    ///
    /// # Errors
    ///
    /// Descrição textual da falha (vai para o log como `EffectFailed`).
    fn persist(&self, run_id: &str, op: &PersistOp) -> Result<(), String>;

    /// Versão usada pelo driver. Padrão: chama [`Persister::persist`] **na thread atual**.
    /// Implementações com E/S bloqueante devem sobrescrever (ver [`OffThread`]).
    ///
    /// # Errors
    ///
    /// Os de [`Persister::persist`].
    fn persist_async(
        &self,
        run_id: &str,
        op: &PersistOp,
    ) -> impl Future<Output = Result<(), String>> + Send {
        let result = self.persist(run_id, op);
        async move { result }
    }
}

/// Roda `persister.persist` em [`tokio::task::spawn_blocking`].
///
/// Um panic dentro do persister vira `Err` (o efeito falha e a máquina decide o retry), não
/// derruba o runtime.
///
/// # Errors
///
/// A falha do persister, ou a tarefa bloqueante interrompida.
pub async fn persist_off_thread<P>(persister: P, run_id: &str, op: &PersistOp) -> Result<(), String>
where
    P: Persister + Send + 'static,
{
    let run_id = run_id.to_owned();
    let op = op.clone();
    tokio::task::spawn_blocking(move || persister.persist(&run_id, &op))
        .await
        .map_err(|e| format!("gravação interrompida: {e}"))?
}

/// Adapta qualquer persister clonável para gravar fora da thread async.
#[derive(Debug, Clone)]
pub struct OffThread<P>(pub P);

impl<P> Persister for OffThread<P>
where
    P: Persister + Clone + Send + Sync + 'static,
{
    fn persist(&self, run_id: &str, op: &PersistOp) -> Result<(), String> {
        self.0.persist(run_id, op)
    }

    fn persist_async(
        &self,
        run_id: &str,
        op: &PersistOp,
    ) -> impl Future<Output = Result<(), String>> + Send {
        persist_off_thread(self.0.clone(), run_id, op)
    }
}

/// Namespace UUIDv5 dos itens/fontes derivados de uma pesquisa.
const NAMESPACE: Uuid = Uuid::from_u128(0x6368_6965_6b6f_5f72_6573_6561_7263_6821);

/// Id do item de conhecimento de uma pesquisa (determinístico → regravar sobrescreve).
#[must_use]
pub fn item_id(run_id: &str) -> Uuid {
    Uuid::new_v5(&NAMESPACE, run_id.as_bytes())
}

/// Grava o relatório como [`KnowledgeItem`] no [`Vault`] (tag `research`).
#[derive(Debug, Clone)]
pub struct VaultPersister {
    vault: Arc<Vault>,
}

impl VaultPersister {
    /// Usa `vault`.
    #[must_use]
    pub fn new(vault: Arc<Vault>) -> Self {
        Self { vault }
    }
}

impl Persister for VaultPersister {
    fn persist(&self, run_id: &str, op: &PersistOp) -> Result<(), String> {
        let mut content = op.report.trim_end().to_owned();
        content.push_str("\n\n## Sources\n\n");
        for (n, src) in op.sources.iter().enumerate() {
            let title = src
                .title
                .as_deref()
                .filter(|t| !t.is_empty())
                .unwrap_or(&src.url);
            content.push_str(&format!("[{}] {} — {}\n", n + 1, title, src.url));
        }

        let mut item = KnowledgeItem::new(op.question.clone(), content);
        item.id = item_id(run_id);
        item.tags = vec![Tag::new("research")];
        item.created_at = op.started_at;
        item.updated_at = op.started_at;
        item.sources = op
            .sources
            .iter()
            .map(|src| {
                let mut source = Source::new(src.title.clone().unwrap_or_else(|| src.url.clone()));
                source.id = Uuid::new_v5(&NAMESPACE, src.url.as_bytes());
                source.url = Some(src.url.clone());
                source.accessed_at = op.started_at;
                source
            })
            .collect();
        self.vault.add_item(&item).map_err(|e| e.to_string())
    }

    /// Grava em `spawn_blocking`: o cofre escreve arquivo Markdown e SQLite/FTS (E/S síncrona).
    fn persist_async(
        &self,
        run_id: &str,
        op: &PersistOp,
    ) -> impl Future<Output = Result<(), String>> + Send {
        persist_off_thread(self.clone(), run_id, op)
    }
}

#[cfg(test)]
mod tests {
    use chieko_research::Evidence;

    use super::*;

    fn op(report: &str) -> PersistOp {
        PersistOp {
            question: "Como funciona X?".into(),
            report: report.into(),
            sources: vec![
                Evidence {
                    url: "https://a.example/1".into(),
                    title: Some("Fonte A".into()),
                    text: "texto".into(),
                },
                Evidence {
                    url: "https://b.example/2".into(),
                    title: None,
                    text: "texto".into(),
                },
            ],
            started_at: "2026-12-09T12:00:00Z".parse().unwrap(),
        }
    }

    fn persister() -> (tempfile::TempDir, Arc<Vault>, VaultPersister) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::open(&dir.path().join("v"), &dir.path().join("d.db")).unwrap());
        let persister = VaultPersister::new(Arc::clone(&vault));
        (dir, vault, persister)
    }

    #[test]
    fn writes_a_research_item_with_numbered_sources() {
        let (_d, vault, p) = persister();
        p.persist("run-1", &op("Resposta [1][2]\n")).unwrap();

        let item = vault.get_item(item_id("run-1")).unwrap().unwrap();
        assert_eq!(item.title, "Como funciona X?");
        assert_eq!(
            item.content,
            "Resposta [1][2]\n\n## Sources\n\n[1] Fonte A — https://a.example/1\n[2] https://b.example/2 — https://b.example/2"
        );
        assert_eq!(item.tag_names().collect::<Vec<_>>(), ["research"]);
        assert_eq!(item.sources.len(), 2);
        assert_eq!(item.created_at, op("").started_at);
    }

    #[test]
    fn persisting_twice_is_idempotent_and_runs_do_not_collide() {
        let (_d, vault, p) = persister();
        p.persist("run-1", &op("a [1]")).unwrap();
        p.persist("run-1", &op("a [1]")).unwrap();
        assert_eq!(vault.list_items(0, 10).unwrap().len(), 1);

        p.persist("run-2", &op("b [1]")).unwrap();
        assert_eq!(vault.list_items(0, 10).unwrap().len(), 2);
        assert_ne!(item_id("run-1"), item_id("run-2"));
        assert_eq!(item_id("run-1"), item_id("run-1"));
    }

    #[tokio::test]
    async fn vault_persister_async_path_writes_the_same_item() {
        let (_d, vault, p) = persister();
        p.persist_async("run-1", &op("Resposta [1]")).await.unwrap();
        let item = vault.get_item(item_id("run-1")).unwrap().unwrap();
        assert!(item.content.starts_with("Resposta [1]"));
    }

    /// Registra em que thread `persist` rodou; opcionalmente entra em panic.
    #[derive(Clone, Default)]
    struct ThreadProbe {
        ran_on: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
        explode: bool,
    }

    impl Persister for ThreadProbe {
        fn persist(&self, _run_id: &str, _op: &PersistOp) -> Result<(), String> {
            assert!(!self.explode, "persister explodiu");
            self.ran_on
                .lock()
                .unwrap()
                .push(std::thread::current().id());
            Ok(())
        }
    }

    #[tokio::test]
    async fn off_thread_runs_persist_outside_the_async_thread() {
        let probe = ThreadProbe::default();
        OffThread(probe.clone())
            .persist_async("run-1", &op("x [1]"))
            .await
            .unwrap();
        let ran_on = probe.ran_on.lock().unwrap().clone();
        assert_eq!(ran_on.len(), 1);
        assert_ne!(ran_on[0], std::thread::current().id());

        // O padrão do trait (sem OffThread) roda na thread atual: documenta a diferença.
        probe.persist_async("run-1", &op("x [1]")).await.unwrap();
        assert_eq!(probe.ran_on.lock().unwrap()[1], std::thread::current().id());
    }

    #[tokio::test]
    async fn a_panicking_persister_becomes_an_error() {
        let probe = ThreadProbe {
            explode: true,
            ..ThreadProbe::default()
        };
        let err = OffThread(probe)
            .persist_async("run-1", &op("x [1]"))
            .await
            .unwrap_err();
        assert!(err.contains("interrompida"), "{err}");
    }
}
