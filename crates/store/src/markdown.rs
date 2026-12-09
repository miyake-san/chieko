//! Vault Markdown (fonte da verdade — ADR-002): um arquivo `<uuid>.md` por item.
//!
//! Escrita: frontmatter com chaves ordenadas, datas **sempre entre aspas** e escrita atômica
//! (tmp + fsync + rename — KB-12). Leitura: tolerante (KB-4); um arquivo ruim vira erro **daquele**
//! arquivo, nunca da listagem.
//!
//! Compatibilidade com o Python (strangler): o frontmatter segue o formato legado; os campos
//! novos de `sources[]` (`id`, `author`, `accessed_at`…) são **aditivos** e ignorados por quem lê
//! só `title`/`url`.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

use chieko_core::{
    KnowledgeItem, Source, Tag,
    time::{format_ts, parse_ts},
};
use chrono::{DateTime, Utc};
use kit_frontmatter::{Document, string_list, wikilinks};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::error::{Result, StoreError};

/// Chaves que o Chieko controla; extras do usuário não podem colidir com elas (KB-6).
const RESERVED: &[&str] = &[
    "id",
    "title",
    "created_at",
    "updated_at",
    "tags",
    "sources",
    "summary",
];

/// Namespace dos UUIDs derivados (arquivos sem `id`, fontes sem `id`). Fixo para ser estável.
const DERIVED_NS: Uuid = Uuid::from_u128(0x6368_6965_6b6f_4000_8000_6b6e_6f77_6c64);

/// Armazenamento em arquivos.
#[derive(Debug, Clone)]
pub struct MarkdownStorage {
    root: PathBuf,
}

impl MarkdownStorage {
    /// Usa `root` como vault, criando-o se preciso.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(|e| StoreError::io(&root, e))?;
        Ok(Self { root })
    }

    /// Diretório do vault.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Caminho do arquivo de um item.
    #[must_use]
    pub fn path_for(&self, id: Uuid) -> PathBuf {
        self.root.join(format!("{id}.md"))
    }

    /// Grava o item de forma atômica.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn save(&self, item: &KnowledgeItem) -> Result<()> {
        write_atomic(&self.path_for(item.id), render(item).as_bytes())
    }

    /// Lê um item pelo id. `None` se o arquivo não existe.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] / [`StoreError::Parse`] daquele arquivo.
    pub fn load(&self, id: Uuid) -> Result<Option<KnowledgeItem>> {
        let path = self.path_for(id);
        match fs::read_to_string(&path) {
            Ok(text) => parse(&path, &text, mtime(&path)).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(StoreError::io(path, e)),
        }
    }

    /// Lê um arquivo qualquer do vault (usado pelo `reindex`).
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] / [`StoreError::Parse`].
    pub fn read_file(&self, path: &Path) -> Result<KnowledgeItem> {
        let text = fs::read_to_string(path).map_err(|e| StoreError::io(path, e))?;
        parse(path, &text, mtime(path))
    }

    /// Remove o arquivo. `true` se existia.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn delete(&self, id: Uuid) -> Result<bool> {
        let path = self.path_for(id);
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(StoreError::io(path, e)),
        }
    }

    /// Arquivos `*.md` do vault (não recursivo), em ordem alfabética.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn list_files(&self) -> Result<Vec<PathBuf>> {
        let entries = fs::read_dir(&self.root).map_err(|e| StoreError::io(&self.root, e))?;
        let mut files: Vec<PathBuf> = entries
            .filter_map(std::result::Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        Ok(files)
    }
}

/// Serializa o item no formato do vault.
#[must_use]
pub fn render(item: &KnowledgeItem) -> String {
    let mut meta = Map::new();
    meta.insert("id".into(), json!(item.id.to_string()));
    meta.insert("title".into(), json!(item.title));
    meta.insert("created_at".into(), json!(format_ts(item.created_at)));
    meta.insert("updated_at".into(), json!(format_ts(item.updated_at)));
    meta.insert(
        "tags".into(),
        Value::Array(item.tag_names().map(|n| json!(n)).collect()),
    );
    meta.insert(
        "sources".into(),
        Value::Array(item.sources.iter().map(source_to_json).collect()),
    );
    if let Some(summary) = item.summary.as_deref().filter(|s| !s.is_empty()) {
        meta.insert("summary".into(), json!(summary));
    }
    for (key, value) in &item.frontmatter {
        if !RESERVED.contains(&key.as_str()) {
            meta.insert(key.clone(), value.clone());
        }
    }
    kit_frontmatter::render(&Document {
        meta,
        body: item.content.clone(),
    })
}

