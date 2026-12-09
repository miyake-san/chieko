//! Spike 0.5 (ADR-012): executa a matriz de cenários stdio contra `kit_server` e `rmcp_server`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::time::Duration;

use chieko_spikes::mcp::{Reply, run_scenario, scenarios};

#[tokio::test]
async fn both_servers_complete_every_scenario_and_exit_cleanly_on_eof() {
    let kit = Path::new(env!("CARGO_BIN_EXE_kit_server"));
    let rmcp = Path::new(env!("CARGO_BIN_EXE_rmcp_server"));
    let wait = Duration::from_millis(500);

    for scenario in scenarios() {
        let k = run_scenario(kit, &scenario, wait).await.unwrap();
        let r = run_scenario(rmcp, &scenario, wait).await.unwrap();

        assert!(
            k.exited_on_eof,
            "kit-mcp não saiu no EOF em {}",
            scenario.id
        );
        assert!(r.exited_on_eof, "rmcp não saiu no EOF em {}", scenario.id);
        assert!(
            k.replies
                .iter()
                .all(|rep| !matches!(rep, Reply::NotJson(_))),
            "stdout sujo no kit-mcp em {}: {:?}",
            scenario.id,
            k.replies
        );
        assert!(
            r.replies
                .iter()
                .all(|rep| !matches!(rep, Reply::NotJson(_))),
            "stdout sujo no rmcp em {}: {:?}",
            scenario.id,
            r.replies
        );
    }
}
