//! Cache SQLite do catálogo de modelos (ADR-016 § Decision, "Catalog cache").
//!
//! Arquivo próprio (`~/.chieko/cache/models.db` ou `$CHIEKO_CACHE_DIR/models.db`), **separado**
//! do `chieko.db` (C2). WAL + `busy_timeout = 5000` + `PRAGMA user_version = 1`; abrir um banco
//! com `user_version > 1` é recusado antes de qualquer DDL (fail-closed).
//!
//! - [`Catalog::refresh_provider`] troca todas as linhas de um provider numa única transação,
//!   só em caso de sucesso.
//! - [`Catalog::record_failure`] atualiza `catalog_fetch` (`ok = 0`, `error`) **sem tocar** em
//!   `catalog_models` (R6): o catálogo anterior continua consultável offline.
//! - O cache guarda apenas respostas já redigidas: `extra`, `price_hint`, nomes e mensagens de
//!   erro passam por `sanitize_value`/`redact_text` antes de gravar.
//! - `price_hint` é só sugestão e **nunca** alimenta o roteamento (unidade não confirmada).

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use kit_llm::{Capabilities, Lifecycle, ModelInfo, redact_text, sanitize_value};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, params_from_iter};
use serde_json::{Map, Value};

use crate::load::home_dir;
use crate::resolve::EnvSource;
use crate::schema::SettingsError;

/// Versão do esquema gravada em `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 1;

/// Variável que sobrescreve o diretório do cache.
pub const CACHE_DIR_ENV: &str = "CHIEKO_CACHE_DIR";

const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);
const MAX_ERROR_CHARS: usize = 500;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS catalog_fetch (
  provider_id TEXT PRIMARY KEY, fetched_at TEXT NOT NULL, ok INTEGER NOT NULL,
  error TEXT, model_count INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS catalog_models (
  provider_id TEXT NOT NULL, model_id TEXT NOT NULL, display_name TEXT,
  context_window INTEGER, max_output_tokens INTEGER, lifecycle TEXT NOT NULL DEFAULT 'unknown',
  declared_capabilities TEXT NOT NULL DEFAULT '{}',
  price_hint TEXT,
  extra TEXT NOT NULL DEFAULT '{}',
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (provider_id, model_id));
";

/// Caminho do cache: `$CHIEKO_CACHE_DIR/models.db` ou `~/.chieko/cache/models.db`.
///
/// # Errors
///
/// [`SettingsError::NoHomeDir`] sem override e sem `HOME`/`USERPROFILE`.
pub fn default_cache_path<E: EnvSource>(env: &E) -> Result<PathBuf, SettingsError> {
    if let Some(dir) = env
        .get(CACHE_DIR_ENV)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
    {
        return Ok(PathBuf::from(dir).join("models.db"));
    }
    Ok(home_dir(env, CACHE_DIR_ENV)?
        .join(".chieko")
        .join("cache")
        .join("models.db"))
}

/// Filtro de [`Catalog::query`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogFilter {
    /// Só este provider.
    pub provider: Option<String>,
    /// Substring (sem distinguir ASCII maiúsculas) no id ou no nome de exibição.
    pub contains: Option<String>,
    /// Inclui modelos `retired` (padrão: omitidos).
    pub include_retired: bool,
}

/// Um modelo do catálogo.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogModel {
    /// Provider (chave em `llm.providers`).
    pub provider_id: String,
    /// Id do modelo.
    pub model_id: String,
    /// Nome de exibição.
    pub display_name: Option<String>,
    /// Janela de contexto declarada pela listagem.
    pub context_window: Option<u32>,
    /// Teto de saída declarado.
    pub max_output_tokens: Option<u32>,
    /// Ciclo de vida declarado.
    pub lifecycle: Lifecycle,
    /// Capabilities que a API declarou (só oferecidas; não valem sem gravar nas configurações).
    pub declared_capabilities: Capabilities,
    /// Preço como a API devolveu (sugestão; nunca usado no roteamento).
    pub price_hint: Option<Value>,
    /// Demais campos, redigidos.
    pub extra: Map<String, Value>,
    /// Quando a linha foi gravada.
    pub fetched_at: DateTime<Utc>,
}

