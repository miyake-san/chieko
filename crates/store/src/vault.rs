//! Fachada `Vault`: Markdown (verdade) + índice SQLite. API síncrona (D-core-1).
//!
//! Ordem de escrita: arquivo → índice. Não há transação entre os dois; se o processo cair no
//! meio, o arquivo existe e o índice não, e [`Vault::reindex`] (KB-3) conserta.

use std::{collections::HashSet, path::Path, sync::Arc};

use chieko_core::{KnowledgeItem, Tag};
use chrono::Utc;
use uuid::Uuid;

use crate::{
    db::Db,
    error::{Result, StoreError},
    fts::SearchMode,
    markdown::MarkdownStorage,
};

/// Resultado de [`Vault::reindex`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReindexReport {
    /// Arquivos (re)indexados.
    pub indexed: usize,
    /// Entradas do índice sem arquivo, removidas.
    pub removed: usize,
    /// `(arquivo, motivo)` ignorados — hoje: nome que não é UUID (KB-16, fora da paridade).
    pub skipped: Vec<(String, String)>,
    /// `(arquivo, erro)` que não puderam ser lidos. O índice antigo deles é **mantido**.
    pub failed: Vec<(String, String)>,
}

/// Vault de conhecimento.
#[derive(Debug, Clone)]
pub struct Vault {
    storage: MarkdownStorage,
    db: Arc<Db>,
}

impl Vault {
    /// Abre o vault e o banco (criando ambos).
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn open(vault_dir: &Path, db_path: &Path) -> Result<Self> {
        Ok(Self::new(
            MarkdownStorage::new(vault_dir)?,
            Arc::new(Db::open(db_path)?),
        ))
    }

    /// Monta a partir de partes (permite compartilhar o [`Db`] com `SessionRepo`).
    #[must_use]
    pub fn new(storage: MarkdownStorage, db: Arc<Db>) -> Self {
        Self { storage, db }
    }

    /// O banco compartilhado.
    #[must_use]
    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    /// O armazenamento de arquivos.
    #[must_use]
    pub fn storage(&self) -> &MarkdownStorage {
        &self.storage
    }

    /// Adiciona (ou sobrescreve) um item: arquivo e depois índice.
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn add_item(&self, item: &KnowledgeItem) -> Result<()> {
        self.storage.save(item)?;
        self.db.upsert_item(item)
    }

    /// Lê **só do Markdown** (como o Python).
    ///
    /// # Errors
    ///
    /// Erros de I/O ou de parse daquele arquivo.
    pub fn get_item(&self, id: Uuid) -> Result<Option<KnowledgeItem>> {
        self.storage.load(id)
    }

    /// Atualiza um item existente: ajusta `updated_at` e grava arquivo e índice.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] se o arquivo não existe (RE-5: o Python criava em silêncio).
    pub fn update_item(&self, item: &mut KnowledgeItem) -> Result<()> {
        if !self.storage.path_for(item.id).exists() {
            return Err(StoreError::NotFound {
                kind: "item",
                id: item.id,
            });
        }
        item.updated_at = Utc::now();
        self.add_item(item)
    }

    /// Remove arquivo e índice. `true` se algum dos dois existia.
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn delete_item(&self, id: Uuid) -> Result<bool> {
        let file = self.storage.delete(id)?;
        let row = self.db.delete_item(id)?;
        Ok(file || row)
    }

    /// Busca textual segura (`SearchMode::Safe`), por relevância.
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<KnowledgeItem>> {
        self.search_with(query, limit, SearchMode::Safe)
    }

    /// Busca escolhendo o modo (`Raw` aceita sintaxe FTS5).
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn search_with(
        &self,
        query: &str,
        limit: usize,
        mode: SearchMode,
    ) -> Result<Vec<KnowledgeItem>> {
        let ids = self.db.search_ids(query, limit, mode)?;
        self.load_all(ids)
    }