fn source_to_json(source: &Source) -> Value {
    let mut map = Map::new();
    map.insert("id".into(), json!(source.id.to_string()));
    map.insert("title".into(), json!(source.title));
    if let Some(url) = &source.url {
        map.insert("url".into(), json!(url));
    }
    if let Some(author) = &source.author {
        map.insert("author".into(), json!(author));
    }
    map.insert("source_type".into(), json!(source.source_type));
    map.insert("accessed_at".into(), json!(format_ts(source.accessed_at)));
    if let Some(published) = source.published_at {
        map.insert("published_at".into(), json!(format_ts(published)));
    }
    Value::Object(map)
}

/// Interpreta o texto de um arquivo. `fallback_time` cobre `created_at`/`updated_at` ausentes.
///
/// # Errors
///
/// [`StoreError::Parse`] se o YAML for inválido.
pub fn parse(path: &Path, text: &str, fallback_time: DateTime<Utc>) -> Result<KnowledgeItem> {
    let doc = kit_frontmatter::parse(text).map_err(|e| StoreError::Parse {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    let mut meta = doc.meta;

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let id = resolve_id(stem, take_str(&mut meta, "id").as_deref());
    let title = take_str(&mut meta, "title")
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| stem.to_owned());
    let created_at = take_str(&mut meta, "created_at")
        .and_then(|s| parse_ts(&s))
        .unwrap_or(fallback_time);
    let updated_at = take_str(&mut meta, "updated_at")
        .and_then(|s| parse_ts(&s))
        .unwrap_or(fallback_time);
    let tags = meta
        .remove("tags")
        .map(|v| string_list(&v))
        .unwrap_or_default()
        .into_iter()
        .map(Tag::new)
        .collect();
    let summary = take_str(&mut meta, "summary").filter(|s| !s.is_empty());
    let sources = match meta.remove("sources") {
        Some(Value::Array(entries)) => entries
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| source_from_json(id, idx, entry, created_at))
            .collect(),
        _ => Vec::new(),
    };

    Ok(KnowledgeItem {
        id,
        title,
        wikilinks: wikilinks(&doc.body),
        content: doc.body,
        summary,
        tags,
        sources,
        created_at,
        updated_at,
        frontmatter: meta,
    })
}

/// O nome do arquivo manda (é por ele que o item é encontrado); sem UUID no nome, usa o `id` do
/// frontmatter e, em último caso, um UUIDv5 estável derivado do nome.
fn resolve_id(stem: &str, declared: Option<&str>) -> Uuid {
    if let Ok(id) = Uuid::parse_str(stem) {
        if declared
            .and_then(|d| Uuid::parse_str(d).ok())
            .is_some_and(|d| d != id)
        {
            tracing::warn!(
                file = stem,
                declared,
                "id do frontmatter difere do nome do arquivo; vale o nome"
            );
        }
        return id;
    }
    declared
        .and_then(|d| Uuid::parse_str(d).ok())
        .unwrap_or_else(|| Uuid::new_v5(&DERIVED_NS, stem.as_bytes()))
}

fn source_from_json(
    item_id: Uuid,
    idx: usize,
    entry: &Value,
    fallback: DateTime<Utc>,
) -> Option<Source> {
    let obj = entry.as_object()?; // só itens-mapa viram fonte (paridade com o Python)
    let text = |key: &str| obj.get(key).and_then(Value::as_str).map(str::to_owned);
    let time = |key: &str| text(key).and_then(|s| parse_ts(&s));
    let mut source = Source::new(text("title").unwrap_or_else(|| "Unknown".to_owned()));
    // Id determinístico: ler o mesmo arquivo duas vezes dá a mesma fonte (corrige o KB-5).
    source.id = text("id")
        .and_then(|s| Uuid::parse_str(&s).ok())
        .unwrap_or_else(|| Uuid::new_v5(&item_id, format!("source:{idx}").as_bytes()));
    source.url = text("url");
    source.author = text("author");
    source.source_type = text("source_type").unwrap_or_else(|| "web".to_owned());
    source.accessed_at = time("accessed_at").unwrap_or(fallback);
    source.published_at = time("published_at");
    Some(source)
}