/// Estado do último fetch de um provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchStatus {
    /// Provider.
    pub provider_id: String,
    /// Instante da última tentativa (sucesso ou falha).
    pub fetched_at: DateTime<Utc>,
    /// `true` se a última tentativa teve sucesso.
    pub ok: bool,
    /// Erro redigido da última tentativa, se falhou.
    pub error: Option<String>,
    /// Modelos no catálogo deste provider.
    pub model_count: usize,
    /// Quando as linhas atuais foram gravadas (último sucesso); `None` sem linhas.
    pub last_success_at: Option<DateTime<Utc>>,
}

/// Cache SQLite do catálogo.
#[derive(Debug)]
pub struct Catalog {
    conn: Connection,
}

impl Catalog {
    /// Abre (criando arquivo e diretório) o cache.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Db`]/[`SettingsError::Io`]; [`SettingsError::CatalogVersion`] se
    /// `user_version > 1` (nada é alterado).
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SettingsError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|source| SettingsError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        Self::finish(conn)
    }

    /// Banco em memória (testes).
    ///
    /// # Errors
    ///
    /// [`SettingsError::Db`].
    pub fn open_in_memory() -> Result<Self, SettingsError> {
        Self::finish(Connection::open_in_memory()?)
    }

    fn finish(mut conn: Connection) -> Result<Self, SettingsError> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // Fail-closed ANTES de qualquer DDL: banco de versão futura não é tocado.
        let current: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if current > SCHEMA_VERSION {
            return Err(SettingsError::CatalogVersion {
                found: current,
                supported: SCHEMA_VERSION,
            });
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        if current < SCHEMA_VERSION {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(DDL)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    /// Substitui **todas** as linhas de `provider_id` por `models`, numa única transação, e
    /// marca o fetch como bem-sucedido. Devolve quantos modelos ficaram no catálogo
    /// (ids repetidos contam uma vez: vale o último). Se algo falhar, a transação é desfeita e
    /// o catálogo anterior permanece.
    ///
    /// # Errors
    ///
    /// [`SettingsError::InvalidCatalogInput`] (provider vazio) ou [`SettingsError::Db`].
    pub fn refresh_provider(
        &mut self,
        provider_id: &str,
        models: &[ModelInfo],
        fetched_at: DateTime<Utc>,
    ) -> Result<usize, SettingsError> {
        check_provider(provider_id)?;
        let stamp = stamp(fetched_at);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM catalog_models WHERE provider_id = ?1",
            params![provider_id],
        )?;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO catalog_models (provider_id, model_id, display_name, \
                 context_window, max_output_tokens, lifecycle, declared_capabilities, price_hint, \
                 extra, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for model in models {
                let declared = serde_json::to_string(&model.declared).map_err(json_to_input)?;
                let price = match &model.price_hint {
                    Some(value) => {
                        Some(serde_json::to_string(&sanitize_value(value)).map_err(json_to_input)?)
                    }
                    None => None,
                };
                let extra =
                    serde_json::to_string(&sanitize_value(&Value::Object(model.extra.clone())))
                        .map_err(json_to_input)?;
                insert.execute(params![
                    provider_id,
                    model.id.as_str(),
                    model
                        .display_name
                        .as_deref()
                        .map(|name| redact_text(name, &[])),
                    model.context_window,
                    model.max_output_tokens,
                    lifecycle_str(model.lifecycle),
                    declared,
                    price,
                    extra,
                    stamp,
                ])?;
            }
        }
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM catalog_models WHERE provider_id = ?1",
            params![provider_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO catalog_fetch (provider_id, fetched_at, ok, error, model_count) \
             VALUES (?1, ?2, 1, NULL, ?3) \
             ON CONFLICT(provider_id) DO UPDATE SET fetched_at = excluded.fetched_at, ok = 1, \
             error = NULL, model_count = excluded.model_count",
            params![provider_id, stamp, count],
        )?;
        tx.commit()?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Registra uma falha de refresh (`ok = 0`, `error` redigido) **preservando** as linhas
    /// antigas de `catalog_models` (R6). `model_count` continua refletindo o que há no cache.
    ///
    /// # Errors
    ///
    /// [`SettingsError::InvalidCatalogInput`] (provider vazio) ou [`SettingsError::Db`].
    pub fn record_failure(
        &mut self,
        provider_id: &str,
        error: &str,
        fetched_at: DateTime<Utc>,
    ) -> Result<(), SettingsError> {
        check_provider(provider_id)?;
        let error: String = redact_text(error, &[])
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_ERROR_CHARS)
            .collect();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM catalog_models WHERE provider_id = ?1",
            params![provider_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO catalog_fetch (provider_id, fetched_at, ok, error, model_count) \
             VALUES (?1, ?2, 0, ?3, ?4) \
             ON CONFLICT(provider_id) DO UPDATE SET fetched_at = excluded.fetched_at, ok = 0, \
             error = excluded.error, model_count = excluded.model_count",
            params![provider_id, stamp(fetched_at), error, count],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Consulta o cache (sem rede), ordenado por provider e id.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Db`].
    pub fn query(&self, filter: &CatalogFilter) -> Result<Vec<CatalogModel>, SettingsError> {
        let mut sql = String::from(
            "SELECT provider_id, model_id, display_name, context_window, max_output_tokens, \
             lifecycle, declared_capabilities, price_hint, extra, fetched_at \
             FROM catalog_models WHERE 1 = 1",
        );
        let mut args: Vec<String> = Vec::new();
        if let Some(provider) = &filter.provider {
            args.push(provider.clone());
            sql.push_str(&format!(" AND provider_id = ?{}", args.len()));
        }
        if let Some(text) = filter.contains.as_deref().filter(|t| !t.is_empty()) {
            args.push(text.to_owned());
            let n = args.len();
            sql.push_str(&format!(
                " AND (instr(lower(model_id), lower(?{n})) > 0 \
                 OR instr(lower(COALESCE(display_name, '')), lower(?{n})) > 0)"
            ));
        }
        if !filter.include_retired {
            sql.push_str(" AND lifecycle <> 'retired'");
        }
        sql.push_str(" ORDER BY provider_id, model_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), |row| {
            Ok(RawRow {
                provider_id: row.get(0)?,
                model_id: row.get(1)?,
                display_name: row.get(2)?,
                context_window: row.get(3)?,
                max_output_tokens: row.get(4)?,
                lifecycle: row.get(5)?,
                declared: row.get(6)?,
                price_hint: row.get(7)?,
                extra: row.get(8)?,
                fetched_at: row.get(9)?,
            })
        })?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(raw?.into_model()?);
        }
        Ok(out)
    }

    /// Janela de contexto declarada pela listagem para `(provider, model)`, se existir e for > 0.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Db`].
    pub fn context_window(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Result<Option<u32>, SettingsError> {
        let value: Option<Option<i64>> = self
            .conn
            .query_row(
                "SELECT context_window FROM catalog_models WHERE provider_id = ?1 AND model_id = ?2",
                params![provider_id, model_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value
            .flatten()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0))
    }

    /// Estado do último fetch de um provider (`None` se nunca houve tentativa).
    ///
    /// # Errors
    ///
    /// [`SettingsError::Db`] ou [`SettingsError::InvalidCatalogInput`] (data corrompida).
    pub fn fetch_status(&self, provider_id: &str) -> Result<Option<FetchStatus>, SettingsError> {
        let row: Option<(String, i64, Option<String>, i64)> = self
            .conn
            .query_row(
                "SELECT fetched_at, ok, error, model_count FROM catalog_fetch WHERE provider_id = ?1",
                params![provider_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((fetched_at, ok, error, count)) = row else {
            return Ok(None);
        };
        let last_success: Option<String> = self.conn.query_row(
            "SELECT MAX(fetched_at) FROM catalog_models WHERE provider_id = ?1",
            params![provider_id],
            |row| row.get(0),
        )?;
        Ok(Some(FetchStatus {
            provider_id: provider_id.to_owned(),
            fetched_at: parse_stamp(&fetched_at)?,
            ok: ok != 0,
            error,
            model_count: usize::try_from(count).unwrap_or(0),
            last_success_at: last_success.as_deref().map(parse_stamp).transpose()?,
        }))
    }

    /// `true` se o provider precisa de refresh: nunca buscado, última tentativa falhou ou a
    /// última tentativa bem-sucedida tem `ttl_hours` ou mais.
    ///
    /// # Errors
    ///
    /// Os de [`Catalog::fetch_status`].
    pub fn is_stale(
        &self,
        provider_id: &str,
        ttl_hours: u32,
        now: DateTime<Utc>,
    ) -> Result<bool, SettingsError> {
        Ok(match self.fetch_status(provider_id)? {
            None => true,
            Some(status) if !status.ok => true,
            Some(status) => {
                now.signed_duration_since(status.fetched_at)
                    >= chrono::Duration::hours(i64::from(ttl_hours))
            }
        })
    }
}

struct RawRow {
    provider_id: String,
    model_id: String,
    display_name: Option<String>,
    context_window: Option<i64>,
    max_output_tokens: Option<i64>,
    lifecycle: String,
    declared: String,
    price_hint: Option<String>,
    extra: String,
    fetched_at: String,
}

impl RawRow {
    fn into_model(self) -> Result<CatalogModel, SettingsError> {
        let corrupt =
            |what: &str| SettingsError::InvalidCatalogInput(format!("linha corrompida ({what})"));
        let extra = match serde_json::from_str::<Value>(&self.extra) {
            Ok(Value::Object(map)) => map,
            _ => return Err(corrupt("extra")),
        };
        Ok(CatalogModel {
            provider_id: self.provider_id,
            model_id: self.model_id,
            display_name: self.display_name,
            context_window: self.context_window.and_then(|n| u32::try_from(n).ok()),
            max_output_tokens: self.max_output_tokens.and_then(|n| u32::try_from(n).ok()),
            lifecycle: Lifecycle::parse(&self.lifecycle),
            declared_capabilities: serde_json::from_str(&self.declared)
                .map_err(|_| corrupt("declared_capabilities"))?,
            price_hint: self
                .price_hint
                .map(|text| serde_json::from_str(&text))
                .transpose()
                .map_err(|_| corrupt("price_hint"))?,
            extra,
            fetched_at: parse_stamp(&self.fetched_at)?,
        })
    }
}

fn lifecycle_str(lifecycle: Lifecycle) -> &'static str {
    match lifecycle {
        Lifecycle::Active => "active",
        Lifecycle::Deprecated => "deprecated",
        Lifecycle::Retired => "retired",
        Lifecycle::Unknown => "unknown",
    }
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_stamp(text: &str) -> Result<DateTime<Utc>, SettingsError> {
    DateTime::parse_from_rfc3339(text)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|_| SettingsError::InvalidCatalogInput("data corrompida no cache".into()))
}

fn check_provider(provider_id: &str) -> Result<(), SettingsError> {
    if provider_id.trim().is_empty() {
        Err(SettingsError::InvalidCatalogInput(
            "provider_id vazio".into(),
        ))
    } else {
        Ok(())
    }
}

fn json_to_input(error: serde_json::Error) -> SettingsError {
    SettingsError::InvalidCatalogInput(format!("serializar linha: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MapEnv;
    use kit_llm::Support;
    use serde_json::json;

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap()
    }

    fn info(id: &str) -> ModelInfo {
        let mut m = ModelInfo::new("whatever", id);
        m.display_name = Some(format!("Nome {id}"));
        m.context_window = Some(200_000);
        m.max_output_tokens = Some(8_000);
        m.lifecycle = Lifecycle::Active;
        m.declared.tool_calling = Support::Supported;
        m.price_hint = Some(json!({"prompt": "0.000003"}));
        m.extra.insert("owned_by".into(), json!("acme"));
        m
    }

    fn ids(models: &[CatalogModel]) -> Vec<String> {
        models
            .iter()
            .map(|m| format!("{}/{}", m.provider_id, m.model_id))
            .collect()
    }

    fn pragma(cat: &Catalog, name: &str) -> i64 {
        cat.conn
            .pragma_query_value(None, name, |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn open_sets_wal_busy_timeout_and_user_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache").join("models.db");
        let cat = Catalog::open(&path).unwrap();
        assert_eq!(pragma(&cat, "user_version"), 1);
        assert_eq!(pragma(&cat, "busy_timeout"), 5000);
        let mode: String = cat
            .conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let tables: Vec<String> = {
            let mut stmt = cat
                .conn
                .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(tables, ["catalog_fetch", "catalog_models"]);
        drop(cat);
        // reabrir é idempotente
        Catalog::open(&path).unwrap();
    }

    #[test]
    fn newer_user_version_is_refused_without_touching_the_db() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let err = Catalog::open(&path).unwrap_err();
        assert!(
            matches!(
                err,
                SettingsError::CatalogVersion {
                    found: 2,
                    supported: 1
                }
            ),
            "{err}"
        );
        let conn = Connection::open(&path).unwrap();
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0, "nenhum DDL executado");
    }

    #[test]
    fn refresh_replaces_provider_rows_atomically() {
        let mut cat = Catalog::open_in_memory().unwrap();
        assert_eq!(
            cat.refresh_provider("anthropic", &[info("a"), info("b")], at(0))
                .unwrap(),
            2
        );
        cat.refresh_provider("openai", &[info("x")], at(0)).unwrap();
        // novo refresh do anthropic: some "a", entra "c"; openai intocado
        assert_eq!(
            cat.refresh_provider("anthropic", &[info("b"), info("c")], at(60))
                .unwrap(),
            2
        );
        let all = cat.query(&CatalogFilter::default()).unwrap();
        assert_eq!(ids(&all), ["anthropic/b", "anthropic/c", "openai/x"]);
        let b = &all[0];
        assert_eq!(b.display_name.as_deref(), Some("Nome b"));
        assert_eq!(b.context_window, Some(200_000));
        assert_eq!(b.max_output_tokens, Some(8_000));
        assert_eq!(b.lifecycle, Lifecycle::Active);
        assert_eq!(b.declared_capabilities.tool_calling, Support::Supported);
        assert_eq!(b.declared_capabilities.json_mode, Support::Unknown);
        assert_eq!(b.price_hint, Some(json!({"prompt": "0.000003"})));
        assert_eq!(b.extra.get("owned_by"), Some(&json!("acme")));
        assert_eq!(b.fetched_at, at(60));
        let st = cat.fetch_status("anthropic").unwrap().unwrap();
        assert!(st.ok && st.error.is_none());
        assert_eq!((st.model_count, st.fetched_at), (2, at(60)));
        // duplicados no mesmo refresh contam uma vez
        assert_eq!(
            cat.refresh_provider("dup", &[info("m"), info("m")], at(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn failed_refresh_keeps_old_rows_and_records_the_error() {
        let mut cat = Catalog::open_in_memory().unwrap();
        cat.refresh_provider("anthropic", &[info("a"), info("b")], at(0))
            .unwrap();
        cat.record_failure(
            "anthropic",
            "falha de transporte: timeout com sk-abcdefghijklmnopqrstu no meio",
            at(300),
        )
        .unwrap();

        let rows = cat
            .query(&CatalogFilter {
                provider: Some("anthropic".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            ids(&rows),
            ["anthropic/a", "anthropic/b"],
            "catálogo antigo preservado"
        );
        assert!(rows.iter().all(|r| r.fetched_at == at(0)));
        let st = cat.fetch_status("anthropic").unwrap().unwrap();
        assert!(!st.ok);
        assert_eq!(st.model_count, 2);
        assert_eq!(st.fetched_at, at(300));
        assert_eq!(st.last_success_at, Some(at(0)));
        let error = st.error.unwrap();
        assert!(
            error.contains("timeout") && !error.contains("abcdefghijklmnopqrstu"),
            "{error}"
        );

        // sucesso posterior limpa o erro
        cat.refresh_provider("anthropic", &[info("z")], at(600))
            .unwrap();
        let st = cat.fetch_status("anthropic").unwrap().unwrap();
        assert!(st.ok && st.error.is_none() && st.model_count == 1);
    }

    #[test]
    fn failure_before_any_success_creates_status_without_rows() {
        let mut cat = Catalog::open_in_memory().unwrap();
        assert_eq!(cat.fetch_status("p").unwrap(), None);
        cat.record_failure("p", "boom", at(0)).unwrap();
        let st = cat.fetch_status("p").unwrap().unwrap();
        assert!(!st.ok && st.model_count == 0 && st.last_success_at.is_none());
        assert!(cat.query(&CatalogFilter::default()).unwrap().is_empty());
    }

    #[test]
    fn refresh_failure_midway_rolls_back_to_the_previous_catalog() {
        let mut cat = Catalog::open_in_memory().unwrap();
        cat.refresh_provider("p", &[info("old")], at(0)).unwrap();
        // força falha no meio da transação (um trigger aborta o INSERT de "bad", depois do DELETE)
        cat.conn
            .execute_batch(
                "CREATE TRIGGER boom BEFORE INSERT ON catalog_models \
             WHEN NEW.model_id = 'bad' BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )
            .unwrap();
        let err = cat
            .refresh_provider("p", &[info("new"), info("bad")], at(60))
            .unwrap_err();
        assert!(matches!(err, SettingsError::Db(_)), "{err}");
        let rows = cat.query(&CatalogFilter::default()).unwrap();
        assert_eq!(ids(&rows), ["p/old"], "DELETE desfeito");
        let st = cat.fetch_status("p").unwrap().unwrap();
        assert_eq!(st.fetched_at, at(0));
    }

    #[test]
    fn query_filters_provider_substring_and_retired() {
        let mut cat = Catalog::open_in_memory().unwrap();
        let mut retired = info("claude-old");
        retired.lifecycle = Lifecycle::Retired;
        let mut deprecated = info("claude-mid");
        deprecated.lifecycle = Lifecycle::Deprecated;
        let mut shown = info("gpt-x");
        shown.display_name = Some("Super CLAUDE-like".into());
        cat.refresh_provider(
            "anthropic",
            &[retired, deprecated, info("claude-new")],
            at(0),
        )
        .unwrap();
        cat.refresh_provider("openai", &[shown, info("o-mini")], at(0))
            .unwrap();

        let q = |f: CatalogFilter| ids(&cat.query(&f).unwrap());
        assert_eq!(
            q(CatalogFilter::default()),
            [
                "anthropic/claude-mid",
                "anthropic/claude-new",
                "openai/gpt-x",
                "openai/o-mini"
            ]
        );
        assert_eq!(
            q(CatalogFilter {
                include_retired: true,
                ..Default::default()
            })
            .len(),
            5
        );
        assert_eq!(
            q(CatalogFilter {
                provider: Some("openai".into()),
                ..Default::default()
            }),
            ["openai/gpt-x", "openai/o-mini"]
        );
        // substring em id OU nome, sem distinguir caixa
        assert_eq!(
            q(CatalogFilter {
                contains: Some("CLAUDE".into()),
                ..Default::default()
            }),
            [
                "anthropic/claude-mid",
                "anthropic/claude-new",
                "openai/gpt-x"
            ]
        );
        assert_eq!(
            q(CatalogFilter {
                provider: Some("openai".into()),
                contains: Some("mini".into()),
                include_retired: true,
            }),
            ["openai/o-mini"]
        );
        assert!(
            q(CatalogFilter {
                contains: Some("zzz".into()),
                ..Default::default()
            })
            .is_empty()
        );
        // % e _ são literais (sem LIKE)
        assert!(
            q(CatalogFilter {
                contains: Some("%".into()),
                ..Default::default()
            })
            .is_empty()
        );
    }

    #[test]
    fn context_window_lookup() {
        let mut cat = Catalog::open_in_memory().unwrap();
        let mut zero = info("zero");
        zero.context_window = Some(0);
        let mut none = info("none");
        none.context_window = None;
        cat.refresh_provider("p", &[info("m"), zero, none], at(0))
            .unwrap();
        assert_eq!(cat.context_window("p", "m").unwrap(), Some(200_000));
        assert_eq!(cat.context_window("p", "zero").unwrap(), None);
        assert_eq!(cat.context_window("p", "none").unwrap(), None);
        assert_eq!(cat.context_window("p", "ghost").unwrap(), None);
    }

    #[test]
    fn staleness_follows_ttl_and_failures() {
        let mut cat = Catalog::open_in_memory().unwrap();
        assert!(cat.is_stale("p", 24, at(0)).unwrap(), "nunca buscado");
        cat.refresh_provider("p", &[info("m")], at(0)).unwrap();
        assert!(!cat.is_stale("p", 24, at(3600)).unwrap());
        assert!(cat.is_stale("p", 24, at(24 * 3600)).unwrap());
        assert!(cat.is_stale("p", 0, at(0)).unwrap());
        cat.record_failure("p", "x", at(10)).unwrap();
        assert!(
            cat.is_stale("p", 24, at(11)).unwrap(),
            "falha = precisa de refresh"
        );
    }

    #[test]
    fn secrets_are_redacted_before_hitting_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.db");
        let mut cat = Catalog::open(&path).unwrap();
        let mut leaky = info("m");
        leaky.display_name = Some("chave sk-abcdefghijklmnopqrstu aqui".into());
        leaky
            .extra
            .insert("authorization".into(), json!("Bearer abcdefghijkl"));
        leaky
            .extra
            .insert("note".into(), json!("token sk-zyxwvutsrqponmlkjihg"));
        cat.refresh_provider("p", &[leaky], at(0)).unwrap();
        cat.record_failure("p", "401 sk-abcdefghijklmnopqrstu", at(1))
            .unwrap();
        drop(cat);
        for file in ["models.db", "models.db-wal"] {
            if let Ok(bytes) = std::fs::read(dir.path().join(file)) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(!text.contains("abcdefghijklmnopqrstu"), "{file}");
                assert!(!text.contains("zyxwvutsrqponmlkjihg"), "{file}");
                assert!(!text.contains("abcdefghijkl\""), "{file}");
            }
        }
    }

    #[test]
    fn empty_provider_id_is_refused() {
        let mut cat = Catalog::open_in_memory().unwrap();
        assert!(matches!(
            cat.refresh_provider(" ", &[], at(0)),
            Err(SettingsError::InvalidCatalogInput(_))
        ));
        assert!(matches!(
            cat.record_failure("", "x", at(0)),
            Err(SettingsError::InvalidCatalogInput(_))
        ));
    }

    #[test]
    fn cache_path_from_env() {
        let env = MapEnv::new([("HOME", "/h")]);
        assert_eq!(
            default_cache_path(&env).unwrap(),
            PathBuf::from("/h/.chieko/cache/models.db")
        );
        let env = MapEnv::new([("HOME", "/h"), (CACHE_DIR_ENV, "/c")]);
        assert_eq!(
            default_cache_path(&env).unwrap(),
            PathBuf::from("/c/models.db")
        );
    }
}