    /// União (OR) dos itens que têm qualquer das tags, sem repetir, na ordem das tags.
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn search_by_tags(&self, tags: &[String]) -> Result<Vec<KnowledgeItem>> {
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for tag in tags {
            for id in self.db.ids_with_tag(tag)? {
                if seen.insert(id) {
                    ids.push(id);
                }
            }
        }
        self.load_all(ids)
    }

    /// Página de itens, mais recentes primeiro.
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn list_items(&self, offset: usize, limit: usize) -> Result<Vec<KnowledgeItem>> {
        let ids = self.db.list_item_ids(offset, limit)?;
        self.load_all(ids)
    }

    /// Itens cujo arquivo sumiu são ignorados com `warn` (KB-14); um arquivo ilegível também
    /// (nunca derruba a lista inteira — KB-4).
    fn load_all(&self, ids: Vec<Uuid>) -> Result<Vec<KnowledgeItem>> {
        let mut items = Vec::with_capacity(ids.len());
        for id in ids {
            match self.storage.load(id) {
                Ok(Some(item)) => items.push(item),
                Ok(None) => tracing::warn!(%id, "item indexado sem arquivo; ignorado"),
                Err(err @ StoreError::Parse { .. }) => {
                    tracing::warn!(%id, %err, "arquivo ilegível; ignorado")
                }
                Err(err) => return Err(err),
            }
        }
        Ok(items)
    }

    /// Reconstrói o índice **a partir do vault** (KB-3). Idempotente.
    ///
    /// # Errors
    ///
    /// Erros de I/O do diretório ou do SQLite (falhas por arquivo vão para o relatório).
    pub fn reindex(&self) -> Result<ReindexReport> {
        let mut report = ReindexReport::default();
        let mut present = HashSet::new();

        for path in self.storage.list_files()? {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned();
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let Ok(id) = Uuid::parse_str(stem) else {
                report
                    .skipped
                    .push((name, "nome de arquivo não é UUID (KB-16)".to_owned()));
                continue;
            };
            present.insert(id);
            match self.storage.read_file(&path) {
                Ok(item) => {
                    self.db.upsert_item(&item)?;
                    report.indexed += 1;
                }
                Err(err) => report.failed.push((name, err.to_string())),
            }
        }
        for id in self.db.all_item_ids()? {
            if !present.contains(&id) {
                self.db.delete_item(id)?;
                report.removed += 1;
            }
        }
        Ok(report)
    }

    /// Tags cadastradas ∪ tags em uso (KB-8).
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn list_tags(&self) -> Result<Vec<Tag>> {
        self.db.list_tags()
    }

