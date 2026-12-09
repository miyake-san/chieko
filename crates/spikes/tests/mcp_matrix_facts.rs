//! Spike 0.5 (ADR-012): fatos medidos da matriz stdio que o relatório cita. Se o `rmcp` (ou o
//! `kit-mcp`) mudar, estes testes quebram e o relatório precisa ser revisto.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::time::Duration;

use chieko_spikes::mcp::{Reply, run_scenario, scenarios};
use serde_json::Value;

const KIT: &str = env!("CARGO_BIN_EXE_kit_server");
const RMCP: &str = env!("CARGO_BIN_EXE_rmcp_server");

async fn replies(binary: &str, id: &str) -> Vec<Reply> {
    let scenario = scenarios().into_iter().find(|s| s.id == id).unwrap();
    run_scenario(Path::new(binary), &scenario, Duration::from_millis(800))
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
async fn discover_advertises_different_version_lists() {
    let kit = replies(KIT, "M1").await;
    let rmcp = replies(RMCP, "M1").await;
    assert_eq!(
        json(&kit[0])["result"]["supportedVersions"],
        serde_json::json!(["2026-07-28"])
    );
    assert_eq!(
        json(&rmcp[0])["result"]["supportedVersions"],
        serde_json::json!([
            "2024-11-05",
            "2025-03-26",
            "2025-06-18",
            "2025-11-25",
            "2026-07-28"
        ])
    );
    // O `data.supported` do -32022 repete a mesma lista em cada servidor.
    let kit_err = replies(KIT, "M3").await;
    let rmcp_err = replies(RMCP, "M3").await;
    assert_eq!(
        json(&kit_err[0])["error"]["data"]["supported"],
        serde_json::json!(["2026-07-28"])
    );
    assert_eq!(
        json(&rmcp_err[0])["error"]["data"]["supported"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
}

#[tokio::test]
async fn the_servers_disagree_on_bare_requests_malformed_json_and_unknown_tools() {
    // server/discover sem `_meta`: kit-mcp responde; rmcp exige o `_meta` (-32602).
    assert!(json(&replies(KIT, "M5").await[0]).get("result").is_some());
    assert_eq!(error_code(&replies(RMCP, "M5").await[0]), -32602);
    // Método desconhecido antes do initialize: -32601 no kit-mcp; -32602 no rmcp.
    assert_eq!(error_code(&replies(KIT, "U1").await[0]), -32601);
    assert_eq!(error_code(&replies(RMCP, "U1").await[0]), -32602);
    // tools/list sem initialize e sem `_meta`: kit-mcp serve; rmcp recusa.
    assert!(json(&replies(KIT, "U2").await[0]).get("result").is_some());
    assert_eq!(error_code(&replies(RMCP, "U2").await[0]), -32602);
    // JSON malformado: kit-mcp devolve -32700; rmcp fica em silêncio, e ambos seguem vivos.
    let kit = replies(KIT, "U4").await;
    let rmcp = replies(RMCP, "U4").await;
    assert_eq!(error_code(&kit[0]), -32700);
    assert_eq!(rmcp[0], Reply::Silence);
    assert_eq!(json(&kit[1])["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(json(&rmcp[1])["result"]["protocolVersion"], "2025-06-18");
    // Tool inexistente: texto sem isError no kit-mcp (paridade com o Python); erro -32602 no rmcp.
    let kit = replies(KIT, "T1").await;
    let rmcp = replies(RMCP, "T1").await;
    assert_eq!(json(&kit[1])["result"]["isError"], false);
    assert_eq!(error_code(&rmcp[1]), -32602);
    // `ping` moderno continua respondendo nos dois (a spec 2026-07-28 o removeu).
    for binary in [KIT, RMCP] {
        assert!(
            json(&replies(binary, "M7").await[0])
                .get("result")
                .is_some()
        );
    }
}
