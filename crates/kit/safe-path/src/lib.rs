//! Junção de caminhos **confinada** a uma raiz.
//!
//! Resolve MCP-1/2/3 do handoff 07: um único utilitário para todos os servidores que tocam o
//! disco. Regras:
//!
//! 1. o caminho relativo não pode ser absoluto, ter prefixo de unidade, `..`, NUL ou `\`;
//! 2. o alvo é **canonicalizado** (resolve symlinks) — ou, se ainda não existe, o ancestral
//!    existente mais profundo é canonicalizado e o resto é anexado;
//! 3. a checagem final usa [`Path::starts_with`] (por **componentes**, não por string), então
//!    `/h/vault-evil` nunca passa por `/h/vault`.
//!
//! Limite conhecido: há uma janela TOCTOU entre esta checagem e o uso do caminho (um atacante com
//! escrita local na raiz poderia trocar um diretório por symlink depois). Para defesa completa
//! use `openat`/`cap-std`; aqui o modelo de ameaça é "agente LLM controlando a string".
//!
//! ```
//! # fn main() -> Result<(), kit_safe_path::SafePathError> {
//! let root = std::env::temp_dir();
//! let ok = kit_safe_path::safe_join(&root, "notas/a.md")?;
//! assert!(ok.ends_with("notas/a.md"));
//! assert!(kit_safe_path::safe_join(&root, "../fora").is_err());
//! # Ok(()) }
//! ```

use std::{
    io,
    path::{Component, Path, PathBuf},
};

