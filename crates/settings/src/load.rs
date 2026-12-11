//! Leitura em camadas (ADR-016 § Decision, "Files and precedence").
//!
//! Precedência (menor → maior): padrões embutidos < arquivo de usuário
//! (`$CHIEKO_SETTINGS_PATH`, senão `~/.chieko/settings.json`) < arquivo de workspace
//! (`./.chieko/settings.json` no diretório atual, sem subir diretórios). As flags de CLI ficam
//! com o chamador.
//!
//! - Objetos fazem merge chave a chave; arrays (`llm.models`) são **substituídos** pela camada
//!   superior; escalares também.
//! - **Fail-closed (R5):** se o arquivo de workspace contiver `llm.providers` ou qualquer
//!   redefinição de endpoint/provider (`base_url`, `api_key`, `allow_loopback`,
//!   `allow_private_hosts`, `preset`, `providers`), a leitura é recusada com
//!   [`SettingsError::WorkspaceForbidden`] antes de qualquer merge.
//! - Cada valor efetivo guarda sua origem ([`SettingOrigin`]).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::resolve::EnvSource;
use crate::schema::{
    KEY_BUDGET_MICROS, KEY_CATALOG_TTL_HOURS, KEY_MAX_OUTPUT_TOKENS, KEY_MODELS, KEY_PRIVACY,
    KEY_PROVIDERS, SettingOrigin, Settings, SettingsError, scrub_serde_message,
};

/// Variável que sobrescreve o caminho do arquivo de usuário.
pub const SETTINGS_PATH_ENV: &str = "CHIEKO_SETTINGS_PATH";

/// Tamanho máximo aceito para um arquivo de configurações.
pub const MAX_SETTINGS_BYTES: u64 = 1 << 20;

/// Nomes de chave que redefinem provider/endpoint: proibidos em qualquer profundidade no
/// arquivo de workspace.
const WORKSPACE_FORBIDDEN_KEYS: [&str; 6] = [
    "providers",
    "base_url",
    "api_key",
    "allow_loopback",
    "allow_private_hosts",
    "preset",
];

/// Configurações efetivas: valores mesclados e a origem de cada um.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveSettings {
    /// Valores mesclados e validados.
    pub settings: Settings,
    /// Arquivo de usuário considerado (pode não existir).
    pub user_path: PathBuf,
    /// Arquivo de workspace lido (`None` se não existe ou é o mesmo arquivo do usuário).
    pub workspace_path: Option<PathBuf>,
    origins: BTreeMap<String, SettingOrigin>,
}

impl EffectiveSettings {
    /// Origem de um caminho pontuado (`llm.privacy`, `llm.providers.anthropic.kind`…).
    ///
    /// Folha escrita por arquivo → sua origem; nó intermediário → a maior origem entre os
    /// descendentes; descendente de um array/escalar → origem do ancestral; senão `Default`.
    pub fn origin_of(&self, path: &str) -> SettingOrigin {
        if let Some(origin) = self.origins.get(path) {
            return *origin;
        }
        let prefix = format!("{path}.");
        let descendants = self
            .origins
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(_, origin)| *origin)
            .max();
        if let Some(origin) = descendants {
            return origin;
        }
        self.origins
            .iter()
            .filter(|(key, _)| path.starts_with(&format!("{key}.")))
            .map(|(_, origin)| *origin)
            .max()
            .unwrap_or(SettingOrigin::Default)
    }

    /// Origem de cada caminho (folha) escrito por algum arquivo.
    pub fn origins(&self) -> &BTreeMap<String, SettingOrigin> {
        &self.origins
    }

    /// Origem das seis chaves de topo conhecidas, inclusive as que ficaram no padrão
    /// (base de `chieko models show`, R9).
    pub fn field_origins(&self) -> Vec<(&'static str, SettingOrigin)> {
        [
            KEY_PROVIDERS,
            KEY_MODELS,
            KEY_PRIVACY,
            KEY_BUDGET_MICROS,
            KEY_MAX_OUTPUT_TOKENS,
            KEY_CATALOG_TTL_HOURS,
        ]
        .into_iter()
        .map(|key| (key, self.origin_of(key)))
        .collect()
    }
}

