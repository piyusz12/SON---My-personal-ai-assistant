//! Durable SQLite worker leases and task heartbeat persistence for SON V6.0 (`son-runtime`).
//!
//! Ensures background coordinators, schedulers, and workers acquire bounded TTL leases,
//! persist task heartbeats across crashes, and deterministically detect/recover stale leases
//! after unclean process exits.

use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Persisted worker lease record stored in `son_runtime_leases.db`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeLeaseRecord {
    pub lease_key: String,
    pub holder_id: String,
    pub boot_id: String,
    pub state: String,
    pub acquired_at_epoch: f64,
    pub heartbeat_at_epoch: f64,
    pub expires_at_epoch: f64,
    pub metadata: Value,
}

/// Outcome returned when attempting to acquire or renew a runtime worker lease.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LeaseAcquireResult {
    pub acquired: bool,
    pub lease_key: String,
    pub holder_id: String,
    pub stale_recovered: bool,
    pub previous_holder: Option<String>,
    pub expires_at_epoch: f64,
}

/// Persisted supervised task heartbeat snapshot for crash/stale detection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskHeartbeatRecord {
    pub task_id: String,
    pub task_type: String,
    pub state: String,
    pub boot_id: String,
    pub last_heartbeat_epoch: f64,
    pub restart_count: u32,
    pub detail: String,
}

