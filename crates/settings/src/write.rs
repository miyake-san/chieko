//! Escrita restrita a `llm.models` no arquivo de **usuário** (ADR-016 § Skeptical Review).
//!
//! - Só a chave `llm.models` é alterada; as demais chaves do documento são preservadas. O
//!   `serde_json` sem `preserve_order` (C5) regrava as chaves em ordem alfabética e não preserva
//!   comentários (o JSON estrito não os tem): limitação aceita na v1.
//! - **Escrita atômica:** arquivo temporário no mesmo diretório → `sync_all` → `rename`.
//! - **Proteção otimista:** a leitura devolve um [`UserSettingsSnapshot`] com o conteúdo exato
//!   lido. Antes de gravar (e de novo imediatamente antes do `rename`) o arquivo é relido; se o
//!   conteúdo mudou, nada é escrito e o resultado é [`SettingsError::ConcurrentModification`].
//!   A comparação é por **conteúdo** (bytes), equivalente a comparar um hash SHA-256 sem exigir
//!   uma dependência nova. Resta uma janela mínima entre a última checagem e o `rename`,
//!   comum a qualquer editor sem lock de arquivo.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};

use crate::load::{parse_document, read_bounded};
use crate::schema::{KEY_MODELS, KEY_PROVIDERS, ModelSettings, SettingsError, clean_token};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Conteúdo do arquivo de usuário no momento da leitura (base da proteção otimista).
#[derive(Clone)]
pub struct UserSettingsSnapshot {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
}

impl fmt::Debug for UserSettingsSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserSettingsSnapshot")
            .field("path", &self.path)
            .field("len", &self.bytes.as_ref().map(Vec::len))
            .finish()
    }
}

impl UserSettingsSnapshot {
    /// Lê o arquivo de usuário (ausente = snapshot de arquivo inexistente).
    ///
    /// # Errors
    ///
    /// [`SettingsError::Io`] / [`SettingsError::TooLarge`].
    pub fn read(path: impl Into<PathBuf>) -> Result<Self, SettingsError> {
        let path = path.into();
        let bytes = read_bounded(&path)?;
        Ok(Self { path, bytes })
    }

    /// Caminho do arquivo.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `true` se o arquivo existia na leitura.
    pub fn exists(&self) -> bool {
        self.bytes.is_some()
    }

    fn document(&self) -> Result<Map<String, Value>, SettingsError> {
        match &self.bytes {
            Some(bytes) => parse_document(&self.path, bytes),
            None => Ok(Map::new()),
        }
    }

    /// `llm.models` como escrito no arquivo (lista vazia se ausente).
    ///
    /// # Errors
    ///
    /// [`SettingsError::Json`] / [`SettingsError::InvalidSettings`].
    pub fn models(&self) -> Result<Vec<ModelSettings>, SettingsError> {
        match self.document()?.remove(KEY_MODELS) {
            None => Ok(Vec::new()),
            Some(value) => {
                serde_json::from_value(value).map_err(|e| SettingsError::InvalidSettings {
                    reason: format!(
                        "`{KEY_MODELS}` inválido: {}",
                        crate::schema::scrub_serde_message(&e.to_string())
                    ),
                })
            }
        }
    }

    fn matches_disk(&self) -> Result<bool, SettingsError> {
        Ok(read_bounded(&self.path)? == self.bytes)
    }
}

/// Substitui `llm.models` no arquivo de usuário (e só isso).
///
/// Valida as entradas (campos, ids únicos, provider definido em `llm.providers` **do próprio
/// arquivo de usuário**), confere que o arquivo não mudou desde `snapshot` e grava de forma
/// atômica. Devolve o novo snapshot, que permite encadear edições.
///
/// # Errors
///
/// - [`SettingsError::InvalidModel`] se alguma entrada é inválida (nada é escrito);
/// - [`SettingsError::ConcurrentModification`] se o conteúdo em disco difere do `snapshot`;
/// - [`SettingsError::Json`]/[`SettingsError::Io`] se o arquivo atual não é JSON válido ou a
///   escrita falha (o arquivo original permanece intacto).
pub fn write_models(
    snapshot: &UserSettingsSnapshot,
    models: &[ModelSettings],
) -> Result<UserSettingsSnapshot, SettingsError> {
    write_models_with_hook(snapshot, models, || {})
}