fn take_str(meta: &mut Map<String, Value>, key: &str) -> Option<String> {
    match meta.remove(key)? {
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn mtime(path: &Path) -> DateTime<Utc> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map_or_else(|_| Utc::now(), |t: SystemTime| DateTime::<Utc>::from(t))
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Escreve em arquivo temporário no mesmo diretório, `fsync` e `rename` (atômico no POSIX).
fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("md.tmp-{}-{seq}", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        StoreError::io(path, e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> KnowledgeItem {
        let mut item = KnowledgeItem::new(
            "Guia de Rust",
            "# Guia\n\nVeja [[Ownership|own]] e [[Traits]].",
        );
        item.summary = Some("resumo".into());
        item.tags = vec![Tag::new("rust"), Tag::new("lang")];
        item.frontmatter.insert("autor".into(), json!("Ada"));
        item.frontmatter
            .insert("id".into(), json!("tentativa-de-sobrescrever")); // KB-6
        let mut src = Source::new("Rust Book");
        src.url = Some("https://doc.rust-lang.org/book/".into());
        src.author = Some("Klabnik".into());
        item.sources.push(src);
        item
    }

    #[test]
    fn round_trip_preserves_everything_we_persist() {
        let dir = tempfile::tempdir().unwrap();
        let storage = MarkdownStorage::new(dir.path()).unwrap();
        let item = sample();
        storage.save(&item).unwrap();

        let back = storage.load(item.id).unwrap().unwrap();
        assert_eq!(back.id, item.id);
        assert_eq!(back.title, item.title);
        assert_eq!(back.content, item.content);
        assert_eq!(back.summary, item.summary);
        assert_eq!(back.tag_names().collect::<Vec<_>>(), ["rust", "lang"]);
        assert_eq!(back.wikilinks, ["Ownership|own", "Traits"]);
        assert_eq!(back.created_at, item.created_at.with_nanosecond_trunc());
        assert_eq!(back.sources.len(), 1);
        let (a, b) = (&back.sources[0], &item.sources[0]);
        assert_eq!(
            (a.id, &a.title, &a.url, &a.author),
            (b.id, &b.title, &b.url, &b.author)
        );
        // extras ficam; a chave reservada NÃO foi sobrescrita (KB-6)
        assert_eq!(back.frontmatter.get("autor"), Some(&json!("Ada")));
        assert!(!back.frontmatter.contains_key("id"));
    }

    trait TruncNanos {
        fn with_nanosecond_trunc(self) -> Self;
    }
    impl TruncNanos for DateTime<Utc> {
        /// O formato do arquivo guarda microssegundos (como o Python).
        fn with_nanosecond_trunc(self) -> Self {
            parse_ts(&format_ts(self)).unwrap()
        }
    }

    #[test]
    fn written_file_has_quoted_dates_and_sorted_keys() {
        let text = render(&sample());
        assert!(
            text.starts_with("---\nautor: Ada\ncreated_at: \""),
            "{text}"
        );
        assert!(text.contains("updated_at: \""));
        let header = text
            .trim_start_matches("---\n")
            .split("\n---\n")
            .next()
            .unwrap();
        let keys: Vec<&str> = header
            .lines()
            .filter(|l| !l.starts_with(['-', ' ']))
            .filter_map(|l| l.split(':').next())
            .collect();
        assert_eq!(
            keys,
            [
                "autor",
                "created_at",
                "id",
                "sources",
                "summary",
                "tags",
                "title",
                "updated_at"
            ]
        );
        assert!(text.contains("\n---\n\n# Guia"));
    }

    #[test]
    fn written_file_is_readable_as_legacy_python_shape() {
        // O Python lê `sources[*].title/url` e `tags` como lista de nomes.
        let doc = kit_frontmatter::parse(&render(&sample())).unwrap();
        assert_eq!(doc.meta["tags"], json!(["rust", "lang"]));
        let first = &doc.meta["sources"][0];
        assert_eq!(first["title"], "Rust Book");
        assert_eq!(first["url"], "https://doc.rust-lang.org/book/");
    }

    fn parse_str(name: &str, text: &str) -> Result<KnowledgeItem> {
        parse(Path::new(name), text, parse_ts("2020-02-02").unwrap())
    }

    #[test]
    fn hand_authored_notes_do_not_crash_kb4() {
        let text = "---\ntitle: Nota à mão\ndate: 2024-01-01\ncreated_at: 2024-03-04\ntags: ai\nsources:\n- só texto\n- title: Fonte\n  url: https://x.org\nsummary:\n---\nCorpo [[A]]\n";
        let item = parse_str("nota.md", text).unwrap();
        assert_eq!(item.title, "Nota à mão");
        assert_eq!(
            item.tag_names().collect::<Vec<_>>(),
            ["ai"],
            "tags escalar não itera caracteres"
        );
        assert_eq!(
            item.created_at,
            parse_ts("2024-03-04").unwrap(),
            "data sem aspas aceita"
        );
        assert_eq!(
            item.updated_at,
            parse_ts("2020-02-02").unwrap(),
            "ausente → fallback (mtime)"
        );
        assert_eq!(
            item.sources.len(),
            1,
            "item não-mapa é ignorado, como no Python"
        );
        assert_eq!(item.sources[0].title, "Fonte");
        assert_eq!(item.summary, None, "summary nulo");
        assert_eq!(item.frontmatter.get("date"), Some(&json!("2024-01-01")));
        assert_eq!(item.wikilinks, ["A"]);
    }

    #[test]
    fn id_comes_from_file_name_then_frontmatter_then_stable_derivation() {
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        let by_name = parse_str(&format!("{id}.md"), &format!("---\nid: {other}\n---\nx")).unwrap();
        assert_eq!(by_name.id, id, "nome do arquivo manda");

        let by_meta = parse_str("livre.md", &format!("---\nid: {other}\n---\nx")).unwrap();
        assert_eq!(by_meta.id, other);

        let a = parse_str("livre.md", "sem frontmatter").unwrap();
        let b = parse_str("livre.md", "sem frontmatter").unwrap();
        assert_eq!(
            a.id, b.id,
            "derivado e estável (o Python gerava id novo a cada leitura)"
        );
        assert_ne!(a.id, parse_str("outro.md", "x").unwrap().id);
        assert_eq!(a.title, "livre", "título cai para o nome do arquivo");
    }

    #[test]
    fn source_ids_are_stable_across_reads() {
        let text = "---\nsources:\n- title: A\n- title: B\n---\nx";
        let first = parse_str("n.md", text).unwrap();
        let second = parse_str("n.md", text).unwrap();
        assert_eq!(first.sources[0].id, second.sources[0].id);
        assert_ne!(first.sources[0].id, first.sources[1].id);
    }

    #[test]
    fn invalid_yaml_fails_only_that_file() {
        let err = parse_str("ruim.md", "---\na: [1, 2\n---\nx").unwrap_err();
        assert!(matches!(err, StoreError::Parse { .. }));
    }

    #[test]
    fn list_load_delete_lifecycle_and_atomic_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let storage = MarkdownStorage::new(dir.path().join("novo/vault")).unwrap();
        let (a, b) = (sample(), KnowledgeItem::new("B", "b"));
        storage.save(&a).unwrap();
        storage.save(&b).unwrap();
        fs::write(storage.root().join("nao-e-nota.txt"), "x").unwrap();

        assert_eq!(
            storage.list_files().unwrap().len(),
            2,
            "só *.md; sem sobras de .tmp"
        );
        assert!(storage.load(Uuid::new_v4()).unwrap().is_none());
        assert!(storage.delete(a.id).unwrap());
        assert!(!storage.delete(a.id).unwrap());
        assert_eq!(storage.list_files().unwrap().len(), 1);
    }

    #[test]
    fn unicode_title_and_body_survive() {
        let dir = tempfile::tempdir().unwrap();
        let storage = MarkdownStorage::new(dir.path()).unwrap();
        let item = KnowledgeItem::new("知恵庫: ノート #1 \"aspas\"", "本文 — ação\n\n---\n\nfim");
        storage.save(&item).unwrap();
        let back = storage.load(item.id).unwrap().unwrap();
        assert_eq!(back.title, item.title);
        assert_eq!(back.content, item.content);
    }
}