/// SQLite WAL-backed durable lease and heartbeat store.
#[derive(Debug)]
pub struct RuntimeLeaseStore {
    db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl RuntimeLeaseStore {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, String> {
        let path = db_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(&path).map_err(|e| format!("Failed opening lease DB: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS runtime_leases (
                 lease_key TEXT PRIMARY KEY,
                 holder_id TEXT NOT NULL,
                 boot_id TEXT NOT NULL,
                 state TEXT NOT NULL,
                 acquired_at_epoch REAL NOT NULL,
                 heartbeat_at_epoch REAL NOT NULL,
                 expires_at_epoch REAL NOT NULL,
                 metadata_json TEXT NOT NULL DEFAULT '{}'
             );
             CREATE INDEX IF NOT EXISTS idx_leases_expires ON runtime_leases(expires_at_epoch);
             CREATE TABLE IF NOT EXISTS task_heartbeats (
                 task_id TEXT PRIMARY KEY,
                 task_type TEXT NOT NULL,
                 state TEXT NOT NULL,
                 boot_id TEXT NOT NULL,
                 last_heartbeat_epoch REAL NOT NULL,
                 restart_count INTEGER NOT NULL DEFAULT 0,
                 detail TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS idx_hb_state ON task_heartbeats(state, last_heartbeat_epoch);",
        )
        .map_err(|e| format!("Failed initializing lease DB schema: {e}"))?;

        Ok(Self {
            db_path: path,
            conn: Mutex::new(conn),
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Atomically acquire an idle/expired lease or renew an existing lease held by `holder_id`.
    pub fn acquire_or_renew_lease(
        &self,
        lease_key: &str,
        holder_id: &str,
        boot_id: &str,
        ttl_secs: f64,
        now_epoch: f64,
        metadata: Value,
    ) -> Result<LeaseAcquireResult, String> {
        let ttl = ttl_secs.max(1.0);
        let new_expires = now_epoch + ttl;
        let meta_str = serde_json::to_string(&metadata).unwrap_or_else(|_| "{}".to_string());

        let mut guard = self.conn.lock();
        let tx = guard
            .transaction()
            .map_err(|e| format!("Lease tx start failed: {e}"))?;

        let existing: Option<(String, f64, String)> = tx
            .query_row(
                "SELECT holder_id, expires_at_epoch, state FROM runtime_leases WHERE lease_key = ?1",
                params![lease_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| format!("Lease lookup failed: {e}"))?;

        let result = match existing {
            None => {
                tx.execute(
                    "INSERT INTO runtime_leases (
                        lease_key, holder_id, boot_id, state,
                        acquired_at_epoch, heartbeat_at_epoch, expires_at_epoch, metadata_json
                    ) VALUES (?1, ?2, ?3, 'active', ?4, ?4, ?5, ?6)",
                    params![lease_key, holder_id, boot_id, now_epoch, new_expires, meta_str],
                )
                .map_err(|e| format!("Lease insert failed: {e}"))?;
                LeaseAcquireResult {
                    acquired: true,
                    lease_key: lease_key.to_string(),
                    holder_id: holder_id.to_string(),
                    stale_recovered: false,
                    previous_holder: None,
                    expires_at_epoch: new_expires,
                }
            }
            Some((cur_holder, cur_expires, cur_state)) => {
                let expired = cur_expires <= now_epoch || cur_state == "released";
                if cur_holder == holder_id || expired {
                    let stale_recovered = expired && cur_holder != holder_id && cur_state != "released";
                    tx.execute(
                        "UPDATE runtime_leases
                         SET holder_id = ?1, boot_id = ?2, state = 'active',
                             heartbeat_at_epoch = ?3, expires_at_epoch = ?4, metadata_json = ?5
                         WHERE lease_key = ?6",
                        params![
                            holder_id,
                            boot_id,
                            now_epoch,
                            new_expires,
                            meta_str,
                            lease_key
                        ],
                    )
                    .map_err(|e| format!("Lease update failed: {e}"))?;
                    LeaseAcquireResult {
                        acquired: true,
                        lease_key: lease_key.to_string(),
                        holder_id: holder_id.to_string(),
                        stale_recovered,
                        previous_holder: Some(cur_holder),
                        expires_at_epoch: new_expires,
                    }
                } else {
                    LeaseAcquireResult {
                        acquired: false,
                        lease_key: lease_key.to_string(),
                        holder_id: cur_holder.clone(),
                        stale_recovered: false,
                        previous_holder: Some(cur_holder),
                        expires_at_epoch: cur_expires,
                    }
                }
            }
        };

        tx.commit()
            .map_err(|e| format!("Lease tx commit failed: {e}"))?;
        Ok(result)
    }

    pub fn release_lease(&self, lease_key: &str, holder_id: &str) -> Result<bool, String> {
        let guard = self.conn.lock();
        let rows = guard
            .execute(
                "UPDATE runtime_leases SET state = 'released', expires_at_epoch = 0.0
                 WHERE lease_key = ?1 AND holder_id = ?2",
                params![lease_key, holder_id],
            )
            .map_err(|e| format!("Lease release failed: {e}"))?;
        Ok(rows > 0)
    }

    pub fn release_all_for_boot(&self, boot_id: &str) -> Result<usize, String> {
        let guard = self.conn.lock();
        guard
            .execute(
                "UPDATE runtime_leases SET state = 'released', expires_at_epoch = 0.0 WHERE boot_id = ?1",
                params![boot_id],
            )
            .map_err(|e| format!("Boot lease release failed: {e}"))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_heartbeat(
        &self,
        task_id: &str,
        task_type: &str,
        state: &str,
        boot_id: &str,
        now_epoch: f64,
        restart_count: u32,
        detail: &str,
    ) -> Result<(), String> {
        let guard = self.conn.lock();
        guard
            .execute(
                "INSERT INTO task_heartbeats (
                    task_id, task_type, state, boot_id, last_heartbeat_epoch, restart_count, detail
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                ON CONFLICT(task_id) DO UPDATE SET
                    task_type = excluded.task_type,
                    state = excluded.state,
                    boot_id = excluded.boot_id,
                    last_heartbeat_epoch = excluded.last_heartbeat_epoch,
                    restart_count = excluded.restart_count,
                    detail = excluded.detail",
                params![
                    task_id,
                    task_type,
                    state,
                    boot_id,
                    now_epoch,
                    restart_count as i64,
                    detail
                ],
            )
            .map_err(|e| format!("Heartbeat upsert failed: {e}"))?;
        Ok(())
    }

    /// Detect & mark crashed/stale tasks whose heartbeat is older than `stale_after_secs`
    /// or owned by a dead previous `boot_id` while still marked active.
    pub fn recover_stale_heartbeats(
        &self,
        current_boot_id: &str,
        stale_after_secs: f64,
        now_epoch: f64,
    ) -> Result<Vec<TaskHeartbeatRecord>, String> {
        let cutoff = now_epoch - stale_after_secs.max(1.0);
        let mut guard = self.conn.lock();
        let tx = guard
            .transaction()
            .map_err(|e| format!("Heartbeat recovery tx failed: {e}"))?;

        let stale_rows: Vec<TaskHeartbeatRecord> = {
            let mut stmt = tx
                .prepare(
                    "SELECT task_id, task_type, state, boot_id, last_heartbeat_epoch, restart_count, detail
                     FROM task_heartbeats
                     WHERE state IN ('running', 'starting', 'restarting', 'Running', 'Starting', 'Restarting')
                       AND (boot_id != ?1 OR last_heartbeat_epoch < ?2)",
                )
                .map_err(|e| format!("Heartbeat stale query failed: {e}"))?;

            let rows = stmt
                .query_map(params![current_boot_id, cutoff], |r| {
                    let rc: i64 = r.get(5)?;
                    Ok(TaskHeartbeatRecord {
                        task_id: r.get(0)?,
                        task_type: r.get(1)?,
                        state: r.get(2)?,
                        boot_id: r.get(3)?,
                        last_heartbeat_epoch: r.get(4)?,
                        restart_count: rc.max(0) as u32,
                        detail: r.get(6)?,
                    })
                })
                .map_err(|e| format!("Heartbeat stale map failed: {e}"))?;

            let mut collected = Vec::new();
            for row in rows {
                collected.push(row.map_err(|e| format!("Heartbeat row err: {e}"))?);
            }
            collected
        };

        for rec in &stale_rows {
            tx.execute(
                "UPDATE task_heartbeats
                 SET state = 'stale_recovered',
                     detail = ?1
                 WHERE task_id = ?2",
                params![
                    format!("Recovered stale worker from boot '{}'", rec.boot_id),
                    rec.task_id
                ],
            )
            .map_err(|e| format!("Heartbeat recovery update failed: {e}"))?;
        }

        tx.commit()
            .map_err(|e| format!("Heartbeat recovery commit failed: {e}"))?;
        Ok(stale_rows)
    }

    pub fn list_leases(&self) -> Result<Vec<RuntimeLeaseRecord>, String> {
        let guard = self.conn.lock();
        let mut stmt = guard
            .prepare(
                "SELECT lease_key, holder_id, boot_id, state, acquired_at_epoch,
                        heartbeat_at_epoch, expires_at_epoch, metadata_json
                 FROM runtime_leases ORDER BY lease_key ASC",
            )
            .map_err(|e| format!("List leases prepare failed: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                let meta_raw: String = r.get(7)?;
                let meta = serde_json::from_str(&meta_raw).unwrap_or(Value::Null);
                Ok(RuntimeLeaseRecord {
                    lease_key: r.get(0)?,
                    holder_id: r.get(1)?,
                    boot_id: r.get(2)?,
                    state: r.get(3)?,
                    acquired_at_epoch: r.get(4)?,
                    heartbeat_at_epoch: r.get(5)?,
                    expires_at_epoch: r.get(6)?,
                    metadata: meta,
                })
            })
            .map_err(|e| format!("List leases query failed: {e}"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("List lease row err: {e}"))?);
        }
        Ok(out)
    }

    pub fn list_heartbeats(&self) -> Result<Vec<TaskHeartbeatRecord>, String> {
        let guard = self.conn.lock();
        let mut stmt = guard
            .prepare(
                "SELECT task_id, task_type, state, boot_id, last_heartbeat_epoch, restart_count, detail
                 FROM task_heartbeats ORDER BY task_id ASC",
            )
            .map_err(|e| format!("List heartbeats prepare failed: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                let rc: i64 = r.get(5)?;
                Ok(TaskHeartbeatRecord {
                    task_id: r.get(0)?,
                    task_type: r.get(1)?,
                    state: r.get(2)?,
                    boot_id: r.get(3)?,
                    last_heartbeat_epoch: r.get(4)?,
                    restart_count: rc.max(0) as u32,
                    detail: r.get(6)?,
                })
            })
            .map_err(|e| format!("List heartbeats query failed: {e}"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("List heartbeat row err: {e}"))?);
        }
        Ok(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn lease_mutual_exclusion_and_stale_recovery() {
        let dir = tempdir().unwrap();
        let store = RuntimeLeaseStore::open(dir.path().join("leases.db")).unwrap();

        let first = store
            .acquire_or_renew_lease("scheduler", "worker_a", "boot_1", 10.0, 100.0, json!({}))
            .unwrap();
        assert!(first.acquired);
        assert!(!first.stale_recovered);

        // Second holder cannot steal an active unexpired lease.
        let blocked = store
            .acquire_or_renew_lease("scheduler", "worker_b", "boot_2", 10.0, 105.0, json!({}))
            .unwrap();
        assert!(!blocked.acquired);
        assert_eq!(blocked.holder_id, "worker_a");

        // Once TTL expires, worker_b reclaims the stale lease cleanly.
        let reclaimed = store
            .acquire_or_renew_lease("scheduler", "worker_b", "boot_2", 10.0, 111.0, json!({}))
            .unwrap();
        assert!(reclaimed.acquired);
        assert!(reclaimed.stale_recovered);
        assert_eq!(reclaimed.previous_holder.as_deref(), Some("worker_a"));
    }

    #[test]
    fn stale_heartbeat_recovery_marks_abandoned_workers() {
        let dir = tempdir().unwrap();
        let store = RuntimeLeaseStore::open(dir.path().join("hb.db")).unwrap();
        store
            .record_heartbeat("automation_loop", "daemon", "Running", "boot_old", 100.0, 1, "active")
            .unwrap();
        store
            .record_heartbeat("healthy_loop", "daemon", "Running", "boot_new", 200.0, 0, "ok")
            .unwrap();

        let recovered = store.recover_stale_heartbeats("boot_new", 30.0, 205.0).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].task_id, "automation_loop");
        let list = store.list_heartbeats().unwrap();
        let old = list.iter().find(|h| h.task_id == "automation_loop").unwrap();
        assert_eq!(old.state, "stale_recovered");
    }
}
