//! Spike 0.5 (ADR-012): matriz stdio que compara `kit-mcp` (agora sobre `rmcp` 3.13) com o
//! servidor de referência `rmcp_server`, validando a paridade de handshake, descoberta e o
//! contrato do produto preservado atrás da costura (`R5`, `R9`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::time::Duration;

use chieko_spikes::mcp::{Reply, run_scenario, scenarios};
use serde_json::Value;

const KIT: &str = env!("CARGO_BIN_EXE_kit_server");
const RMCP: &str = env!("CARGO_BIN_EXE_rmcp_server");

async fn replies(binary: &str, id: &str) -> Vec<Reply> {
    let scenario = scenarios().into_iter().find(|s| s.id == id).unwrap();
    run_scenario(Path::new(binary), &scenario, Duration::from_secs(2))
        .await
        .unwrap()
        .replies
}

fn json(reply: &Reply) -> &Value {
    match reply {
        Reply::Json(v) => v,
        other => panic!("esperava JSON, veio {other:?}"),
    }
}

fn error_code(reply: &Reply) -> i64 {
    json(reply)["error"]["code"].as_i64().unwrap()
}

#[tokio::test]
async fn every_legacy_revision_is_echoed_by_both_and_unknown_gets_the_newest_legacy() {
    for (id, version) in [
        ("L1", "2024-11-05"),
        ("L2", "2025-03-26"),
        ("L3", "2025-06-18"),
        ("L4", "2025-11-25"),
    ] {
        for binary in [KIT, RMCP] {
            let r = replies(binary, id).await;
            assert_eq!(json(&r[0])["result"]["protocolVersion"], version, "{id}");
            assert_eq!(json(&r[1])["result"]["tools"].as_array().unwrap().len(), 2);
            assert_eq!(json(&r[2])["result"]["content"][0]["text"], "oi");
        }
    }
    for binary in [KIT, RMCP] {
        let r = replies(binary, "L5").await;
        assert_eq!(json(&r[0])["result"]["protocolVersion"], "2025-11-25");
    }
}

#[tokio::test]
async fn modern_era_works_without_a_handshake_in_both_and_rejects_unknown_versions_with_32022() {
    for binary in [KIT, RMCP] {
        let r = replies(binary, "M2").await;
        for reply in &r {
            assert_eq!(json(reply)["result"]["resultType"], "complete");
        }
        assert_eq!(error_code(&replies(binary, "M3").await[0]), -32022);
        assert_eq!(error_code(&replies(binary, "M6").await[0]), -32022);
        assert_eq!(error_code(&replies(binary, "M4").await[0]), -32602);
    }
}

#[tokio::test]
async fn discover_and_32022_advertise_all_five_revisions_in_both_servers() {
    let expected = serde_json::json!([
        "2024-11-05",
        "2025-03-26",
        "2025-06-18",
        "2025-11-25",
        "2026-07-28"
    ]);
    for binary in [KIT, RMCP] {
        let discover = replies(binary, "M1").await;
        assert_eq!(json(&discover[0])["result"]["supportedVersions"], expected);
        let err = replies(binary, "M3").await;
        assert_eq!(json(&err[0])["error"]["data"]["supported"], expected);
    }
}

#[tokio::test]
async fn kit_matches_accepted_rmcp_protocol_rules_and_keeps_unknown_tool_parity() {
    // server/discover sem `_meta`: ambos exigem `_meta` (-32602).
    assert_eq!(error_code(&replies(KIT, "M5").await[0]), -32602);
    assert_eq!(error_code(&replies(RMCP, "M5").await[0]), -32602);
    // Método desconhecido antes do initialize: ambos devolvem -32602 (ADR-012 R5).
    assert_eq!(error_code(&replies(KIT, "U1").await[0]), -32602);
    assert_eq!(error_code(&replies(RMCP, "U1").await[0]), -32602);
    // tools/list sem initialize e sem `_meta`: ambos recusam (-32602).
    assert_eq!(error_code(&replies(KIT, "U2").await[0]), -32602);
    assert_eq!(error_code(&replies(RMCP, "U2").await[0]), -32602);
    // JSON malformado: ambos ficam em silêncio e seguem vivos para o próximo initialize.
    for binary in [KIT, RMCP] {
        let r = replies(binary, "U4").await;
        assert_eq!(r[0], Reply::Silence);
        assert_eq!(json(&r[1])["result"]["protocolVersion"], "2025-06-18");
    }
    // Contrato do produto (R9 / D-mcp-2): tool inexistente continua texto sem isError no
    // `kit-mcp`, mesmo usando `rmcp` por baixo; o `rmcp_server` cru devolve erro -32602.
    let kit = replies(KIT, "T1").await;
    let rmcp = replies(RMCP, "T1").await;
    assert_eq!(json(&kit[1])["result"]["isError"], false);
    assert_eq!(
        json(&kit[1])["result"]["content"][0]["text"],
        "Unknown tool: nao_existe"
    );
    assert_eq!(error_code(&rmcp[1]), -32602);
    // `ping` moderno continua respondendo nos dois.
    for binary in [KIT, RMCP] {
        assert!(
            json(&replies(binary, "M7").await[0])
                .get("result")
                .is_some()
        );
    }
}
