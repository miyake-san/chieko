//! Configuração por variáveis de ambiente `CHIEKO_*` (handoff 02 §4).
//!
//! Diferenças deliberadas em relação ao Python:
//!
//! - **não lê `.env`** implicitamente (arquivos `.env` costumam guardar segredos);
//! - `~` é expandido **sempre**, também quando vem do ambiente (o Python só expandia o default);
//! - só os campos com consumidor foram portados (YAGNI).

use std::path::{Path, PathBuf};

/// Erros de configuração.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// Valor inválido em uma variável.
    #[error("{var}: {reason}")]
    Invalid {
        /// Nome da variável.
        var: &'static str,
        /// Motivo.
        reason: String,
    },
    /// Não há `HOME` para expandir `~`/defaults.
    #[error("HOME não definido: informe o caminho explicitamente por variável de ambiente")]
    HomeUnavailable,
    /// Falha ao criar diretórios.
    #[error("não foi possível criar {path}: {source}")]
    Io {
        /// Caminho.
        path: PathBuf,
        /// Erro de I/O.
        #[source]
        source: std::io::Error,
    },
}

/// Configuração compartilhada por CLI, web e servidores MCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiekoConfig {
    /// Diretório do vault Markdown (verdade). Padrão `~/.chieko/vault`.
    pub vault_path: PathBuf,
    /// Arquivo SQLite (índice). Padrão `~/.chieko/chieko.db`.
    pub db_path: PathBuf,
    /// Vault Obsidian (padrão: o próprio `vault_path`).
    pub obsidian_vault_path: Option<PathBuf>,
    /// `CHIEKO_READ_ONLY=1`: tools mutáveis recusadas (D-mcp-4).
    pub read_only: bool,
    /// `CHIEKO_ALLOW_PRIVATE_HOSTS=1`: libera loopback/redes privadas no fetch (D-re-1).
    pub allow_private_hosts: bool,
}

