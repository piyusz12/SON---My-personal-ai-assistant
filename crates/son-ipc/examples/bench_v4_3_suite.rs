use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use son_config::SonConfig;
use son_core::{HostAgent, IpcMessageEnvelope, IpcResponseEnvelope, SonOrchestrator};
use son_ipc::{serve_http_listener, serve_named_pipe, serve_websocket, ProtocolDispatcher};
use son_memory::{StructuredMemory, VectorStore};
use son_models::OllamaClient;
use son_runtime::{EventBus, HealthMonitor};
use son_security::policy::RiskTier;
use son_security::{
    ApprovalManager, IdentityManager, SecurityAuditLogger, SecurityPolicyEngine, SessionManager,
};
use son_tools::{DefensiveToolRegistry, ToolCategory, ToolDefinition};
use son_windows::{
    NativeProcessManager, ScreenInputController, SystemMonitor, UiaClient, WindowManager,
};
use son_workflow::{
    CompletionCondition, WorkflowEngine, WorkflowEngineConfig, WorkflowPlan, WorkflowStepSpec,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ClientOptions;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
struct Stats {
    name: &'static str,
    samples_ms: Vec<f64>,
    median_ms: f64,
    p95_ms: f64,
    mean_ms: f64,
    throughput_ops_sec: f64,
}

fn summarize(name: &'static str, mut samples_ms: Vec<f64>) -> Stats {
    samples_ms.sort_by(|a, b| a.total_cmp(b));
    let n = samples_ms.len().max(1);
    let median_ms = samples_ms[n / 2];
    let p95_idx = ((n as f64) * 0.95).ceil() as usize;
    let p95_ms = samples_ms[p95_idx.min(n).saturating_sub(1)];
    let total_ms: f64 = samples_ms.iter().sum();
    let mean_ms = total_ms / (n as f64);
    let throughput_ops_sec = if total_ms > 0.0 {
        (n as f64) / (total_ms / 1000.0)
    } else {
        0.0
    };
    Stats {
        name,
        samples_ms,
        median_ms,
        p95_ms,
        mean_ms,
        throughput_ops_sec,
    }
}

fn print_stat(s: &Stats) {
    println!(
        "{:<48} n={:<4} median={:>8.3} ms  p95={:>8.3} ms  mean={:>8.3} ms  tput={:>10.1} ops/s",
        s.name,
        s.samples_ms.len(),
        s.median_ms,
        s.p95_ms,
        s.mean_ms,
        s.throughput_ops_sec
    );
}

fn measure_sync<F>(
    name: &'static str,
    warmup: usize,
    iters: usize,
    mut f: F,
) -> Result<Stats, Box<dyn std::error::Error>>
where
    F: FnMut(usize) -> Result<(), Box<dyn std::error::Error>>,
{
    for i in 0..warmup {
        f(i)?;
    }
    let mut samples = Vec::with_capacity(iters);
    for i in 0..iters {
        let t = Instant::now();
        f(i)?;
        samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let st = summarize(name, samples);
    print_stat(&st);
    Ok(st)
}

fn deterministic_vec(seed: usize, dim: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(dim);
    let mut s = (seed as u64)
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    for d in 0..dim {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407 ^ (d as u64));
        let unit = ((s >> 32) as f32) / (u32::MAX as f32);
        v.push(unit * 2.0 - 1.0);
    }
    v
}

fn reference_cosine_f64(a: &[f32], b: &[f32]) -> f64 {
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = f64::from(x);
        let yf = f64::from(y);
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        dot / denom
    }
}

fn process_rss_mb() -> f64 {
    let pid = std::process::id();
    if let Ok(mut sys) = sysinfo::System::new() {
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]),
            true,
            sysinfo::ProcessRefreshKind::nothing().with_memory(),
        );
        if let Some(p) = sys.process(sysinfo::Pid::from_u32(pid)) {
            return (p.memory() as f64) / (1024.0 * 1024.0);
        }
    }
    0.0
}

