//! Gravação do resultado (efeito `Persist`).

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
}