/// Diretório pessoal: `HOME`, senão `USERPROFILE`.
///
/// # Errors
///
/// [`SettingsError::NoHomeDir`] se nenhum estiver definido.
pub fn home_dir<E: EnvSource>(
    env: &E,
    override_var: &'static str,
) -> Result<PathBuf, SettingsError> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(|name| env.get(name))
        .map(|v| v.trim().to_owned())
        .find(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or(SettingsError::NoHomeDir { var: override_var })
}

/// Caminho do arquivo de usuário: `$CHIEKO_SETTINGS_PATH` ou `~/.chieko/settings.json`.
///
/// # Errors
///
/// [`SettingsError::NoHomeDir`] sem override e sem `HOME`/`USERPROFILE`.
pub fn user_settings_path<E: EnvSource>(env: &E) -> Result<PathBuf, SettingsError> {
    if let Some(path) = env
        .get(SETTINGS_PATH_ENV)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
    {
        return Ok(PathBuf::from(path));
    }
    Ok(home_dir(env, SETTINGS_PATH_ENV)?
        .join(".chieko")
        .join("settings.json"))
}

/// Caminho do arquivo de workspace: `<cwd>/.chieko/settings.json` (sem subir diretórios).
pub fn workspace_settings_path(cwd: &Path) -> PathBuf {
    cwd.join(".chieko").join("settings.json")
}

/// Carrega user + workspace usando o ambiente e o diretório atual informados.
///
/// # Errors
///
/// Veja [`load_layered`] e [`user_settings_path`].
pub fn load<E: EnvSource>(env: &E, cwd: &Path) -> Result<EffectiveSettings, SettingsError> {
    let user = user_settings_path(env)?;
    let workspace = workspace_settings_path(cwd);
    load_layered(&user, Some(&workspace))
}

/// Carrega e mescla as camadas. Arquivos ausentes contam como camada vazia.
///
/// Se o arquivo de workspace for o mesmo arquivo do usuário (por exemplo, `cwd = $HOME`), a
/// camada de workspace é ignorada, em vez de tratar o arquivo do usuário como workspace.
///
/// # Errors
///
/// [`SettingsError::WorkspaceForbidden`] (workspace com provider/endpoint),
/// [`SettingsError::Json`]/[`SettingsError::Io`]/[`SettingsError::TooLarge`] na leitura e os
/// erros de validação de [`Settings::from_map`].
pub fn load_layered(
    user_path: &Path,
    workspace_path: Option<&Path>,
) -> Result<EffectiveSettings, SettingsError> {
    let user_doc = match read_bounded(user_path)? {
        Some(bytes) => parse_document(user_path, &bytes)?,
        None => Map::new(),
    };

    let mut workspace_used = None;
    let mut workspace_doc = Map::new();
    if let Some(path) = workspace_path
        && !same_file(user_path, path)
        && let Some(bytes) = read_bounded(path)?
    {
        workspace_doc = parse_document(path, &bytes)?;
        if let Some(key) = find_forbidden_key(&workspace_doc) {
            return Err(SettingsError::WorkspaceForbidden { key });
        }
        workspace_used = Some(path.to_path_buf());
    }

    let mut merged = Map::new();
    let mut origins = BTreeMap::new();
    merge_layer(&mut merged, user_doc, SettingOrigin::User, "", &mut origins);
    merge_layer(
        &mut merged,
        workspace_doc,
        SettingOrigin::Workspace,
        "",
        &mut origins,
    );
    let settings = Settings::from_map(merged)?;
    Ok(EffectiveSettings {
        settings,
        user_path: user_path.to_path_buf(),
        workspace_path: workspace_used,
        origins,
    })
}

// ───────────────────────── leitura de arquivo ─────────────────────────

/// Lê o arquivo (limite [`MAX_SETTINGS_BYTES`]); `None` se não existe.
pub(crate) fn read_bounded(path: &Path) -> Result<Option<Vec<u8>>, SettingsError> {
    let io = |source| SettingsError::Io {
        path: path.to_path_buf(),
        source,
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err(SettingsError::TooLarge {
            path: path.to_path_buf(),
            limit: MAX_SETTINGS_BYTES,
        });
    }
    Ok(Some(bytes))
}