impl ChiekoConfig {
    /// Lê do ambiente do processo.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] para valor inválido ou `HOME` ausente quando necessário.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Lê de uma função de busca (testável sem mexer no ambiente real).
    ///
    /// # Errors
    ///
    /// Veja [`ChiekoConfig::from_env`].
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let home = || {
            get("HOME")
                .or_else(|| get("USERPROFILE"))
                .map(PathBuf::from)
        };
        let path = |var: &'static str, default: &str| -> Result<PathBuf, ConfigError> {
            match get(var).filter(|v| !v.trim().is_empty()) {
                Some(value) => expand_tilde(&value, home().as_deref()),
                None => Ok(home().ok_or(ConfigError::HomeUnavailable)?.join(default)),
            }
        };
        let obsidian_vault_path =
            match get("CHIEKO_OBSIDIAN_VAULT_PATH").filter(|v| !v.trim().is_empty()) {
                Some(value) => Some(expand_tilde(&value, home().as_deref())?),
                None => None,
            };
        Ok(Self {
            vault_path: path("CHIEKO_VAULT_PATH", ".chieko/vault")?,
            db_path: path("CHIEKO_DB_PATH", ".chieko/chieko.db")?,
            obsidian_vault_path,
            read_only: flag(&get, "CHIEKO_READ_ONLY")?,
            allow_private_hosts: flag(&get, "CHIEKO_ALLOW_PRIVATE_HOSTS")?,
        })
    }

    /// Vault que o servidor Obsidian deve usar.
    #[must_use]
    pub fn obsidian_root(&self) -> &Path {
        self.obsidian_vault_path
            .as_deref()
            .unwrap_or(&self.vault_path)
    }

    /// Cria o vault e o diretório pai do banco (`mkdir -p`; idempotente).
    ///
    /// # Errors
    ///
    /// [`ConfigError::Io`].
    pub fn ensure_dirs(&self) -> Result<(), ConfigError> {
        let mut dirs = vec![self.vault_path.as_path()];
        if let Some(parent) = self.db_path.parent() {
            dirs.push(parent);
        }
        for dir in dirs {
            std::fs::create_dir_all(dir).map_err(|source| ConfigError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        Ok(())
    }
}

fn expand_tilde(value: &str, home: Option<&Path>) -> Result<PathBuf, ConfigError> {
    if value == "~" {
        return home
            .map(Path::to_path_buf)
            .ok_or(ConfigError::HomeUnavailable);
    }
    match value.strip_prefix("~/") {
        Some(rest) => Ok(home.ok_or(ConfigError::HomeUnavailable)?.join(rest)),
        None => Ok(PathBuf::from(value)),
    }
}

fn flag(get: &impl Fn(&str) -> Option<String>, var: &'static str) -> Result<bool, ConfigError> {
    let Some(raw) = get(var) else {
        return Ok(false);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "" | "0" | "false" | "no" | "off" => Ok(false),
        other => Err(ConfigError::Invalid {
            var,
            reason: format!("esperado 1/0/true/false, recebido '{other}'"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<ChiekoConfig, ConfigError> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        ChiekoConfig::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn defaults_live_under_home() {
        let c = cfg(&[("HOME", "/home/u")]).unwrap();
        assert_eq!(c.vault_path, Path::new("/home/u/.chieko/vault"));
        assert_eq!(c.db_path, Path::new("/home/u/.chieko/chieko.db"));
        assert!(!c.read_only && !c.allow_private_hosts);
        assert_eq!(c.obsidian_root(), c.vault_path);
    }

    #[test]
    fn tilde_in_env_values_is_expanded() {
        let c = cfg(&[
            ("HOME", "/home/u"),
            ("CHIEKO_VAULT_PATH", "~/notas"),
            ("CHIEKO_DB_PATH", "/x/db.sqlite"),
            ("CHIEKO_OBSIDIAN_VAULT_PATH", "~"),
        ])
        .unwrap();
        assert_eq!(c.vault_path, Path::new("/home/u/notas"));
        assert_eq!(c.db_path, Path::new("/x/db.sqlite"));
        assert_eq!(c.obsidian_root(), Path::new("/home/u"));
    }

    #[test]
    fn explicit_paths_do_not_need_home() {
        let c = cfg(&[("CHIEKO_VAULT_PATH", "/v"), ("CHIEKO_DB_PATH", "/d.db")]).unwrap();
        assert_eq!(c.vault_path, Path::new("/v"));
        assert!(matches!(cfg(&[]), Err(ConfigError::HomeUnavailable)));
        assert!(matches!(
            cfg(&[("CHIEKO_VAULT_PATH", "~/x"), ("CHIEKO_DB_PATH", "/d")]),
            Err(ConfigError::HomeUnavailable)
        ));
    }

    #[test]
    fn flags_parse_strictly() {
        let base = [("HOME", "/h")];
        let with = |k: &'static str, v: &'static str| {
            let mut pairs = base.to_vec();
            pairs.push((k, v));
            cfg(&pairs)
        };
        assert!(with("CHIEKO_READ_ONLY", "1").unwrap().read_only);
        assert!(with("CHIEKO_READ_ONLY", "TRUE").unwrap().read_only);
        assert!(!with("CHIEKO_READ_ONLY", "off").unwrap().read_only);
        assert!(
            with("CHIEKO_ALLOW_PRIVATE_HOSTS", "yes")
                .unwrap()
                .allow_private_hosts
        );
        assert!(matches!(
            with("CHIEKO_READ_ONLY", "talvez"),
            Err(ConfigError::Invalid {
                var: "CHIEKO_READ_ONLY",
                ..
            })
        ));
    }

    #[test]
    fn ensure_dirs_is_idempotent() {
        let tmp = std::env::temp_dir().join(format!("chieko-core-test-{}", std::process::id()));
        let c = ChiekoConfig {
            vault_path: tmp.join("vault"),
            db_path: tmp.join("data/chieko.db"),
            obsidian_vault_path: None,
            read_only: false,
            allow_private_hosts: false,
        };
        c.ensure_dirs().unwrap();
        c.ensure_dirs().unwrap();
        assert!(c.vault_path.is_dir() && tmp.join("data").is_dir());
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