/// Falhas de [`safe_join`].
#[derive(Debug, thiserror::Error)]
pub enum SafePathError {
    /// O caminho informado é absoluto ou tem prefixo de unidade (Windows).
    #[error("caminho absoluto não é permitido: {0}")]
    Absolute(String),
    /// O caminho contém um componente `..`.
    #[error("componente '..' não é permitido: {0}")]
    ParentTraversal(String),
    /// O caminho contém NUL ou barra invertida.
    #[error("caractere inválido no caminho: {0}")]
    InvalidCharacter(String),
    /// O alvo resolvido fica fora da raiz (p.ex. via symlink).
    #[error("o caminho resolvido escapa da raiz: {0}")]
    Escapes(String),
    /// A raiz não existe ou não pôde ser canonicalizada.
    #[error("raiz indisponível: {0}")]
    RootUnavailable(#[source] io::Error),
    /// Um componente existente não pôde ser resolvido (p.ex. symlink quebrado).
    #[error("não foi possível resolver o caminho: {0}")]
    Unresolvable(#[source] io::Error),
}

/// Junta `rel` a `root` garantindo que o resultado permanece dentro de `root`.
///
/// `rel` vazio ou `"."` devolve a própria raiz canonicalizada.
///
/// # Errors
///
/// Veja [`SafePathError`]. A raiz precisa existir.
pub fn safe_join(root: &Path, rel: impl AsRef<Path>) -> Result<PathBuf, SafePathError> {
    let rel = rel.as_ref();
    validate_relative(rel)?;

    let root = root
        .canonicalize()
        .map_err(SafePathError::RootUnavailable)?;
    let resolved = resolve_lenient(&root.join(rel))?;

    if resolved.starts_with(&root) {
        Ok(resolved)
    } else {
        Err(SafePathError::Escapes(rel.display().to_string()))
    }
}

fn validate_relative(rel: &Path) -> Result<(), SafePathError> {
    let shown = || rel.display().to_string();
    if rel.has_root() || rel.is_absolute() {
        return Err(SafePathError::Absolute(shown()));
    }
    // Um NUL ou `\` em qualquer ponto é rejeitado antes de olhar componentes.
    if rel
        .as_os_str()
        .to_string_lossy()
        .chars()
        .any(|c| c == '\0' || c == '\\')
    {
        return Err(SafePathError::InvalidCharacter(shown()));
    }
    for component in rel.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                return Err(SafePathError::Absolute(shown()));
            }
            Component::ParentDir => return Err(SafePathError::ParentTraversal(shown())),
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    Ok(())
}

/// Canonicaliza o caminho mesmo que o fim ainda não exista: resolve o ancestral existente mais
/// profundo (seguindo symlinks) e anexa o resto sem `..` (já validado).
fn resolve_lenient(path: &Path) -> Result<PathBuf, SafePathError> {
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    let mut cursor = path;
    loop {
        // `symlink_metadata` enxerga o próprio link, inclusive quebrado.
        match cursor.symlink_metadata() {
            Ok(_) => {
                let mut base = cursor.canonicalize().map_err(SafePathError::Unresolvable)?;
                for name in tail.iter().rev() {
                    base.push(name);
                }
                return Ok(base);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (cursor.parent(), cursor.file_name()) else {
                    return Err(SafePathError::Unresolvable(err));
                };
                tail.push(name);
                cursor = parent;
            }
            Err(err) => return Err(SafePathError::Unresolvable(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn allows_existing_and_missing_children() {
        let dir = root();
        fs::create_dir_all(dir.path().join("a")).unwrap();
        fs::write(dir.path().join("a/x.md"), "x").unwrap();

        let canon = dir.path().canonicalize().unwrap();
        assert_eq!(
            safe_join(dir.path(), "a/x.md").unwrap(),
            canon.join("a/x.md")
        );
        // alvo (e pasta pai) ainda não existem: permitido, para write_*.
        assert_eq!(
            safe_join(dir.path(), "novo/dir/y.md").unwrap(),
            canon.join("novo/dir/y.md")
        );
    }

    #[test]
    fn empty_and_dot_resolve_to_root() {
        let dir = root();
        let canon = dir.path().canonicalize().unwrap();
        assert_eq!(safe_join(dir.path(), "").unwrap(), canon);
        assert_eq!(safe_join(dir.path(), ".").unwrap(), canon);
    }

    #[test]
    fn rejects_parent_dir_anywhere() {
        let dir = root();
        for bad in ["..", "../x", "a/../../x", "a/.."] {
            assert!(
                matches!(
                    safe_join(dir.path(), bad),
                    Err(SafePathError::ParentTraversal(_))
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn rejects_absolute_paths() {
        let dir = root();
        assert!(matches!(
            safe_join(dir.path(), "/etc/passwd"),
            Err(SafePathError::Absolute(_))
        ));
    }

    #[test]
    fn rejects_nul_and_backslash() {
        let dir = root();
        assert!(matches!(
            safe_join(dir.path(), "a\0b"),
            Err(SafePathError::InvalidCharacter(_))
        ));
        assert!(matches!(
            safe_join(dir.path(), "a\\..\\b"),
            Err(SafePathError::InvalidCharacter(_))
        ));
    }

    #[test]
    fn missing_root_is_an_error() {
        let dir = root();
        let gone = dir.path().join("nao-existe");
        assert!(matches!(
            safe_join(&gone, "a"),
            Err(SafePathError::RootUnavailable(_))
        ));
    }

    #[test]
    fn sibling_with_same_prefix_is_not_inside_root() {
        // MCP-3: `startswith` por string aceitaria /t/vault-evil sob /t/vault.
        let dir = root();
        let vault = dir.path().join("vault");
        let evil = dir.path().join("vault-evil");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&evil).unwrap();
        // sem symlink, só `..` seria o caminho de ataque — já barrado:
        assert!(safe_join(&vault, "../vault-evil/x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escape_to_sibling_with_same_prefix() {
        let dir = root();
        let vault = dir.path().join("vault");
        let evil = dir.path().join("vault-evil");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&evil).unwrap();
        std::os::unix::fs::symlink(&evil, vault.join("link")).unwrap();

        assert!(matches!(
            safe_join(&vault, "link/x"),
            Err(SafePathError::Escapes(_))
        ));
        assert!(matches!(
            safe_join(&vault, "link"),
            Err(SafePathError::Escapes(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_dangling_symlink() {
        let dir = root();
        std::os::unix::fs::symlink(dir.path().join("fantasma"), dir.path().join("link")).unwrap();
        assert!(matches!(
            safe_join(dir.path(), "link"),
            Err(SafePathError::Unresolvable(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn allows_symlink_that_stays_inside_root() {
        let dir = root();
        fs::create_dir_all(dir.path().join("real")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("atalho")).unwrap();
        let canon = dir.path().canonicalize().unwrap();
        assert_eq!(
            safe_join(dir.path(), "atalho/f.md").unwrap(),
            canon.join("real/f.md")
        );
    }

    #[test]
    fn unicode_names_are_fine() {
        let dir = root();
        let canon = dir.path().canonicalize().unwrap();
        assert_eq!(
            safe_join(dir.path(), "知恵庫/ノート.md").unwrap(),
            canon.join("知恵庫/ノート.md")
        );
    }
}