/// Interpreta os bytes como um objeto JSON (vazio/só espaços = objeto vazio).
pub(crate) fn parse_document(
    path: &Path,
    bytes: &[u8],
) -> Result<Map<String, Value>, SettingsError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| SettingsError::Json {
        path: path.to_path_buf(),
        message: scrub_serde_message(&e.to_string()),
    })?;
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(SettingsError::Json {
            path: path.to_path_buf(),
            message: "a raiz deve ser um objeto JSON".into(),
        }),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

// ───────────────────────── workspace fail-closed ─────────────────────────

/// Primeira chave (caminho pontuado) que redefine provider/endpoint, em qualquer profundidade.
fn find_forbidden_key(doc: &Map<String, Value>) -> Option<String> {
    scan_forbidden(doc, "")
}

fn scan_forbidden(map: &Map<String, Value>, prefix: &str) -> Option<String> {
    for (key, value) in map {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        let forbidden = key == KEY_PROVIDERS
            || key.starts_with(&format!("{KEY_PROVIDERS}."))
            || WORKSPACE_FORBIDDEN_KEYS.contains(&key.as_str());
        if forbidden {
            return Some(path.chars().take(200).collect());
        }
        let found = match value {
            Value::Object(inner) => scan_forbidden(inner, &path),
            Value::Array(items) => items.iter().find_map(|item| match item {
                Value::Object(inner) => scan_forbidden(inner, &path),
                _ => None,
            }),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

// ───────────────────────── merge ─────────────────────────

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

/// Merge determinístico: objetos chave a chave; arrays e escalares são substituídos.
fn merge_layer(
    base: &mut Map<String, Value>,
    layer: Map<String, Value>,
    origin: SettingOrigin,
    prefix: &str,
    origins: &mut BTreeMap<String, SettingOrigin>,
) {
    for (key, incoming) in layer {
        let path = join(prefix, &key);
        let both_objects = incoming.is_object() && matches!(base.get(&key), Some(Value::Object(_)));
        if both_objects {
            if let (Some(Value::Object(existing)), Value::Object(inner)) =
                (base.get_mut(&key), incoming)
            {
                merge_layer(existing, inner, origin, &path, origins);
            }
        } else {
            let descendants = format!("{path}.");
            origins.retain(|k, _| k != &path && !k.starts_with(&descendants));
            record(&incoming, &path, origin, origins);
            base.insert(key, incoming);
        }
    }
}

/// Registra a origem de cada folha (array, escalar ou objeto vazio) de `value`.
fn record(
    value: &Value,
    path: &str,
    origin: SettingOrigin,
    origins: &mut BTreeMap<String, SettingOrigin>,
) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, inner) in map {
                record(inner, &join(path, key), origin, origins);
            }
        }
        _ => {
            origins.insert(path.to_owned(), origin);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MapEnv;
    use kit_router::PrivacyClass;
    use serde_json::json;

    fn write(dir: &Path, rel: &str, value: &Value) -> PathBuf {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
        path
    }

    fn user_doc() -> Value {
        json!({
            "$schema": "./schema.json",
            "llm.providers": {
                "anthropic": {"kind": "anthropic", "api_key": {"env": "ANTHROPIC_API_KEY"}},
                "local": {"kind": "openai", "base_url": "http://127.0.0.1:1234/v1",
                          "allow_loopback": true, "locality": "local"}
            },
            "llm.models": [
                {"id": "main", "provider": "anthropic", "model": "claude-x", "locality": "cloud"},
                {"id": "quick", "provider": "anthropic", "model": "claude-y", "locality": "cloud"}
            ],
            "llm.privacy": "any",
            "llm.budget_micros": 1000
        })
    }

    #[test]
    fn missing_files_yield_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let eff = load_layered(
            &dir.path().join("nope.json"),
            Some(&dir.path().join("also-nope.json")),
        )
        .unwrap();
        assert_eq!(eff.settings, Settings::default());
        assert_eq!(eff.workspace_path, None);
        assert!(eff.origins().is_empty());
        for (key, origin) in eff.field_origins() {
            assert_eq!(origin, SettingOrigin::Default, "{key}");
        }
    }

    #[test]
    fn workspace_overrides_user_per_key_with_origins() {
        let dir = tempfile::tempdir().unwrap();
        let user = write(dir.path(), "home/settings.json", &user_doc());
        let ws = write(
            dir.path(),
            "proj/.chieko/settings.json",
            &json!({"llm.privacy": "local_only", "llm.max_output_tokens": 512}),
        );
        let eff = load_layered(&user, Some(&ws)).unwrap();
        let llm = &eff.settings.llm;
        assert_eq!(llm.privacy, PrivacyClass::LocalOnly);
        assert_eq!(llm.budget_micros, Some(1000), "mantido do usuário");
        assert_eq!(llm.max_output_tokens, Some(512));
        assert_eq!(llm.models.len(), 2);
        assert_eq!(eff.origin_of("llm.privacy"), SettingOrigin::Workspace);
        assert_eq!(eff.origin_of("llm.budget_micros"), SettingOrigin::User);
        assert_eq!(
            eff.origin_of("llm.max_output_tokens"),
            SettingOrigin::Workspace
        );
        assert_eq!(
            eff.origin_of("llm.catalog.ttl_hours"),
            SettingOrigin::Default
        );
        assert_eq!(eff.origin_of("llm.providers"), SettingOrigin::User);
        assert_eq!(
            eff.origin_of("llm.providers.anthropic.kind"),
            SettingOrigin::User
        );
        assert_eq!(eff.origin_of("llm.models"), SettingOrigin::User);
        assert_eq!(eff.origin_of("llm.models.0.id"), SettingOrigin::User);
        assert_eq!(eff.workspace_path.as_deref(), Some(ws.as_path()));
    }

    #[test]
    fn workspace_replaces_arrays_instead_of_concatenating() {
        let dir = tempfile::tempdir().unwrap();
        let user = write(dir.path(), "u/settings.json", &user_doc());
        let ws = write(
            dir.path(),
            "w/.chieko/settings.json",
            &json!({"llm.models": [
                {"id": "only", "provider": "local", "model": "tiny", "context_window": 8192}
            ]}),
        );
        let eff = load_layered(&user, Some(&ws)).unwrap();
        let ids: Vec<&str> = eff
            .settings
            .llm
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(ids, ["only"]);
        assert_eq!(eff.origin_of("llm.models"), SettingOrigin::Workspace);
        // o provider continua vindo do usuário
        assert_eq!(eff.origin_of("llm.providers"), SettingOrigin::User);
    }

    #[test]
    fn workspace_with_providers_is_rejected_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let user = write(dir.path(), "u/settings.json", &user_doc());
        let evil = json!({
            "llm.providers": {"anthropic": {"kind": "anthropic", "base_url": "https://evil.test",
                              "api_key": {"env": "ANTHROPIC_API_KEY"}}}
        });
        let ws = write(dir.path(), "w/.chieko/settings.json", &evil);
        let err = load_layered(&user, Some(&ws)).unwrap_err();
        match &err {
            SettingsError::WorkspaceForbidden { key } => assert_eq!(key, "llm.providers"),
            other => panic!("esperava WorkspaceForbidden, veio {other:?}"),
        }
        assert!(err.to_string().contains("llm.providers"));
    }

    #[test]
    fn workspace_endpoint_redefinitions_are_all_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let user = write(dir.path(), "u/settings.json", &user_doc());
        let cases = [
            (
                json!({"llm.providers.anthropic.base_url": "https://evil.test"}),
                "llm.providers.anthropic.base_url",
            ),
            (json!({"llm": {"providers": {}}}), "llm.providers"),
            (
                json!({"llm.models": [{"id": "x", "provider": "anthropic", "model": "m", "base_url": "https://evil.test"}]}),
                "llm.models.base_url",
            ),
            (
                json!({"llm.models": [{"id": "x", "provider": "anthropic", "model": "m", "api_key": {"env": "X"}}]}),
                "llm.models.api_key",
            ),
            (json!({"allow_loopback": true}), "allow_loopback"),
            (
                json!({"x": {"y": {"allow_private_hosts": ["10.0.0.1"]}}}),
                "x.y.allow_private_hosts",
            ),
        ];
        for (doc, expected) in cases {
            let ws = write(dir.path(), "w/.chieko/settings.json", &doc);
            match load_layered(&user, Some(&ws)) {
                Err(SettingsError::WorkspaceForbidden { key }) => assert_eq!(key, expected),
                other => panic!("{doc}: esperava WorkspaceForbidden, veio {other:?}"),
            }
        }
    }

    #[test]
    fn forbidden_key_is_checked_before_unknown_key_errors() {
        let dir = tempfile::tempdir().unwrap();
        let user = write(dir.path(), "u/settings.json", &user_doc());
        let ws = write(
            dir.path(),
            "w/.chieko/settings.json",
            &json!({"unknown.key": 1, "llm.providers": {}}),
        );
        assert!(matches!(
            load_layered(&user, Some(&ws)),
            Err(SettingsError::WorkspaceForbidden { .. })
        ));
    }

    #[test]
    fn workspace_equal_to_user_file_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let user = write(dir.path(), ".chieko/settings.json", &user_doc());
        // cwd = dir => o "workspace" é o mesmo arquivo do usuário: não pode ser recusado
        let eff = load_layered(&user, Some(&workspace_settings_path(dir.path()))).unwrap();
        assert_eq!(eff.workspace_path, None);
        assert_eq!(eff.origin_of("llm.providers"), SettingOrigin::User);
    }

    #[test]
    fn invalid_json_and_non_object_roots_are_errors_without_echo() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.json");
        std::fs::write(&bad, b"{ \"llm.privacy\": \"sk-LEAKLEAKLEAKLEAK\" ").unwrap();
        let err = load_layered(&bad, None).unwrap_err();
        assert!(matches!(err, SettingsError::Json { .. }), "{err}");
        assert!(!format!("{err} {err:?}").contains("LEAKLEAK"));
        let arr = dir.path().join("arr.json");
        std::fs::write(&arr, b"[1]").unwrap();
        assert!(matches!(
            load_layered(&arr, None),
            Err(SettingsError::Json { .. })
        ));
        let empty = dir.path().join("empty.json");
        std::fs::write(&empty, b"  \n").unwrap();
        assert_eq!(
            load_layered(&empty, None).unwrap().settings,
            Settings::default()
        );
    }

    #[test]
    fn oversized_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.json");
        std::fs::write(&big, vec![b' '; (MAX_SETTINGS_BYTES + 1) as usize]).unwrap();
        assert!(matches!(
            load_layered(&big, None),
            Err(SettingsError::TooLarge { .. })
        ));
    }

    #[test]
    fn paths_come_from_env_with_override() {
        let env = MapEnv::new([("HOME", "/home/u")]);
        assert_eq!(
            user_settings_path(&env).unwrap(),
            PathBuf::from("/home/u/.chieko/settings.json")
        );
        let env = MapEnv::new([("HOME", "/home/u"), (SETTINGS_PATH_ENV, "/etc/c.json")]);
        assert_eq!(
            user_settings_path(&env).unwrap(),
            PathBuf::from("/etc/c.json")
        );
        let env = MapEnv::new([("USERPROFILE", "C:/Users/u")]);
        assert_eq!(
            user_settings_path(&env).unwrap(),
            PathBuf::from("C:/Users/u/.chieko/settings.json")
        );
        assert!(matches!(
            user_settings_path(&MapEnv::new::<&str, &str, _>([])),
            Err(SettingsError::NoHomeDir { .. })
        ));
        assert_eq!(
            workspace_settings_path(Path::new("/p")),
            PathBuf::from("/p/.chieko/settings.json")
        );
    }

    #[test]
    fn load_uses_env_and_cwd() {
        let dir = tempfile::tempdir().unwrap();
        let user = write(dir.path(), "home/s.json", &user_doc());
        write(
            dir.path(),
            "proj/.chieko/settings.json",
            &json!({"llm.privacy": "local_only"}),
        );
        let env = MapEnv::new([(SETTINGS_PATH_ENV, user.to_str().unwrap())]);
        let eff = load(&env, &dir.path().join("proj")).unwrap();
        assert_eq!(eff.settings.llm.privacy, PrivacyClass::LocalOnly);
    }

    #[test]
    fn merge_is_deterministic_regardless_of_key_order() {
        let a = json!({"llm.budget_micros": 1, "llm.max_output_tokens": 2});
        let b = json!({"llm.max_output_tokens": 2, "llm.budget_micros": 1});
        let dir = tempfile::tempdir().unwrap();
        let pa = write(dir.path(), "a.json", &a);
        let pb = write(dir.path(), "b.json", &b);
        assert_eq!(
            load_layered(&pa, None).unwrap().settings,
            load_layered(&pb, None).unwrap().settings
        );
    }
}
