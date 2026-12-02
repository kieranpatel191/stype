//! Embedded SQLite (WAL + FTS5) high-speed storage engine for Stype 2.0.
//!
//! Designed with strict Non-Destructive Shadow-Import & Dual-Write semantics:
//! - Legacy `OpenLess/*.json` files remain intact and synchronized so upgrading
//!   or downgrading between v1.4.x and v2.0 is 100% lossless.
//! - Provides sub-millisecond full-text search, batch lexicon transactions,
//!   `SessionTraceDag` persistence, and 24-hour rolling `AudioVault` indexing.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::DateTime;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use stype_domain::SessionTraceDag;

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioRecordingRecord {
    pub session_id: String,
    pub created_at_ms: i64,
    pub wav_filename: String,
    pub duration_ms: u64,
    pub sample_rate: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageHealthStats {
    pub db_path: String,
    pub schema_version: i64,
    pub history_count: u64,
    pub lexicon_count: u64,
    pub trace_count: u64,
    pub audio_vault_count: u64,
}

pub struct StypeDatabase {
    db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl StypeDatabase {
    pub fn open_at(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create db parent dir {}", parent.display()))?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("failed to open SQLite database {}", db_path.display()))?;
        Self::configure_and_migrate(conn, db_path.to_path_buf())
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("failed to open in-memory SQLite")?;
        Self::configure_and_migrate(conn, PathBuf::from(":memory:"))
    }

    fn configure_and_migrate(conn: Connection, db_path: PathBuf) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .context("failed to configure SQLite pragmas")?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS history_entries (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                app_name TEXT NOT NULL DEFAULT '',
                raw_transcript TEXT NOT NULL DEFAULT '',
                final_text TEXT NOT NULL DEFAULT '',
                payload_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_history_created_ms
                ON history_entries(created_at_ms DESC);

            CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(
                id UNINDEXED,
                raw_transcript,
                final_text,
                app_name
            );

            CREATE TABLE IF NOT EXISTS lexicon_entries (
                id TEXT PRIMARY KEY,
                phrase TEXT NOT NULL,
                normalized_key TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                priority TEXT NOT NULL DEFAULT 'normal',
                hits INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_lexicon_norm
                ON lexicon_entries(normalized_key);

            CREATE TABLE IF NOT EXISTS session_traces (
                session_id TEXT PRIMARY KEY,
                created_at_ms INTEGER NOT NULL,
                trace_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_traces_created_ms
                ON session_traces(created_at_ms DESC);

            CREATE TABLE IF NOT EXISTS audio_vault (
                session_id TEXT PRIMARY KEY,
                created_at_ms INTEGER NOT NULL,
                wav_filename TEXT NOT NULL,
                duration_ms INTEGER NOT NULL,
                sample_rate INTEGER NOT NULL,
                size_bytes INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_audio_vault_created_ms
                ON audio_vault(created_at_ms DESC);",
        )
        .context("failed to initialize Stype v2 SQLite schema")?;

        let now_ms = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
            params![SCHEMA_VERSION, now_ms],
        )
        .context("failed to record schema migration")?;

        Ok(Self {
            db_path,
            conn: Mutex::new(conn),
        })
    }

    pub fn health_stats(&self) -> Result<StorageHealthStats> {
        let conn = self.conn.lock();
        let schema_version: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let history_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM history_entries", [], |r| r.get(0))
            .unwrap_or(0);
        let lexicon_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM lexicon_entries", [], |r| r.get(0))
            .unwrap_or(0);
        let trace_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM session_traces", [], |r| r.get(0))
            .unwrap_or(0);
        let audio_vault_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM audio_vault", [], |r| r.get(0))
            .unwrap_or(0);

        Ok(StorageHealthStats {
            db_path: self.db_path.display().to_string(),
            schema_version,
            history_count: history_count.max(0) as u64,
            lexicon_count: lexicon_count.max(0) as u64,
            trace_count: trace_count.max(0) as u64,
            audio_vault_count: audio_vault_count.max(0) as u64,
        })
    }

    /// 执行 SQLite WAL 截断检查点，确保自动更新替换安装或重启前所有 WAL 页已完整刷回主库文件。
    pub fn checkpoint_wal_truncate(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .context("SQLite WAL TRUNCATE checkpoint failed")
    }

    // ─────────────────────── History Mirror & Search ───────────────────────

    pub fn sync_history_values(&self, entries: &[Value]) -> Result<usize> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().context("begin history sync tx")?;
        tx.execute("DELETE FROM history_entries", [])?;
        tx.execute("DELETE FROM history_fts", [])?;

        let mut inserted = 0usize;
        for item in entries {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let created_at = item
                .get("createdAt")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let created_at_ms = parse_rfc3339_ms(created_at);
            let app_name = item
                .get("appName")
                .and_then(Value::as_str)
                .or_else(|| {
                    item.get("frontAppName")
                        .and_then(Value::as_str)
                })
                .unwrap_or_default();
            let raw_transcript = item
                .get("rawTranscript")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let final_text = item
                .get("finalText")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let payload_json = serde_json::to_string(item).context("serialize history row")?;

            tx.execute(
                "INSERT INTO history_entries
                    (id, created_at, created_at_ms, app_name, raw_transcript, final_text, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    created_at,
                    created_at_ms,
                    app_name,
                    raw_transcript,
                    final_text,
                    payload_json
                ],
            )?;
            tx.execute(
                "INSERT INTO history_fts (id, raw_transcript, final_text, app_name)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, raw_transcript, final_text, app_name],
            )?;
            inserted += 1;
        }
        tx.commit().context("commit history sync tx")?;
        Ok(inserted)
    }

    /// Hybrid FTS5 + CJK substring search returning `payload_json` strings newest-first.
    pub fn search_history_payloads(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        let trimmed = query.trim();
        let capped_limit = limit.clamp(1, 500) as i64;
        let conn = self.conn.lock();

        if trimmed.is_empty() {
            let mut stmt = conn.prepare(
                "SELECT payload_json FROM history_entries
                 ORDER BY created_at_ms DESC LIMIT ?1",
            )?;
            let rows = stmt
                .query_map(params![capped_limit], |r| r.get::<_, String>(0))?
                .collect::< std::result::Result<Vec<_>, _> >()?;
            return Ok(rows);
        }

        // Build safe FTS5 token prefix expression for ASCII/multi-word queries, and
        // union with indexed table substring match so CJK inner substrings never miss.
        let like_pattern = format!("%{}%", trimmed.replace('%', "\\%").replace('_', "\\_"));
        if let Some(fts_expr) = build_safe_fts5_query(trimmed) {
            let mut stmt = conn.prepare(
                "SELECT h.payload_json
                 FROM history_entries h
                 WHERE h.id IN (
                     SELECT id FROM history_fts WHERE history_fts MATCH ?1
                 )
                 OR h.final_text LIKE ?2 ESCAPE '\\'
                 OR h.raw_transcript LIKE ?2 ESCAPE '\\'
                 OR h.app_name LIKE ?2 ESCAPE '\\'
                 ORDER BY h.created_at_ms DESC
                 LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(params![fts_expr, like_pattern, capped_limit], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::< std::result::Result<Vec<_>, _> >()?;
            return Ok(rows);
        }

        let mut stmt = conn.prepare(
            "SELECT payload_json FROM history_entries
             WHERE final_text LIKE ?1 ESCAPE '\\'
                OR raw_transcript LIKE ?1 ESCAPE '\\'
                OR app_name LIKE ?1 ESCAPE '\\'
             ORDER BY created_at_ms DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![like_pattern, capped_limit], |r| r.get::<_, String>(0))?
            .collect::< std::result::Result<Vec<_>, _> >()?;
        Ok(rows)
    }

    // ─────────────────────── Lexicon Mirror & Batch ───────────────────────

    pub fn sync_lexicon_values(&self, entries: &[Value]) -> Result<usize> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().context("begin lexicon sync tx")?;
        tx.execute("DELETE FROM lexicon_entries", [])?;

        let mut inserted = 0usize;
        for item in entries {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let phrase = item
                .get("phrase")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if phrase.is_empty() {
                continue;
            }
            let normalized_key = phrase.to_lowercase();
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let priority = item
                .get("priority")
                .and_then(Value::as_str)
                .unwrap_or("normal");
            let hits = item.get("hits").and_then(Value::as_u64).unwrap_or(0) as i64;
            let payload_json = serde_json::to_string(item).context("serialize lexicon row")?;

            tx.execute(
                "INSERT INTO lexicon_entries
                    (id, phrase, normalized_key, enabled, priority, hits, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    phrase,
                    normalized_key,
                    i32::from(enabled),
                    priority,
                    hits,
                    payload_json
                ],
            )?;
            inserted += 1;
        }
        tx.commit().context("commit lexicon sync tx")?;
        Ok(inserted)
    }

    // ─────────────────────── SessionTraceDag Store ───────────────────────

    pub fn put_session_trace(&self, trace: &SessionTraceDag, max_keep: usize) -> Result<()> {
        let trace_json = serde_json::to_string(trace).context("encode SessionTraceDag")?;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO session_traces (session_id, created_at_ms, trace_json)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET
                created_at_ms = excluded.created_at_ms,
                trace_json = excluded.trace_json",
            params![trace.session_id, now_ms, trace_json],
        )?;
        if max_keep > 0 {
            conn.execute(
                "DELETE FROM session_traces
                 WHERE session_id NOT IN (
                     SELECT session_id FROM session_traces
                     ORDER BY created_at_ms DESC
                     LIMIT ?1
                 )",
                params![max_keep as i64],
            )?;
        }
        Ok(())
    }

    pub fn get_session_trace(&self, session_id: &str) -> Result<Option<SessionTraceDag>> {
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT trace_json FROM session_traces WHERE session_id = ?1",
                params![session_id],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => Ok(Some(
                serde_json::from_str(&json).context("decode SessionTraceDag")?,
            )),
            None => Ok(None),
        }
    }

    // ─────────────────────── 24h AudioVault Index ───────────────────────

    pub fn register_audio_recording(&self, record: &AudioRecordingRecord) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO audio_vault
                (session_id, created_at_ms, wav_filename, duration_ms, sample_rate, size_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(session_id) DO UPDATE SET
                created_at_ms = excluded.created_at_ms,
                wav_filename = excluded.wav_filename,
                duration_ms = excluded.duration_ms,
                sample_rate = excluded.sample_rate,
                size_bytes = excluded.size_bytes",
            params![
                record.session_id,
                record.created_at_ms,
                record.wav_filename,
                record.duration_ms as i64,
                record.sample_rate as i64,
                record.size_bytes as i64
            ],
        )?;
        Ok(())
    }

    pub fn get_audio_recording(&self, session_id: &str) -> Result<Option<AudioRecordingRecord>> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT session_id, created_at_ms, wav_filename, duration_ms, sample_rate, size_bytes
             FROM audio_vault WHERE session_id = ?1",
            params![session_id],
            |r| {
                Ok(AudioRecordingRecord {
                    session_id: r.get(0)?,
                    created_at_ms: r.get(1)?,
                    wav_filename: r.get(2)?,
                    duration_ms: r.get::<_, i64>(3)?.max(0) as u64,
                    sample_rate: r.get::<_, i64>(4)?.max(0) as u32,
                    size_bytes: r.get::<_, i64>(5)?.max(0) as u64,
                })
            },
        )
        .optional()
        .context("query audio_vault failed")
    }

    /// Removes expired or over-cap rows from `audio_vault` and returns their `wav_filename`s
    /// so the caller can unlink stale `.wav` files on disk.
    pub fn drain_stale_audio_recordings(
        &self,
        cutoff_ms: i64,
        max_keep: usize,
    ) -> Result<Vec<String>> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().context("begin audio_vault prune tx")?;
        let mut stale_files = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT session_id, wav_filename FROM audio_vault
                 WHERE created_at_ms < ?1
                    OR session_id NOT IN (
                        SELECT session_id FROM audio_vault
                        ORDER BY created_at_ms DESC
                        LIMIT ?2
                    )",
            )?;
            let rows = stmt.query_map(params![cutoff_ms, max_keep.max(1) as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            let mut stale_ids = Vec::new();
            for row in rows {
                let (id, file) = row?;
                stale_ids.push(id);
                stale_files.push(file);
            }
            drop(stmt);
            for id in stale_ids {
                tx.execute("DELETE FROM audio_vault WHERE session_id = ?1", params![id])?;
            }
        }
        tx.commit().context("commit audio_vault prune tx")?;
        Ok(stale_files)
    }
}