    /// Cria/atualiza uma tag cadastrada.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn create_tag(&self, tag: &Tag) -> Result<()> {
        self.db.upsert_tag(tag)
    }

    /// Funde `src` em `dst` **reescrevendo os `.md` afetados** (KB-7) e depois o índice.
    /// Devolve a tag destino (a cadastrada, ou uma nova só com o nome).
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn merge_tags(&self, src: &str, dst: &str) -> Result<Tag> {
        if src != dst {
            self.rewrite_tags(src, |names| {
                let mut out: Vec<String> = Vec::with_capacity(names.len());
                for name in names {
                    let name = if name == src { dst.to_owned() } else { name };
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
                out
            })?;
            // Cobre linhas de índice cujo arquivo não existe/ilegível.
            self.db.merge_tag_rows(src, dst)?;
        }
        Ok(self.db.get_tag(dst)?.unwrap_or_else(|| Tag::new(dst)))
    }

    /// Apaga a tag dos `.md` afetados e do índice. `true` se algo foi removido.
    ///
    /// # Errors
    ///
    /// Erros de I/O ou SQLite.
    pub fn delete_tag(&self, name: &str) -> Result<bool> {
        let touched = self.rewrite_tags(name, |names| {
            names.into_iter().filter(|n| n != name).collect()
        })?;
        let removed = self.db.delete_tag_rows(name)?;
        Ok(touched > 0 || removed)
    }

    /// Reescreve os arquivos dos itens que têm `tag`, aplicando `f` à lista de nomes.
    fn rewrite_tags(&self, tag: &str, f: impl Fn(Vec<String>) -> Vec<String>) -> Result<usize> {
        let mut touched = 0;
        for id in self.db.ids_with_tag(tag)? {
            let Some(mut item) = self.storage.load(id)? else {
                continue;
            };
            let names = f(item.tag_names().map(str::to_owned).collect());
            item.tags = names.into_iter().map(Tag::new).collect();
            self.add_item(&item)?; // não mexe em `updated_at`: mudar tag não é editar o conteúdo
            touched += 1;
        }
        Ok(touched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(&dir.path().join("vault"), &dir.path().join("chieko.db")).unwrap();
        (dir, v)
    }

    fn item(title: &str, content: &str, tags: &[&str]) -> KnowledgeItem {
        let mut it = KnowledgeItem::new(title, content);
        it.tags = tags.iter().map(|t| Tag::new(*t)).collect();
        it
    }

    #[test]
    fn add_get_search_list_delete() {
        let (_d, v) = vault();
        let a = item(
            "MCP Protocol",
            "Model Context Protocol sobre stdio",
            &["mcp"],
        );
        let b = item("SQLite", "FTS5 e WAL", &["db", "mcp"]);
        v.add_item(&a).unwrap();
        v.add_item(&b).unwrap();

        assert_eq!(v.get_item(a.id).unwrap().unwrap().title, "MCP Protocol");
        assert_eq!(v.search("Protocol", 10).unwrap().len(), 1);
        assert_eq!(
            v.search_by_tags(&["db".into(), "mcp".into()])
                .unwrap()
                .len(),
            2,
            "união sem repetir"
        );
        assert_eq!(v.list_items(0, 1).unwrap().len(), 1);
        assert!(v.delete_item(a.id).unwrap());
        assert!(v.get_item(a.id).unwrap().is_none());
        assert!(!v.delete_item(a.id).unwrap());
    }

    #[test]
    fn hostile_search_text_returns_results_instead_of_errors() {
        let (_d, v) = vault();
        v.add_item(&item("C++ e foo-bar", "conteúdo", &[])).unwrap();
        for q in ["C++", "foo-bar", "\"aberta", "AND", "(", ""] {
            assert!(v.search(q, 5).is_ok(), "{q:?}");
        }
        assert_eq!(v.search("foo-bar", 5).unwrap().len(), 1);
    }

    #[test]
    fn update_requires_existence_and_bumps_updated_at() {
        let (_d, v) = vault();
        let mut ghost = item("fantasma", "x", &[]);
        assert!(matches!(
            v.update_item(&mut ghost),
            Err(StoreError::NotFound { .. })
        ));

        let mut real = item("real", "x", &[]);
        v.add_item(&real).unwrap();
        let before = real.updated_at;
        real.content = "novo".into();
        v.update_item(&mut real).unwrap();
        assert!(real.updated_at >= before);
        assert_eq!(v.get_item(real.id).unwrap().unwrap().content, "novo");
        assert_eq!(v.search("novo", 5).unwrap().len(), 1);
    }

    #[test]
    fn reindex_rebuilds_search_from_the_vault_alone() {
        let (dir, v) = vault();
        let a = item("Alpha", "texto alfa", &["t"]);
        let b = item("Beta", "texto beta", &[]);
        v.add_item(&a).unwrap();
        v.add_item(&b).unwrap();
        // simula "perdi o banco": apaga o arquivo .db e reabre
        drop(v);
        for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
            if entry.file_name().to_string_lossy().starts_with("chieko.db") {
                std::fs::remove_file(entry.path()).unwrap();
            }
        }
        let v = Vault::open(&dir.path().join("vault"), &dir.path().join("chieko.db")).unwrap();
        assert!(v.search("alfa", 5).unwrap().is_empty());

        let report = v.reindex().unwrap();
        assert_eq!((report.indexed, report.removed), (2, 0));
        assert_eq!(v.search("alfa", 5).unwrap().len(), 1);
        assert_eq!(v.search_by_tags(&["t".into()]).unwrap().len(), 1);

        // idempotente
        assert_eq!(v.reindex().unwrap(), report);
    }

    #[test]
    fn reindex_removes_orphans_skips_foreign_names_and_keeps_unreadable() {
        let (_d, v) = vault();
        let keep = item("Keep", "k", &[]);
        let gone = item("Gone", "g", &[]);
        let broken = item("Broken", "b", &[]);
        for it in [&keep, &gone, &broken] {
            v.add_item(it).unwrap();
        }
        std::fs::remove_file(v.storage().path_for(gone.id)).unwrap();
        std::fs::write(v.storage().path_for(broken.id), "---\na: [1, 2\n---\nx").unwrap();
        std::fs::write(v.storage().root().join("minha-nota.md"), "# solta").unwrap();

        let report = v.reindex().unwrap();
        assert_eq!(report.indexed, 1);
        assert_eq!(report.removed, 1, "só o órfão");
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.failed.len(), 1);
        assert!(
            v.db().all_item_ids().unwrap().contains(&broken.id),
            "índice do ilegível preservado"
        );
    }

    #[test]
    fn listing_survives_one_unreadable_file_kb4() {
        let (_d, v) = vault();
        let good = item("Good", "g", &[]);
        let bad = item("Bad", "b", &[]);
        v.add_item(&good).unwrap();
        v.add_item(&bad).unwrap();
        std::fs::write(v.storage().path_for(bad.id), "---\n: : :\n  - [\n---\nx").unwrap();
        let ids: Vec<Uuid> = v
            .list_items(0, 10)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids, [good.id]);
    }

    #[test]
    fn merge_tags_rewrites_markdown_so_reindex_does_not_undo_it_kb7() {
        let (_d, v) = vault();
        let a = item("A", "x", &["old", "keep"]);
        let b = item("B", "x", &["old", "new"]);
        v.add_item(&a).unwrap();
        v.add_item(&b).unwrap();
        v.create_tag(&Tag {
            name: "new".into(),
            color: Some("blue".into()),
            description: None,
        })
        .unwrap();

        let dst = v.merge_tags("old", "new").unwrap();
        assert_eq!(dst.color.as_deref(), Some("blue"));

        let read_a = v.get_item(a.id).unwrap().unwrap();
        assert_eq!(
            read_a.tag_names().collect::<Vec<_>>(),
            ["new", "keep"],
            "ordem preservada, src→dst"
        );
        let read_b = v.get_item(b.id).unwrap().unwrap();
        assert_eq!(
            read_b.tag_names().collect::<Vec<_>>(),
            ["new"],
            "sem duplicar"
        );

        v.reindex().unwrap();
        assert!(v.search_by_tags(&["old".into()]).unwrap().is_empty());
        assert_eq!(v.search_by_tags(&["new".into()]).unwrap().len(), 2);
    }

    #[test]
    fn delete_tag_rewrites_markdown_too() {
        let (_d, v) = vault();
        let a = item("A", "x", &["tmp", "keep"]);
        v.add_item(&a).unwrap();
        assert!(v.delete_tag("tmp").unwrap());
        assert!(!v.delete_tag("tmp").unwrap());
        assert_eq!(
            v.get_item(a.id)
                .unwrap()
                .unwrap()
                .tag_names()
                .collect::<Vec<_>>(),
            ["keep"]
        );
        v.reindex().unwrap();
        assert!(v.search_by_tags(&["tmp".into()]).unwrap().is_empty());
    }

    #[test]
    fn merge_into_unregistered_tag_returns_a_plain_tag() {
        let (_d, v) = vault();
        v.add_item(&item("A", "x", &["old"])).unwrap();
        assert_eq!(v.merge_tags("old", "novo").unwrap(), Tag::new("novo"));
        assert_eq!(
            v.merge_tags("x", "x").unwrap(),
            Tag::new("x"),
            "src == dst é no-op"
        );
    }
}
