//! Camada de escrita atômica: `tmp + sync_all + rename` com skip se hash inalterado.

use std::path::{Path, PathBuf};

use crate::types::ExportError;

/// Escreve arquivos de forma atômica apenas se o hash da projeção mudou.
///
/// - Cria diretório pai se necessário.
/// - Escreve em arquivo temporário (`.tmp.<random>`).
/// - `sync_all()` para garantir durabilidade.
/// - `rename()` atômico para o destino final.
/// - Se `current_hash == new_hash`, **não escreve nada** e retorna `Ok(false)`.
/// - Retorna `Ok(true)` se escreveu, `Ok(false)` se pulou.
///
/// # Errors
///
/// [`ExportError::Io`] em falha de I/O; [`ExportError::InvalidPath`] se caminho inválido.
pub fn write_atomic_if_changed(
    root: &Path,
    files: &[crate::types::RenderedFile],
    current_hash: &str,
    new_hash: &str,
) -> Result<bool, ExportError> {
    if current_hash == new_hash {
        return Ok(false);
    }

    // Validar todos os caminhos primeiro
    for f in files {
        validate_rel_path(&f.rel_path)?;
    }

    // Escrever todos em temporários primeiro
    let mut temp_paths = Vec::new();
    for f in files {
        let dest = root.join(&f.rel_path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(ExportError::Io)?;
        }

        let temp = temp_path(&dest);
        std::fs::write(&temp, &f.bytes).map_err(ExportError::Io)?;
        // sync_all no arquivo
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&temp)
            .map_err(ExportError::Io)?;
        file.sync_all().map_err(ExportError::Io)?;
        drop(file);

        temp_paths.push((temp, dest));
    }

    // Renomear atomicamente
    for (temp, dest) in temp_paths {
        std::fs::rename(&temp, &dest).map_err(ExportError::Io)?;
        // sync no diretório pai para durabilidade do rename
        if let Some(parent) = dest.parent() {
            let dir = std::fs::File::open(parent).map_err(ExportError::Io)?;
            dir.sync_all().map_err(ExportError::Io)?;
        }
    }

    Ok(true)
}

/// Gera caminho temporário único no mesmo diretório do destino.
fn temp_path(dest: &Path) -> PathBuf {
    let mut temp = dest.to_path_buf();
    let rand: u64 = rand::random();
    temp.set_file_name(format!(
        ".tmp.{}.{}",
        dest.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string()),
        rand
    ));
    temp
}

/// Valida caminho relativo: sem `..`, sem componente vazio, não absoluto, separador POSIX.
fn validate_rel_path(rel: &str) -> Result<(), ExportError> {
    if rel.is_empty() {
        return Err(ExportError::InvalidPath("caminho vazio".into()));
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(ExportError::InvalidPath(
            "caminho absoluto não permitido".into(),
        ));
    }
    if rel.contains("..") {
        return Err(ExportError::InvalidPath(
            "caminho com '..' não permitido".into(),
        ));
    }
    // Verificar componentes vazios (// ou / no fim)
    for component in rel.split('/') {
        if component.is_empty() {
            return Err(ExportError::InvalidPath(
                "componente vazio no caminho".into(),
            ));
        }
    }
    Ok(())
}

/// Erro específico da escrita atômica (wrapper para clareza em testes).
#[derive(Debug, thiserror::Error)]
pub enum AtomicWriteError {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("caminho inválido: {0}")]
    InvalidPath(String),
}

impl From<AtomicWriteError> for ExportError {
    fn from(e: AtomicWriteError) -> Self {
        match e {
            AtomicWriteError::Io(e) => ExportError::Io(e),
            AtomicWriteError::InvalidPath(s) => ExportError::InvalidPath(s),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::RenderedFile;
    use tempfile::tempdir;

    #[test]
    fn write_atomic_creates_files() {
        let dir = tempdir().unwrap();
        let files = vec![
            RenderedFile::new("test/a.md", b"content a\n"),
            RenderedFile::new("test/b.md", b"content b\n"),
        ];

        let wrote = write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap();
        assert!(wrote);

        assert!(dir.path().join("test/a.md").exists());
        assert!(dir.path().join("test/b.md").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("test/a.md")).unwrap(),
            "content a\n"
        );
    }

    #[test]
    fn write_atomic_skips_when_hash_unchanged() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("test.md", b"content\n")];

        // Primeira escrita
        write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap();
        let mtime1 = std::fs::metadata(dir.path().join("test.md"))
            .unwrap()
            .modified()
            .unwrap();

        // Segunda escrita com mesmo hash - deve pular
        std::thread::sleep(std::time::Duration::from_millis(10));
        let wrote = write_atomic_if_changed(dir.path(), &files, "hash1", "hash1").unwrap();
        assert!(!wrote);

        let mtime2 = std::fs::metadata(dir.path().join("test.md"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(mtime1, mtime2, "mtime não deve mudar quando pula escrita");
    }

    #[test]
    fn write_atomic_writes_when_hash_changes() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("test.md", b"content v1\n")];

        write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap();
        let content1 = std::fs::read_to_string(dir.path().join("test.md")).unwrap();

        let files2 = vec![RenderedFile::new("test.md", b"content v2\n")];
        let wrote = write_atomic_if_changed(dir.path(), &files2, "hash1", "hash2").unwrap();
        assert!(wrote);

        let content2 = std::fs::read_to_string(dir.path().join("test.md")).unwrap();
        assert_ne!(content1, content2);
        assert_eq!(content2, "content v2\n");
    }

    #[test]
    fn write_atomic_creates_parent_dirs() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("deep/nested/path/file.md", b"content\n")];

        let wrote = write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap();
        assert!(wrote);
        assert!(dir.path().join("deep/nested/path/file.md").exists());
    }

    #[test]
    fn write_atomic_validates_paths() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("../escape.md", b"bad\n")];

        let err = write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap_err();
        assert!(matches!(err, ExportError::InvalidPath(_)));
    }

    #[test]
    fn write_atomic_rejects_absolute_paths() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("/absolute.md", b"bad\n")];

        let err = write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap_err();
        assert!(matches!(err, ExportError::InvalidPath(_)));
    }

    #[test]
    fn write_atomic_rejects_empty_path() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("", b"bad\n")];

        let err = write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap_err();
        assert!(matches!(err, ExportError::InvalidPath(_)));
    }

    #[test]
    fn write_atomic_lf_endings_preserved() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("test.md", b"line1\nline2\n")];

        write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap();
        let content = std::fs::read_to_string(dir.path().join("test.md")).unwrap();
        assert!(!content.contains("\r\n"));
        assert_eq!(content, "line1\nline2\n");
    }

    #[test]
    fn write_atomic_sync_durability() {
        let dir = tempdir().unwrap();
        let files = vec![RenderedFile::new("test.md", b"content\n")];

        // Deve completar sem erro (sync_all chamado internamente)
        write_atomic_if_changed(dir.path(), &files, "", "hash1").unwrap();
        assert!(dir.path().join("test.md").exists());
    }
}
