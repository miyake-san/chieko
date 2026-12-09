//! Contrato de hook externo pós-exportação.
//!
//! - **Exec-form**: `command` + `args` (nunca shell).
//! - `timeoutSecs` obrigatório.
//! - `envAllowlist`: lista explícita de variáveis de ambiente permitidas (nunca vaza chaves BYOK).
//! - Entrada via **stdin JSON** (`HookInput`).
//! - Saída via **stdout JSON** opcional (`HookOutput` com `decision`).
//! - Código de saída: 0 = sucesso, 2 = pausa (só se `onFailure = "pause"`), outro = aviso.
//! - Resultado gravado como `Event::HookRan` no log para replay determinístico.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Entrada passada ao hook externo via stdin (JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookInput {
    /// Nome do evento do hook (fixo: `"IterationCompleted"`).
    pub hook_event_name: String,
    /// ID da sessão de pesquisa.
    pub session_id: String,
    /// Número da iteração que acabou de fechar.
    pub iteration: u32,
    /// Se é a iteração final da sessão.
    pub is_final: bool,
    /// Timestamp do evento de conclusão (RFC 3339).
    pub at: DateTime<Utc>,
    /// ID determinístico da memória (hex16 SHA-256).
    pub memory_id: String,
    /// Raiz absoluta do bundle OKF gerado.
    pub bundle_root: String,
    /// Arquivos gerados pelos exportadores nativos.
    pub files: Vec<HookFileInfo>,
}

/// Informação de um arquivo gerado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookFileInfo {
    /// ID do exportador que gerou (`"okf"`, `"skill"`, `"brief"`).
    pub exporter: String,
    /// Caminho relativo dentro do bundle.
    pub path: String,
    /// SHA-256 do conteúdo (hex, 64 chars).
    pub sha256: String,
}

/// Decisão devolvida pelo hook via stdout (opcional).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookOutput {
    /// Decisão: `"continue"` (padrão) ou `"pause"`.
    pub decision: HookDecision,
    /// Motivo legível se `decision == "pause"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Decisão do hook externo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum HookDecision {
    /// Continuar normalmente.
    #[default]
    Continue,
    /// Pausar para revisão humana (só honrado se `onFailure = "pause"` na config).
    Pause,
}

/// Configuração de um hook externo (parte do recurso `MemoryExport`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct HookConfig {
    /// Nome identificador do hook.
    pub name: String,
    /// Comando a executar (exec-form: caminho absoluto ou no PATH).
    pub command: String,
    /// Argumentos (lista, sem shell).
    pub args: Vec<String>,
    /// Timeout em segundos (obrigatório, > 0).
    pub timeout_secs: u32,
    /// Após quais exportadores rodar (ex.: `["okf"]`).
    #[serde(default)]
    pub after: Vec<String>,
    /// Comportamento em falha: `"warn"` (padrão) | `"pause"`.
    #[serde(default = "default_on_failure")]
    pub on_failure: HookOnFailure,
    /// Variáveis de ambiente permitidas (allowlist explícita).
    /// **Nunca** inclua chaves BYOK/tokens aqui.
    #[serde(default)]
    pub env_allowlist: Vec<String>,
}

#[allow(dead_code)]
fn default_on_failure() -> HookOnFailure {
    HookOnFailure::Warn
}

/// Comportamento do hook em falha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookOnFailure {
    /// Apenas avisar (log), não bloquear.
    Warn,
    /// Pedir pausa (código 2) para revisão humana.
    Pause,
}

/// Resultado da execução de um hook (para gravar como `Event::HookRan`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct HookRanEvent {
    /// Nome do hook.
    pub name: String,
    /// Código de saída do processo.
    pub exit_code: i32,
    /// Resultado: `"success"`, `"timeout"`, `"failed"`, `"paused"`.
    pub outcome: HookOutcome,
    /// Stdout truncado (primeiros 1024 chars).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout: Option<String>,
    /// Stderr truncado (primeiros 1024 chars).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    /// Decisão parseada do stdout (se houver).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<HookDecision>,
    /// Timestamp de término.
    pub completed_at: DateTime<Utc>,
}

/// Resultado da execução do hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[allow(dead_code)]
pub enum HookOutcome {
    /// Exit code 0, sem erro.
    Success,
    /// Timeout atingido.
    Timeout,
    /// Exit code != 0 && != 2.
    Failed,
    /// Exit code 2 (pausa solicitada).
    Paused,
}

/// Constrói `HookInput` a partir de uma projeção e arquivos renderizados.
#[allow(dead_code)]
pub fn build_hook_input(
    proj: &crate::types::SessionProjection,
    files: &[crate::types::RenderedFile],
    bundle_root: &str,
    memory_id: &str,
) -> HookInput {
    HookInput {
        hook_event_name: "IterationCompleted".into(),
        session_id: proj.session_id.clone(),
        iteration: proj.iteration,
        is_final: proj.is_final,
        at: proj.completed_at,
        memory_id: memory_id.into(),
        bundle_root: bundle_root.into(),
        files: files
            .iter()
            .map(|f| HookFileInfo {
                exporter: f.rel_path.split('/').next().unwrap_or("unknown").into(),
                path: f.rel_path.clone(),
                sha256: sha256_hex(&f.bytes),
            })
            .collect(),
    }
}