/// Igual a [`write_models`], mas chama `before_rename` entre a gravação do temporário e a
/// checagem final (permite testar uma modificação concorrente nessa janela).
pub(crate) fn write_models_with_hook(
    snapshot: &UserSettingsSnapshot,
    models: &[ModelSettings],
    before_rename: impl FnOnce(),
) -> Result<UserSettingsSnapshot, SettingsError> {
    let mut doc = snapshot.document()?;
    validate_against_user_providers(&doc, models)?;

    if !snapshot.matches_disk()? {
        return Err(SettingsError::ConcurrentModification);
    }

    let new_models = serde_json::to_value(models).map_err(|e| SettingsError::InvalidSettings {
        reason: format!("serializar `{KEY_MODELS}`: {e}"),
    })?;
    doc.insert(KEY_MODELS.to_owned(), new_models);
    let mut out = serde_json::to_vec_pretty(&Value::Object(doc)).map_err(|e| {
        SettingsError::InvalidSettings {
            reason: format!("serializar configurações: {e}"),
        }
    })?;
    out.push(b'\n');

    atomic_replace(snapshot, &out, before_rename)?;
    Ok(UserSettingsSnapshot {
        path: snapshot.path.clone(),
        bytes: Some(out),
    })
}

fn validate_against_user_providers(
    doc: &Map<String, Value>,
    models: &[ModelSettings],
) -> Result<(), SettingsError> {
    let providers: BTreeSet<&str> = doc
        .get(KEY_PROVIDERS)
        .and_then(Value::as_object)
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let mut seen = BTreeSet::new();
    for model in models {
        model.validate()?;
        if !seen.insert(model.id.as_str()) {
            return Err(SettingsError::InvalidModel {
                id: clean_token(&model.id),
                reason: "`id` duplicado".into(),
            });
        }
        if !providers.contains(model.provider.as_str()) {
            return Err(SettingsError::InvalidModel {
                id: clean_token(&model.id),
                reason: format!(
                    "provider `{}` não está definido em `{KEY_PROVIDERS}` do arquivo de usuário",
                    clean_token(&model.provider)
                ),
            });
        }
    }
    Ok(())
}