fn inspect_sqlite_pragmas(path: &std::path::Path) -> Result<String, rusqlite::Error> {
    let conn = rusqlite::Connection::open(path)?;
    let jm: String = conn.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?;
    let sync: i64 = conn.query_row("PRAGMA synchronous;", [], |r| r.get(0))?;
    let bt: i64 = conn.query_row("PRAGMA busy_timeout;", [], |r| r.get(0))?;
    let cs: i64 = conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?;
    let ts: i64 = conn.query_row("PRAGMA temp_store;", [], |r| r.get(0))?;
    let ms: i64 = conn.query_row("PRAGMA mmap_size;", [], |r| r.get(0))?;
    Ok(format!(
        "journal_mode={jm} synchronous={sync} busy_timeout={bt} cache_size={cs} temp_store={ts} mmap_size={ms}"
    ))
}

async fn run_sqlite_benchmarks(root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("\n=== A. SQLITE STRUCTURED MEMORY BENCHMARKS ===");
    for &scale in &[1_000usize, 10_000, 100_000] {
        let db_path = root.join(format!("structured_{scale}.db"));
        let t_init = Instant::now();
        let mem = Arc::new(StructuredMemory::open(&db_path)?);
        let init_ms = t_init.elapsed().as_secs_f64() * 1000.0;

        let t_seed = Instant::now();
        {
            // Seed via transactional connection when populating synthetic fixtures quickly
            let conn = rusqlite::Connection::open(&db_path)?;
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = tx.prepare(
                    "INSERT OR REPLACE INTO facts (fact, category, confidence, created_at) VALUES (?1, ?2, 1.0, '2026-12-02T00:00:00Z')",
                )?;
                for i in 0..scale {
                    let cat = match i % 4 {
                        0 => "architecture",
                        1 => "preferences",
                        2 => "system",
                        _ => "general",
                    };
                    stmt.execute(rusqlite::params![format!("Synthetic fact #{i}"), cat])?;
                }
            }
            tx.commit()?;
        }
        let seed_ms = t_seed.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[scale={scale}] init={init_ms:.2} ms, tx_seed={seed_ms:.2} ms ({:.0} rows/s), live={:?} | disk={}",
            (scale as f64) / (seed_ms / 1000.0).max(0.0001),
            mem.runtime_pragmas()?,
            inspect_sqlite_pragmas(&db_path)?
        );

        let single_iters = if scale <= 10_000 { 50 } else { 25 };
        measure_sync("sqlite_single_insert", 5, single_iters, |i| {
            mem.store_fact(&format!("Single write {scale}_{i}"), "bench", 1.0)?;
            Ok(())
        })?;
        measure_sync("sqlite_pref_lookup", 10, 100, |i| {
            let _ = mem.get_preference(&format!("k_{}", i % 10))?;
            Ok(())
        })?;
        measure_sync("sqlite_filtered_get_facts_50", 5, 50, |_| {
            let rows = mem.get_facts(Some("architecture"), 50)?;
            if rows.is_empty() {
                return Err("expected architecture facts".into());
            }
            Ok(())
        })?;
        measure_sync("sqlite_table_counts", 5, 40, |_| {
            let _ = mem.table_counts()?;
            Ok(())
        })?;

        if scale == 10_000 {
            // Concurrent readers + writers test
            let t_conc = Instant::now();
            let mut handles = Vec::new();
            for r_idx in 0..8usize {
                let m = Arc::clone(&mem);
                handles.push(tokio::task::spawn_blocking(
                    move || -> Result<usize, String> {
                        for j in 0..50 {
                            if j % 5 == 0 && r_idx < 2 {
                                m.store_fact(&format!("Conc fact {r_idx}_{j}"), "conc", 1.0)
                                    .map_err(|e| e.to_string())?;
                            } else {
                                let _ = m
                                    .get_facts(Some("architecture"), 20)
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                        Ok(50)
                    },
                ));
            }
            let mut total_ops = 0usize;
            for h in handles {
                total_ops += h.await??;
            }
            let conc_ms = t_conc.elapsed().as_secs_f64() * 1000.0;
            println!(
                "sqlite_concurrent_8_threads (400 ops on 10k)     total={conc_ms:>8.2} ms  tput={:>10.1} ops/s",
                (total_ops as f64) / (conc_ms / 1000.0)
            );
        }

        // Re-open / recovery overhead
        let t_reopen = Instant::now();
        let _reopened = StructuredMemory::open(&db_path)?;
        println!(
            "sqlite_reopen_recovery (scale={scale})            {:.3} ms",
            t_reopen.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(())
}

async fn run_vector_benchmarks(root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("\n=== B. VECTOR MEMORY BENCHMARKS & CORRECTNESS ===");
    let dim = 768usize;
    let query_vec = deterministic_vec(999_999, dim);

    for &scale in &[1_000usize, 10_000, 100_000] {
        let db_path = root.join(format!("vectors_{scale}.db"));
        let store = Arc::new(VectorStore::open(&db_path)?);

        // Seed vectors via SQLite transaction (bench setup) so 100k fixtures build fast
        let t_seed = Instant::now();
        {
            let conn = rusqlite::Connection::open(&db_path)?;
            conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = tx.prepare(
                    "INSERT OR REPLACE INTO vector_documents (id, collection, text_content, metadata_json, embedding_blob, dimension, created_at) VALUES (?1, 'facts', ?2, ?3, ?4, ?5, '2026-12-02T00:00:00Z')",
                )?;
                let mut blob = Vec::with_capacity(dim * 4);
                for i in 0..scale {
                    let v = deterministic_vec(i, dim);
                    blob.clear();
                    for f in &v {
                        blob.extend_from_slice(&f.to_le_bytes());
                    }
                    let meta = if i % 10 == 0 {
                        r#"{"category":"priority"}"#
                    } else {
                        r#"{"category":"general"}"#
                    };
                    stmt.execute(rusqlite::params![
                        format!("vec_{i}"),
                        format!("Vector doc {i}"),
                        meta,
                        blob,
                        dim as i64
                    ])?;
                }
            }
            tx.commit()?;
        }
        let seed_ms = t_seed.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[vector scale={scale}, dim={dim}] seed={seed_ms:.2} ms, live={:?}, RSS={:.2} MB",
            store.runtime_pragmas()?,
            process_rss_mb()
        );

        // Exact correctness check against f64 reference on 1k dataset
        if scale == 1_000 {
            let hits = store.query("facts", &query_vec, 5)?;
            let mut expected: Vec<(String, f64)> = (0..scale)
                .map(|i| {
                    (
                        format!("vec_{i}"),
                        reference_cosine_f64(&query_vec, &deterministic_vec(i, dim)),
                    )
                })
                .collect();
            expected.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (rank, (hit, (exp_id, exp_score))) in hits.iter().zip(expected.iter()).enumerate() {
                let diff = (f64::from(hit.score) - *exp_score).abs();
                if hit.id != *exp_id || diff > 1e-5 {
                    return Err(format!(
                        "Vector correctness mismatch at rank {rank}: got {} ({:.6}), expected {exp_id} ({exp_score:.6})",
                        hit.id, hit.score
                    )
                    .into());
                }
            }
            println!(
                "vector_correctness_vs_f64_reference (top-5)      EXACT MATCH (max delta < 1e-5)"
            );

            // Single insert measurement
            measure_sync("vector_single_upsert_768d", 3, 25, |i| {
                let v = deterministic_vec(50_000 + i, dim);
                let _ = store.upsert("facts", Some(&format!("up_{i}")), "upsert", &v, "{}")?;
                Ok(())
            })?;
        }

        let iters = if scale <= 10_000 { 25 } else { 7 };
        measure_sync(
            match scale {
                1_000 => "vector_topk_scan_1k_768d",
                10_000 => "vector_topk_scan_10k_768d",
                _ => "vector_topk_scan_100k_768d",
            },
            2,
            iters,
            |_| {
                let res = store.query("facts", &query_vec, 5)?;
                if res.len() != 5 {
                    return Err("expected 5 hits".into());
                }
                Ok(())
            },
        )?;

        if scale == 10_000 {
            let t_conc = Instant::now();
            let mut handles = Vec::new();
            for _ in 0..4 {
                let st = Arc::clone(&store);
                let q = query_vec.clone();
                handles.push(tokio::task::spawn_blocking(
                    move || -> Result<usize, String> {
                        for _ in 0..10 {
                            let _ = st.query("facts", &q, 5).map_err(|e| e.to_string())?;
                        }
                        Ok(10)
                    },
                ));
            }
            for h in handles {
                let _ = h.await??;
            }
            let conc_ms = t_conc.elapsed().as_secs_f64() * 1000.0;
            println!(
                "vector_concurrent_4_readers (40 scans on 10k)    total={conc_ms:>8.2} ms  tput={:>10.1} scans/s",
                40.0 / (conc_ms / 1000.0)
            );
        }
    }
    Ok(())
}