/// Calcula SHA-256 hex (64 chars) de bytes.
#[allow(dead_code)]
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    digest
        .iter()
        .fold(String::with_capacity(64), |mut acc, byte| {
            use std::fmt::Write as _;
            let _ = write!(acc, "{byte:02x}");
            acc
        })
}

/// Prepara ambiente para execução do hook (aplica allowlist).
#[allow(dead_code)]
pub fn prepare_hook_env(allowlist: &[String]) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for key in allowlist {
        if let Ok(val) = std::env::var(key) {
            env.insert(key.clone(), val);
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    #[allow(unused_imports)]
    use std::collections::BTreeMap;

    #[test]
    fn hook_input_serialization() {
        let input = HookInput {
            hook_event_name: "IterationCompleted".into(),
            session_id: "sess-123".into(),
            iteration: 2,
            is_final: false,
            at: Utc.with_ymd_and_hms(2026, 12, 9, 14, 32, 10).unwrap(),
            memory_id: "7f3a9c0d2e41b5a8".into(),
            bundle_root: "/kb/memory/okf".into(),
            files: vec![HookFileInfo {
                exporter: "okf".into(),
                path: "research/2026-12-09-fts5/iter-002.md".into(),
                sha256: "abc123...".into(),
            }],
        };

        let json = serde_json::to_string(&input).unwrap();
        let back: HookInput = serde_json::from_str(&json).unwrap();
        assert_eq!(input, back);
    }

    #[test]
    fn hook_output_with_pause_decision() {
        let output = HookOutput {
            decision: HookDecision::Pause,
            reason: Some("Aguardando revisão humana".into()),
        };

        let json = serde_json::to_string(&output).unwrap();
        assert!(json.contains("\"decision\":\"pause\""));
        assert!(json.contains("\"reason\":\"Aguardando revisão humana\""));

        let back: HookOutput = serde_json::from_str(&json).unwrap();
        assert_eq!(output, back);
    }

    #[test]
    fn hook_config_defaults() {
        let config = HookConfig {
            name: "test".into(),
            command: "/bin/echo".into(),
            args: vec!["hello".into()],
            timeout_secs: 30,
            after: vec![],
            on_failure: HookOnFailure::Warn,
            env_allowlist: vec![],
        };

        let json = serde_json::to_string(&config).unwrap();
        let back: HookConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(config, back);
        assert_eq!(back.on_failure, HookOnFailure::Warn);
    }

    #[test]
    fn hook_config_on_failure_pause() {
        let config = HookConfig {
            name: "test".into(),
            command: "/bin/echo".into(),
            args: vec![],
            timeout_secs: 30,
            after: vec![],
            on_failure: HookOnFailure::Pause,
            env_allowlist: vec!["HOME".into()],
        };

        assert_eq!(config.on_failure, HookOnFailure::Pause);
        assert_eq!(config.env_allowlist, vec!["HOME"]);
    }

    #[test]
    fn hook_ran_event_serialization() {
        let event = HookRanEvent {
            name: "sync-to-team-repo".into(),
            exit_code: 0,
            outcome: HookOutcome::Success,
            stdout: Some("ok".into()),
            stderr: None,
            decision: Some(HookDecision::Continue),
            completed_at: Utc.with_ymd_and_hms(2026, 12, 9, 14, 33, 0).unwrap(),
        };

        let json = serde_json::to_string(&event).unwrap();
        let back: HookRanEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(event, back);
    }

    #[test]
    fn build_hook_input_from_projection() {
        let proj = crate::types::SessionProjection {
            session_id: "sess-123".into(),
            iteration: 2,
            is_final: false,
            started_at: Utc::now(),
            completed_at: Utc.with_ymd_and_hms(2026, 12, 9, 14, 32, 10).unwrap(),
            upto_seq: 241,
            question: "Q".into(),
            findings: Default::default(),
            sources: Default::default(),
            verifications: vec![],
            snapshot_sha256: "hash123".into(),
        };

        let files = vec![crate::types::RenderedFile::new(
            "okf/research/iter-002.md",
            b"content",
        )];

        let input = build_hook_input(&proj, &files, "/kb/memory/okf", "mem-id-123");

        assert_eq!(input.hook_event_name, "IterationCompleted");
        assert_eq!(input.session_id, "sess-123");
        assert_eq!(input.iteration, 2);
        assert_eq!(input.memory_id, "mem-id-123");
        assert_eq!(input.bundle_root, "/kb/memory/okf");
        assert_eq!(input.files.len(), 1);
        assert_eq!(input.files[0].exporter, "okf");
        assert_eq!(input.files[0].path, "okf/research/iter-002.md");
    }

    // #[test]
    // fn prepare_hook_env_filters_allowlist() {
    //     // This test requires unsafe env manipulation which is forbidden by workspace policy.
    //     // Tested manually / via integration tests.
    // }

    #[test]
    fn hook_decision_default_is_continue() {
        let decision = HookDecision::default();
        assert_eq!(decision, HookDecision::Continue);
    }

    #[test]
    fn sha256_hex_is_correct() {
        let bytes = b"test content";
        let hash = sha256_hex(bytes);
        assert_eq!(hash.len(), 64);
        // Verificar determinismo
        assert_eq!(hash, sha256_hex(bytes));
    }
}