/// Remove o temporário ao sair de escopo, a menos que tenha sido promovido por `rename`.
struct TempFile {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn atomic_replace(
    snapshot: &UserSettingsSnapshot,
    content: &[u8],
    before_rename: impl FnOnce(),
) -> Result<(), SettingsError> {
    let path = snapshot.path.as_path();
    let io = |p: &Path, source| SettingsError::Io {
        path: p.to_path_buf(),
        source,
    };
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.json".to_owned());
    let tmp_path = dir.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let mut guard = TempFile {
        path: tmp_path.clone(),
        armed: true,
    };
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| io(&tmp_path, e))?;
        file.write_all(content).map_err(|e| io(&tmp_path, e))?;
        file.sync_all().map_err(|e| io(&tmp_path, e))?;
    }
    if let Ok(meta) = std::fs::metadata(path) {
        // preserva as permissões do arquivo existente; falha aqui não impede a escrita
        let _ = std::fs::set_permissions(&tmp_path, meta.permissions());
    }

    before_rename();
    if !snapshot.matches_disk()? {
        return Err(SettingsError::ConcurrentModification);
    }
    std::fs::rename(&tmp_path, path).map_err(|e| io(path, e))?;
    guard.armed = false;

    // Durabilidade do rename: melhor esforço (alguns sistemas de arquivos não permitem sync de
    // diretório); o conteúdo já está íntegro e sincronizado.
    if let Ok(dir_file) = std::fs::File::open(&dir) {
        let _ = dir_file.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::load_layered;
    use serde_json::json;

    fn user_file(dir: &Path) -> PathBuf {
        let path = dir.join("home").join("settings.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::to_vec_pretty(&json!({
                "$schema": "./s.json",
                "llm.providers": {"a": {"kind": "anthropic", "api_key": {"env": "A_KEY"}}},
                "llm.budget_micros": 42,
                "llm.models": [{"id": "old", "provider": "a", "model": "m0", "locality": "cloud"}]
            }))
            .unwrap(),
        )
        .unwrap();
        path
    }

    fn model(id: &str, name: &str) -> ModelSettings {
        let mut m = ModelSettings::new(id, "a", name);
        m.context_window = Some(1000);
        m
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn writes_only_models_and_preserves_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = user_file(dir.path());
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        assert_eq!(snap.models().unwrap().len(), 1);
        let next = write_models(&snap, &[model("n1", "m1"), model("n2", "m2")]).unwrap();

        let eff = load_layered(&path, None).unwrap();
        let ids: Vec<&str> = eff
            .settings
            .llm
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(ids, ["n1", "n2"]);
        assert_eq!(
            eff.settings.llm.budget_micros,
            Some(42),
            "outras chaves preservadas"
        );
        assert_eq!(eff.settings.schema.as_deref(), Some("./s.json"));
        assert!(eff.settings.llm.providers.contains_key("a"));
        assert!(leftovers(path.parent().unwrap()).is_empty());
        // o snapshot devolvido encadeia a próxima edição
        write_models(&next, &[model("n3", "m3")]).unwrap();
        assert_eq!(
            UserSettingsSnapshot::read(&path).unwrap().models().unwrap()[0].id,
            "n3"
        );
    }

    #[test]
    fn refuses_when_file_changed_since_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = user_file(dir.path());
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        // outro processo/editor altera o arquivo depois da leitura
        let external = json!({
            "llm.providers": {"a": {"kind": "anthropic", "api_key": {"env": "A_KEY"}}},
            "llm.budget_micros": 7
        });
        std::fs::write(&path, serde_json::to_vec(&external).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();

        let err = write_models(&snap, &[model("n1", "m1")]).unwrap_err();
        assert!(
            matches!(err, SettingsError::ConcurrentModification),
            "{err}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "arquivo intacto");
        assert!(leftovers(path.parent().unwrap()).is_empty());
    }

    #[test]
    fn second_writer_from_same_snapshot_loses() {
        let dir = tempfile::tempdir().unwrap();
        let path = user_file(dir.path());
        let snap_a = UserSettingsSnapshot::read(&path).unwrap();
        let snap_b = UserSettingsSnapshot::read(&path).unwrap();
        write_models(&snap_a, &[model("from-a", "m1")]).unwrap();
        let err = write_models(&snap_b, &[model("from-b", "m2")]).unwrap_err();
        assert!(matches!(err, SettingsError::ConcurrentModification));
        let ids: Vec<String> = UserSettingsSnapshot::read(&path)
            .unwrap()
            .models()
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["from-a"], "a escrita de A não foi perdida");
    }

    #[test]
    fn modification_between_temp_write_and_rename_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = user_file(dir.path());
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        let external = path.clone();
        let err = write_models_with_hook(&snap, &[model("n1", "m1")], || {
            std::fs::write(
                &external,
                serde_json::to_vec(&json!({"llm.providers": {}})).unwrap(),
            )
            .unwrap();
        })
        .unwrap_err();
        assert!(
            matches!(err, SettingsError::ConcurrentModification),
            "{err}"
        );
        let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            after,
            json!({"llm.providers": {}}),
            "conteúdo externo preservado"
        );
        assert!(
            leftovers(path.parent().unwrap()).is_empty(),
            "temporário removido"
        );
    }

    #[test]
    fn file_created_after_snapshot_of_missing_file_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("settings.json");
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        assert!(!snap.exists());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{}").unwrap();
        assert!(matches!(
            write_models(&snap, &[]),
            Err(SettingsError::ConcurrentModification)
        ));
    }

    #[test]
    fn creates_missing_file_and_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep").join("er").join("settings.json");
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        // sem providers no arquivo, qualquer modelo é recusado; lista vazia é aceita
        assert!(matches!(
            write_models(&snap, &[model("x", "m")]),
            Err(SettingsError::InvalidModel { .. })
        ));
        assert!(!path.exists());
        write_models(&snap, &[]).unwrap();
        assert!(path.exists());
    }

    #[test]
    fn invalid_entries_write_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = user_file(dir.path());
        let before = std::fs::read(&path).unwrap();
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        let mut zero = model("z", "m");
        zero.context_window = Some(0);
        for bad in [
            vec![model("dup", "m1"), model("dup", "m2")],
            vec![ModelSettings::new("p", "ghost", "m")],
            vec![ModelSettings::new("", "a", "m")],
            vec![ModelSettings::new("x", "a", "sk-abcdefghijklmnop")],
            vec![zero],
        ] {
            assert!(
                matches!(
                    write_models(&snap, &bad),
                    Err(SettingsError::InvalidModel { .. })
                ),
                "{bad:?}"
            );
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn corrupt_existing_file_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{ not json").unwrap();
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        assert!(matches!(
            write_models(&snap, &[]),
            Err(SettingsError::Json { .. })
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"{ not json");
    }

    #[test]
    fn snapshot_debug_does_not_dump_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = user_file(dir.path());
        let snap = UserSettingsSnapshot::read(&path).unwrap();
        let text = format!("{snap:?}");
        assert!(
            !text.contains("A_KEY") && !text.contains("anthropic"),
            "{text}"
        );
    }
}