async fn run_ollama_benchmarks(live_host: &str) -> Result<(), Box<dyn std::error::Error>> {
    println!("\n=== C. OLLAMA & EMBEDDING CACHE BENCHMARKS ===");
    let offline_client = OllamaClient::new("http://127.0.0.1:9");
    let t_unavail = Instant::now();
    let healthy_off = offline_client.is_healthy().await;
    println!(
        "ollama_unavailable_health_probe                  healthy={healthy_off} latency={:.2} ms",
        t_unavail.elapsed().as_secs_f64() * 1000.0
    );

    let live = OllamaClient::new(live_host);
    if !live.is_healthy().await {
        println!("ollama_live_benchmarks                           SKIPPED (no Ollama running at {live_host})");
        return Ok(());
    }

    let models = live.list_models().await.unwrap_or_default();
    println!(
        "ollama_installed_models                          count={} ({:?})",
        models.len(),
        models
    );

    let embed_model = models.iter().find(|m| m.contains("nomic-embed")).cloned();
    if let Some(ref em) = embed_model {
        let sample = vec!["SON performance engineering baseline text 1".to_string()];
        let t_cold = Instant::now();
        let _ = live.embed(em, &sample).await?;
        let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;

        let t_cached = Instant::now();
        for _ in 0..1000 {
            let _ = live.embed(em, &sample).await?;
        }
        let cached_total_ms = t_cached.elapsed().as_secs_f64() * 1000.0;
        println!("ollama_embed_cold ({em})              latency={cold_ms:>8.2} ms",);
        println!(
            "ollama_embed_cached_hit (1000 iters)             mean={:.4} ms  tput={:.0} ops/s",
            cached_total_ms / 1000.0,
            1000.0 / (cached_total_ms / 1000.0).max(0.00001)
        );

        let batch: Vec<String> = (0..16)
            .map(|i| {
                format!(
                    "SON batch embedding item #{i} unique payload {}",
                    std::process::id()
                )
            })
            .collect();
        let t_batch = Instant::now();
        let out = live.embed(em, &batch).await?;
        println!(
            "ollama_embed_batch_16_misses                     latency={:.2} ms (dim={})",
            t_batch.elapsed().as_secs_f64() * 1000.0,
            out.first().map_or(0, Vec::len)
        );
    }

    let chat_model = models
        .iter()
        .find(|m| !m.contains("embed") && !m.contains("vl"))
        .cloned();
    if let Some(cm) = chat_model {
        let req = son_models::ChatRequest {
            model: cm.clone(),
            messages: vec![son_models::ChatMessage::user("Reply with exactly OK.")],
            tools: Vec::new(),
            temperature: 0.0,
            num_ctx: 2048,
            think: Some(false),
        };
        let t1 = Instant::now();
        let r1 = live.chat(&req).await?;
        println!(
            "ollama_chat_first ({cm})              wall={:.2} ms  reported_total={:.2} ms",
            t1.elapsed().as_secs_f64() * 1000.0,
            r1.total_ms
        );
        let t2 = Instant::now();
        let r2 = live.chat(&req).await?;
        println!(
            "ollama_chat_warm ({cm})               wall={:.2} ms  reported_total={:.2} ms",
            t2.elapsed().as_secs_f64() * 1000.0,
            r2.total_ms
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let stream_req = req.clone();
        let drain = tokio::spawn(async move {
            let mut chunks = 0usize;
            while let Some(_c) = rx.recv().await {
                chunks += 1;
            }
            chunks
        });
        let rs = live.chat_stream(&stream_req, tx).await?;
        let chunks = drain.await.unwrap_or(0);
        println!(
            "ollama_chat_stream ({cm})             ttft={:.2} ms  total={:.2} ms  chunks={chunks}",
            rs.ttft_ms, rs.total_ms
        );
    }
    Ok(())
}

async fn run_workflow_and_windows_benchmarks(
    root: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("\n=== D. WORKFLOW ENGINE BENCHMARKS ===");
    let dir = TempDir::new_in(root)?;
    let mem_dir = dir.path().join("memory");
    let db_path = mem_dir.join("son_workflows.db");
    let identity = Arc::new(IdentityManager::new());
    let sessions = Arc::new(SessionManager::default());
    let approvals = Arc::new(ApprovalManager::default());
    let audit = Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl")));
    let policy = Arc::new(SecurityPolicyEngine::new(
        Arc::clone(&identity),
        Arc::clone(&approvals),
        Arc::clone(&audit),
    ));
    let registry = DefensiveToolRegistry::new();
    registry.register(
        ToolDefinition {
            name: "get_system_info".to_string(),
            description: "Sysinfo".to_string(),
            category: ToolCategory::Monitoring,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Low,
            timeout_seconds: 10.0,
            requires_approval: false,
            parameters: HashMap::new(),
            required: vec![],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        Some(Arc::new(|_| {
            Box::pin(async {
                let (cpu, _, used, _) = SystemMonitor::cpu_and_memory();
                Ok(json!({ "cpu": cpu, "ram_mb": used / (1024 * 1024) }))
            })
        })),
    );
    policy.allow_tool("get_system_info");
    let executor = Arc::new(son_execution::ActionExecutor::new(
        registry.clone(),
        Arc::clone(&policy),
    ));
    let router = Arc::new(son_execution::ExecutionRouter::new(
        registry.clone(),
        executor,
    ));
    let memory = Arc::new(son_memory::MemoryManager::open(&mem_dir)?);
    let ollama = Arc::new(OllamaClient::new("http://127.0.0.1:9"));
    let gpu = Arc::new(son_models::GpuManager::new());
    let events = Arc::new(EventBus::new(128));
    let _health = HealthMonitor::new();

    let engine = WorkflowEngine::open(
        &db_path,
        WorkflowEngineConfig::default(),
        registry.clone(),
        policy,
        identity,
        sessions,
        approvals,
        audit,
        router,
        memory,
        ollama,
        gpu,
        events,
        "nomic-embed-text:latest".to_string(),
        CancellationToken::new(),
    )?;

    let mut wf_samples = Vec::with_capacity(10);
    for idx in 0..10usize {
        let t = Instant::now();
        let rec = engine.create_workflow(
            &format!("Bench workflow #{idx}"),
            "usr_primary",
            "sess_bench",
        )?;
        let step = |id: &str, title: &str, deps: Vec<String>| WorkflowStepSpec {
            step_id: id.to_string(),
            title: title.to_string(),
            description: "Benchmark sysinfo step".to_string(),
            tool_name: "get_system_info".to_string(),
            arguments: json!({}),
            dependencies: deps,
            expected_result: "Telemetry JSON".to_string(),
            risk_tier: "low".to_string(),
            requires_approval: false,
            retry_eligible: false,
            idempotent: true,
            max_retries: 0,
            timeout_seconds: 10.0,
            required: true,
            completion_condition: CompletionCondition::NonEmptyOutput,
        };
        let plan = WorkflowPlan {
            schema_version: "1.0".to_string(),
            planner_model: "bench".to_string(),
            summary: "3-step concurrent sysinfo DAG".to_string(),
            steps: vec![
                step("s1", "S1", vec![]),
                step("s2", "S2", vec![]),
                step("s3", "S3", vec!["s1".to_string(), "s2".to_string()]),
            ],
        };
        engine
            .plan_workflow(&rec.workflow_id, Some(plan), None, "usr_primary", false)
            .await?;
        let detail = engine.execute_workflow_blocking(&rec.workflow_id).await?;
        let _events = engine.get_events(&detail.workflow.workflow_id, 0, 100)?;
        wf_samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    print_stat(&summarize(
        "workflow_3step_create_plan_exec_events",
        wf_samples,
    ));

    measure_sync("tool_registry_to_ollama_tools_cached", 5, 1000, |_| {
        let _ = registry.to_ollama_tools();
        Ok(())
    })?;

    println!("\n=== E. WINDOWS AUTOMATION, UIA & TELEMETRY BENCHMARKS ===");
    measure_sync("system_monitor_cpu_and_memory_light", 5, 100, |_| {
        let _ = SystemMonitor::cpu_and_memory();
        Ok(())
    })?;
    measure_sync("system_monitor_full_snapshot", 2, 10, |_| {
        let _ = SystemMonitor::snapshot();
        Ok(())
    })?;
    measure_sync("window_manager_enumerate", 3, 25, |_| {
        let _ = WindowManager::list_open_windows("");
        Ok(())
    })?;
    measure_sync("process_manager_is_app_running", 3, 20, |_| {
        let _ = NativeProcessManager::is_app_running("explorer.exe");
        Ok(())
    })?;
    measure_sync("process_manager_list_processes_25", 2, 10, |_| {
        let _ = NativeProcessManager::list_processes(25);
        Ok(())
    })?;
    match measure_sync("screen_capture_primary_jpeg", 1, 5, |_| {
        let cap = ScreenInputController::capture_primary_screen_jpeg(80)?;
        if cap.jpeg_bytes.is_empty() {
            return Err("empty capture".into());
        }
        Ok(())
    }) {
        Ok(_) => {}
        Err(e) => println!("screen_capture_primary_jpeg                      SKIPPED ({e})"),
    }

    // UIA startup + repeated lookup latency on existing shared client
    let t_uia_cold = Instant::now();
    let _ = UiaClient::shared().inspect_window("NonExistentBenchWindowXYZ", 5);
    println!(
        "uia_shared_first_call (STA init + miss)         {:.3} ms",
        t_uia_cold.elapsed().as_secs_f64() * 1000.0
    );
    measure_sync("uia_shared_repeated_lookup", 2, 20, |_| {
        let _ = UiaClient::shared().inspect_window("NonExistentBenchWindowXYZ", 5);
        Ok(())
    })?;
    Ok(())
}

async fn run_ipc_benchmarks(root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("\n=== F. IPC BENCHMARKS (Named Pipe, HTTP, WebSocket) ===");
    let dir = TempDir::new_in(root)?;
    let mut cfg = SonConfig::load()?;
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    let _ = cfg.paths.ensure_directories();
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();
    let cfg = Arc::new(cfg);
    let events = Arc::new(EventBus::new(128));
    let orch = SonOrchestrator::bootstrap(Arc::clone(&cfg), Arc::clone(&events))?;
    let host_agent = Arc::new(HostAgent::new(orch));
    let dispatcher = Arc::new(ProtocolDispatcher::new(host_agent));
    let health = Arc::new(HealthMonitor::new());
    let shutdown = CancellationToken::new();

    // Named pipe server on unique test pipe
    let pipe_name = format!(r"\\.\pipe\son_bench_{}", std::process::id());
    let _pipe_task = tokio::spawn(serve_named_pipe(
        pipe_name.clone(),
        10 * 1024 * 1024,
        Arc::clone(&dispatcher),
        shutdown.clone(),
    ));

    // HTTP server
    let http_listener = TcpListener::bind("127.0.0.1:0").await?;
    let http_addr = http_listener.local_addr()?;
    let _http_task = tokio::spawn(serve_http_listener(
        http_listener,
        Arc::clone(&dispatcher),
        Arc::clone(&health),
        shutdown.clone(),
    ));

    // WebSocket server on ephemeral free port
    let ws_probe = TcpListener::bind("127.0.0.1:0").await?;
    let ws_addr = ws_probe.local_addr()?;
    drop(ws_probe);
    let _ws_task = tokio::spawn(serve_websocket(
        ws_addr.to_string(),
        Arc::clone(&dispatcher),
        Arc::clone(&events),
        shutdown.clone(),
    ));

    tokio::time::sleep(Duration::from_millis(80)).await;

    // 1. Named Pipe small ping + variable payload serialization sizes (1KB, 16KB, 256KB, 2MB)
    let t_conn = Instant::now();
    let mut client = ClientOptions::new().open(&pipe_name)?;
    println!(
        "ipc_named_pipe_connect                           {:.3} ms",
        t_conn.elapsed().as_secs_f64() * 1000.0
    );

    async fn pipe_rtt(
        client: &mut tokio::net::windows::named_pipe::NamedPipeClient,
        action: &str,
        payload: Value,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let env: IpcMessageEnvelope = serde_json::from_value(json!({
            "action": action,
            "request_id": "bench_req",
            "payload": payload,
        }))
        .unwrap_or_else(|_| IpcMessageEnvelope {
            protocol_version: "1.0".to_string(),
            message_id: "m".to_string(),
            request_id: "r".to_string(),
            message_type: "REQUEST".to_string(),
            action: action.to_string(),
            timestamp: 0.0,
            payload: Some(json!({})),
            error: None,
        });
        let bytes = serde_json::to_vec(&env).unwrap_or_default();
        let mut frame = Vec::with_capacity(4 + bytes.len());
        frame.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        frame.extend_from_slice(&bytes);
        client.write_all(&frame).await?;
        client.flush().await?;
        let mut hdr = [0u8; 4];
        client.read_exact(&mut hdr).await?;
        let len = u32::from_be_bytes(hdr) as usize;
        let mut resp = vec![0u8; len];
        client.read_exact(&mut resp).await?;
        let _parsed: IpcResponseEnvelope = serde_json::from_slice(&resp)?;
        Ok(())
    }

    let mut samples_ping = Vec::with_capacity(200);
    for _ in 0..10 {
        pipe_rtt(&mut client, "ping", json!({})).await?;
    }
    for _ in 0..200 {
        let t = Instant::now();
        pipe_rtt(&mut client, "ping", json!({})).await?;
        samples_ping.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    print_stat(&summarize("ipc_named_pipe_ping_rtt", samples_ping));

    let mut samples_telem = Vec::with_capacity(50);
    for _ in 0..50 {
        let t = Instant::now();
        pipe_rtt(&mut client, "hardware_telemetry", json!({})).await?;
        samples_telem.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    print_stat(&summarize(
        "ipc_named_pipe_hardware_telemetry",
        samples_telem,
    ));

    // Variable payload roundtrips via ping echo/frame handling (server parses full payload size)
    for &(label, size) in &[
        ("ipc_named_pipe_payload_1kb", 1024usize),
        ("ipc_named_pipe_payload_16kb", 16 * 1024),
        ("ipc_named_pipe_payload_256kb", 256 * 1024),
        ("ipc_named_pipe_payload_2mb", 2 * 1024 * 1024),
    ] {
        let blob = "X".repeat(size);
        let mut s = Vec::with_capacity(20);
        for _ in 0..20 {
            let t = Instant::now();
            pipe_rtt(&mut client, "ping", json!({ "pad": blob })).await?;
            s.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        print_stat(&summarize(label, s));
    }

    // 2. HTTP IPC roundtrip
    let http = reqwest::Client::builder().tcp_nodelay(true).build()?;
    let http_url = format!("http://{http_addr}/ipc");
    let mut http_samples = Vec::with_capacity(100);
    for _ in 0..5 {
        let _ = http
            .post(&http_url)
            .json(&json!({"action":"ping","request_id":"w","payload":{}}))
            .send()
            .await?;
    }
    for _ in 0..100 {
        let t = Instant::now();
        let resp = http
            .post(&http_url)
            .json(&json!({"action":"ping","request_id":"b","payload":{}}))
            .send()
            .await?;
        let _: Value = resp.json().await?;
        http_samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    print_stat(&summarize("ipc_http_ping_rtt", http_samples));

    // 3. WebSocket IPC roundtrip
    let ws_url = format!("ws://{ws_addr}/ws");
    let (mut ws_stream, _) = connect_async(&ws_url).await?;
    let mut ws_samples = Vec::with_capacity(100);
    for _ in 0..100 {
        let t = Instant::now();
        ws_stream
            .send(Message::Text(
                r#"{"action":"ping","request_id":"ws1","payload":{}}"#.into(),
            ))
            .await?;
        let _ = ws_stream.next().await;
        ws_samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    print_stat(&summarize("ipc_websocket_ping_rtt", ws_samples));

    shutdown.cancel();
    Ok(())
}

async fn run_startup_idle_sustained_benchmarks(
    root: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("\n=== G. COLD/WARM STARTUP, IDLE BACKGROUND LOOP & SUSTAINED MIXED LOAD ===");

    // Cold startup breakdown
    let cold_dir = TempDir::new_in(root)?;
    let t_cfg = Instant::now();
    let mut cfg = SonConfig::load()?;
    cfg.paths = son_config::PathsConfig::from_root(cold_dir.path());
    let _ = cfg.paths.ensure_directories();
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();
    let cfg_ms = t_cfg.elapsed().as_secs_f64() * 1000.0;

    let t_boot = Instant::now();
    let events = Arc::new(EventBus::new(128));
    let orch = SonOrchestrator::bootstrap(Arc::new(cfg.clone()), Arc::clone(&events))?;
    let boot_ms = t_boot.elapsed().as_secs_f64() * 1000.0;

    // Warm startup on same root directory (OS caches + existing DB schemas warm)
    let t_warm = Instant::now();
    let events2 = Arc::new(EventBus::new(128));
    let _orch2 = SonOrchestrator::bootstrap(Arc::new(cfg.clone()), Arc::clone(&events2))?;
    let warm_ms = t_warm.elapsed().as_secs_f64() * 1000.0;

    println!(
        "startup_breakdown                                cfg={cfg_ms:.2}ms  cold_bootstrap={boot_ms:.2}ms  warm_bootstrap={warm_ms:.2}ms"
    );

    // Idle background automation loop (5s idle observation with zero active routines)
    let rss_idle_before = process_rss_mb();
    let ticks_before = orch.automation.background_tick_count();
    let cancel_idle = CancellationToken::new();
    let autom_idle = Arc::clone(&orch.automation);
    let bg_handle = tokio::spawn(autom_idle.run_background_loop(cancel_idle.clone()));
    tokio::time::sleep(Duration::from_secs(5)).await;
    cancel_idle.cancel();
    let _ = bg_handle.await;
    let rss_idle_after = process_rss_mb();
    let ticks_delta = orch
        .automation
        .background_tick_count()
        .saturating_sub(ticks_before);
    println!(
        "idle_5s_automation_loop                          ticks={ticks_delta}  rss_before={rss_idle_before:.2}MB  rss_after={rss_idle_after:.2}MB"
    );

    // Sustained mixed load (50 memory writes + 50 vector queries + 20 IPC ping/telemetry frames)
    let host_agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = ProtocolDispatcher::new(host_agent);
    let rss_sustained_before = process_rss_mb();
    let t_sustained = Instant::now();
    let qvec = deterministic_vec(42, 128);
    for i in 0..50usize {
        orch.memory.remember_fact_with_embedding(
            &format!("Sustained fact #{i}"),
            "sustained",
            &qvec,
        )?;
        let _ = orch.memory.vectors.query("facts", &qvec, 5)?;
        let env: IpcMessageEnvelope = serde_json::from_value(json!({
            "action": if i % 2 == 0 { "ping" } else { "hardware_telemetry" },
            "request_id": format!("sus_{i}"),
            "payload": {}
        }))?;
        let _ = dispatcher.dispatch_envelope(env).await;
    }
    let sustained_ms = t_sustained.elapsed().as_secs_f64() * 1000.0;
    let rss_sustained_after = process_rss_mb();
    let wal_bytes = std::fs::metadata(cfg.paths.memory_dir.join("son_structured.db-wal"))
        .map_or(0, |m| m.len())
        + std::fs::metadata(cfg.paths.memory_dir.join("son_vectors.db-wal")).map_or(0, |m| m.len());
    println!(
        "sustained_mixed_150_ops                          total={sustained_ms:.2}ms  rss_before={rss_sustained_before:.2}MB  rss_after={rss_sustained_after:.2}MB  wal_bytes={wal_bytes}"
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bench_root = TempDir::new()?;
    println!(
        "SON V4.3 Deterministic Benchmark Suite (PID={}, initial RSS={:.2} MB)",
        std::process::id(),
        process_rss_mb()
    );

    let cfg = SonConfig::load()?;
    run_sqlite_benchmarks(bench_root.path()).await?;
    run_vector_benchmarks(bench_root.path()).await?;
    run_ollama_benchmarks(&cfg.models.ollama_host).await?;
    run_workflow_and_windows_benchmarks(bench_root.path()).await?;
    run_ipc_benchmarks(bench_root.path()).await?;
    run_startup_idle_sustained_benchmarks(bench_root.path()).await?;

    println!("\nFinal Process RSS: {:.2} MB", process_rss_mb());
    Ok(())
}