fn parse_rfc3339_ms(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

fn build_safe_fts5_query(input: &str) -> Option<String> {
    let tokens: Vec<String> = input
        .split_whitespace()
        .map(|part| {
            part.chars()
                .filter(|c| c.is_alphanumeric() || *c == '_')
                .collect::<String>()
        })
        .filter(|tok| !tok.is_empty())
        .map(|tok| format!("\"{}\"*", tok))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use stype_domain::{
        DictationTrackMode, PipelineStageKind, PipelineStageSpan, StageOutcomeStatus,
        TruthLockSummaryStatus,
    };

    #[test]
    fn sqlite_wal_fts5_history_and_cjk_search_work() {
        let db = StypeDatabase::open_in_memory().expect("open memory db");
        let entries = vec![
            json!({
                "id": "s-1",
                "createdAt": "2026-12-01T08:00:00Z",
                "appName": "WeChat",
                "rawTranscript": "周五晚上给小雨过生日蛋糕订好了",
                "finalText": "周五小雨生日惊喜：蛋糕已订好"
            }),
            json!({
                "id": "s-2",
                "createdAt": "2026-12-01T08:05:00Z",
                "appName": "Cursor",
                "rawTranscript": "重构 FinalizeOrderGuard 队列逻辑",
                "finalText": "请重构 FinalizeOrderGuard 的 FIFO 保序锁"
            }),
        ];
        let count = db.sync_history_values(&entries).expect("sync history");
        assert_eq!(count, 2);

        let cjk_hits = db.search_history_payloads("小雨", 10).expect("search cjk");
        assert_eq!(cjk_hits.len(), 1);
        assert!(cjk_hits[0].contains("s-1"));

        let code_hits = db
            .search_history_payloads("FinalizeOrder", 10)
            .expect("search prefix");
        assert_eq!(code_hits.len(), 1);
        assert!(code_hits[0].contains("s-2"));
    }

    #[test]
    fn session_trace_and_audio_vault_pruning_roundtrip() {
        let db = StypeDatabase::open_in_memory().expect("open memory db");
        let trace = SessionTraceDag {
            session_id: "sess-alpha".to_string(),
            track_mode: DictationTrackMode::Express,
            warm_stream_hit: true,
            pre_roll_ms: 350,
            audio_archived: true,
            air_gap_enforced: false,
            air_gap_matched_app: None,
            meta_commands_applied: vec!["女字旁的她 -> 她".to_string()],
            lexicon_hits: vec!["Claude".to_string()],
            workspace_symbols_injected: 12,
            scene_match_reason: Some("AppCatalog: Cursor".to_string()),
            skill_badge: Some("编程 Agent Brief".to_string()),
            truth_lock_status: TruthLockSummaryStatus::Verified,
            stages: vec![PipelineStageSpan {
                stage: PipelineStageKind::SemanticTruthLock,
                status: StageOutcomeStatus::Applied,
                duration_ms: 1,
                summary: "已锁定 2 处数值与专名".to_string(),
                details: vec![],
            }],
        };
        db.put_session_trace(&trace, 50).expect("put trace");
        let loaded = db
            .get_session_trace("sess-alpha")
            .expect("get trace")
            .expect("trace exists");
        assert_eq!(loaded, trace);

        db.register_audio_recording(&AudioRecordingRecord {
            session_id: "old-1".to_string(),
            created_at_ms: 1_000,
            wav_filename: "old-1.wav".to_string(),
            duration_ms: 3200,
            sample_rate: 16_000,
            size_bytes: 102_400,
        })
        .unwrap();
        db.register_audio_recording(&AudioRecordingRecord {
            session_id: "new-2".to_string(),
            created_at_ms: 9_000,
            wav_filename: "new-2.wav".to_string(),
            duration_ms: 2500,
            sample_rate: 16_000,
            size_bytes: 80_000,
        })
        .unwrap();

        let pruned = db.drain_stale_audio_recordings(5_000, 10).unwrap();
        assert_eq!(pruned, vec!["old-1.wav".to_string()]);
        assert!(db.get_audio_recording("old-1").unwrap().is_none());
        assert!(db.get_audio_recording("new-2").unwrap().is_some());
    }
}
