//! Phase 13 Polyglot Performance & Memory Benchmark Suite (`cargo run --release --example bench_v4_7_polyglot`).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;
use son_config::SonConfig;
use son_python_runtime::PythonRuntimeManager;
use son_runtime::CircuitBreakerRegistry;
use son_security::SecurityAuditLogger;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() {
    let dir = TempDir::new().expect("temp");
    let mut cfg = SonConfig::load_from_root(dir.path()).expect("cfg");
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    cfg.paths.python_dir = PathBuf::from(r"C:\AI\SON\python");
    cfg.paths.ensure_directories().expect("dirs");
    let cfg = Arc::new(cfg);
    let audit = Arc::new(SecurityAuditLogger::new(
        cfg.paths.logs_dir.join("bench_audit.jsonl"),
    ));
    let mgr = PythonRuntimeManager::new(
        Arc::clone(&cfg),
        audit,
        None,
        Arc::new(CircuitBreakerRegistry::new()),
    );

    // Prepare small & large extraction fixtures (~1 KB vs ~400 KB)
    let small_txt = cfg.paths.data_dir.join("small.txt");
    fs::write(
        &small_txt,
        "SON polyglot small document benchmark payload.\n".repeat(16),
    )
    .unwrap();
    let large_txt = cfg.paths.data_dir.join("large.txt");
    fs::write(&large_txt, "SON polyglot large document benchmark payload line for extraction throughput measurement.\n".repeat(5000)).unwrap();

    // 1. Cold worker startup (`document_worker`)
    let t0 = Instant::now();
    let doc_w = mgr
        .start_worker("document_worker")
        .await
        .expect("start doc");
    let doc_cold_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // 2. Warm worker restart / idempotent start check
    let t1 = Instant::now();
    let _ = mgr.start_worker("document_worker").await.expect("warm doc");
    let doc_warm_check_ms = t1.elapsed().as_secs_f64() * 1000.0;

    // 3. Small document extraction roundtrip (10 runs)
    let mut small_latencies = Vec::with_capacity(10);
    for _ in 0..10 {
        let s = Instant::now();
        let _ = mgr
            .invoke(
                "document_worker",
                "extract_text",
                json!({ "path": small_txt }),
                "b_small",
                CancellationToken::new(),
            )
            .await
            .expect("small extract");
        small_latencies.push(s.elapsed().as_secs_f64() * 1000.0);
    }
    let avg_small_ms = small_latencies.iter().sum::<f64>() / small_latencies.len() as f64;

    // 4. Large document extraction roundtrip
    let t_large = Instant::now();
    let large_out = mgr
        .invoke(
            "document_worker",
            "extract_text",
            json!({ "path": large_txt }),
            "b_large",
            CancellationToken::new(),
        )
        .await
        .expect("large extract");
    let large_extract_ms = t_large.elapsed().as_secs_f64() * 1000.0;

    // 5. Cold AI/ML worker start & rerank + memory footprint
    let t_ml = Instant::now();
    let _ = mgr.start_worker("ai_ml_worker").await.expect("start ml");
    let ml_cold_ms = t_ml.elapsed().as_secs_f64() * 1000.0;

    let docs: Vec<_> = (0..50)
        .map(|i| json!({ "id": format!("doc_{i}"), "text": format!("Candidate passage {i} about Rust Python workflow security") }))
        .collect();
    let t_rerank = Instant::now();
    let ml_out = mgr
        .invoke(
            "ai_ml_worker",
            "rerank_documents",
            json!({ "query": "Rust workflow security", "documents": docs, "top_k": 5 }),
            "b_ml",
            CancellationToken::new(),
        )
        .await
        .expect("rerank");
    let rerank_ms = t_rerank.elapsed().as_secs_f64() * 1000.0;

    // 6. Graceful shutdown & idle RSS timing
    let doc_idle_out = mgr
        .invoke(
            "document_worker",
            "extract_metadata",
            json!({ "path": small_txt }),
            "b_meta",
            CancellationToken::new(),
        )
        .await
        .expect("meta");
    let snap_before_stop = mgr.snapshot_async().await;
    let t_stop = Instant::now();
    mgr.shutdown_all().await;
    let shutdown_ms = t_stop.elapsed().as_secs_f64() * 1000.0;

    // 7. Crash recovery restart timing
    let _ = mgr
        .start_worker("document_worker")
        .await
        .expect("restart doc");
    let t_rec = Instant::now();
    let _ = mgr.stop_worker("document_worker").await.expect("stop");
    let _ = mgr
        .start_worker("document_worker")
        .await
        .expect("recover start");
    let recovery_restart_ms = t_rec.elapsed().as_secs_f64() * 1000.0;
    mgr.shutdown_all().await;

    let doc_rss = snap_before_stop
        .workers
        .iter()
        .find(|w| w.worker_id == "document_worker")
        .map_or(0.0, |w| w.peak_rss_mb);
    let ml_rss = snap_before_stop
        .workers
        .iter()
        .find(|w| w.worker_id == "ai_ml_worker")
        .map_or(0.0, |w| w.peak_rss_mb);

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "document_worker_cold_startup_ms": (doc_cold_ms * 100.0).round() / 100.0,
            "document_worker_warm_check_ms": (doc_warm_check_ms * 100.0).round() / 100.0,
            "small_document_extract_avg_ms": (avg_small_ms * 100.0).round() / 100.0,
            "large_document_extract_ms": (large_extract_ms * 100.0).round() / 100.0,
            "large_doc_truncated": large_out.result["truncated"],
            "ai_ml_worker_cold_startup_ms": (ml_cold_ms * 100.0).round() / 100.0,
            "ai_ml_rerank_50_docs_ms": (rerank_ms * 100.0).round() / 100.0,
            "document_worker_peak_rss_mb": doc_rss,
            "document_worker_idle_rss_mb": doc_idle_out.metadata["rss_mb"],
            "ai_ml_worker_peak_rss_mb": ml_rss,
            "ai_ml_worker_metadata_rss_mb": ml_out.metadata["rss_mb"],
            "graceful_shutdown_all_ms": (shutdown_ms * 100.0).round() / 100.0,
            "worker_stop_start_recovery_ms": (recovery_restart_ms * 100.0).round() / 100.0,
            "python_version": doc_w.python_version,
        }))
        .unwrap()
    );
}
