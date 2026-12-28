use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub text: String,
    pub created_at: String,
    pub duration_ms: u64,
    pub target_app: String,
    pub window_title: String,
    pub engine: String,
    pub language: String,
    pub pinned: bool,
    /// True if insertion failed or the user switched windows and the text should be recovered.
    pub needs_recovery: bool,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewHistoryEntry {
    pub text: String,
    pub duration_ms: u64,
    pub target_app: String,
    pub window_title: String,
    pub engine: String,
    pub language: String,
    pub needs_recovery: bool,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictionaryEntry {
    pub id: i64,
    /// Spoken variant to match/replace (e.g., `"royo voz"` or `"RoyoVoz"`).
    pub spoken: String,
    /// Exact canonical text to emit (e.g., `"RoyoVoz"`, `"OpenCode"`, `"Pi"`, `"PostgreSQL"`).
    pub replacement: String,
    pub notes: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryStats {
    pub total_entries: usize,
    pub pinned_entries: usize,
    pub recovery_entries: usize,
    pub total_duration_ms: u64,
}

pub struct Storage {
    conn: Connection,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating db dir {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("opening SQLite db {}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let s = Self { conn };
        s.init_schema()?;
        s.seed_default_dictionary_if_empty()?;
        Ok(s)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let s = Self { conn };
        s.init_schema()?;
        Ok(s)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                text TEXT NOT NULL,
                created_at TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                target_app TEXT NOT NULL DEFAULT '',
                window_title TEXT NOT NULL DEFAULT '',
                engine TEXT NOT NULL DEFAULT '',
                language TEXT NOT NULL DEFAULT 'es',
                pinned INTEGER NOT NULL DEFAULT 0,
                needs_recovery INTEGER NOT NULL DEFAULT 0,
                cancelled INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_history_pinned_id ON history(pinned DESC, id DESC);
            CREATE INDEX IF NOT EXISTS idx_history_created ON history(created_at DESC);

            CREATE TABLE IF NOT EXISTS dictionary (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                spoken TEXT NOT NULL,
                replacement TEXT NOT NULL,
                notes TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1,
                UNIQUE(spoken COLLATE NOCASE)
            );
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    fn seed_default_dictionary_if_empty(&self) -> Result<()> {
        let already_seeded: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'dict_seeded_v1'",
                [],
                |r| r.get(0),
            )
            .ok();
        if already_seeded.is_some() {
            return Ok(());
        }
        let defaults = [
            ("royo voz", "RoyoVoz", "Nombre de la aplicación"),
            ("open code", "OpenCode", "Agente de programación"),
            ("wispr flow", "Wispr Flow", "Referencia de dictado"),
            ("tiny asr", "TinyASR", "Motor de reconocimiento"),
            ("type script", "TypeScript", "Lenguaje de programación"),
            ("postgre sql", "PostgreSQL", "Base de datos"),
            ("cloud flare", "Cloudflare", "Infraestructura"),
            ("git hub", "GitHub", "Plataforma Git"),
        ];
        for (spoken, replacement, notes) in defaults {
            let _ = self.conn.execute(
                "INSERT OR IGNORE INTO dictionary (spoken, replacement, notes, enabled) VALUES (?1, ?2, ?3, 1)",
                params![spoken, replacement, notes],
            );
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('dict_seeded_v1', '1')",
            [],
        )?;
        Ok(())
    }

    pub fn add_history(&self, entry: &NewHistoryEntry, max_unpinned: usize) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO history (text, created_at, duration_ms, target_app, window_title, engine, language, pinned, needs_recovery, cancelled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9)",
            params![
                entry.text,
                now,
                entry.duration_ms as i64,
                entry.target_app,
                entry.window_title,
                entry.engine,
                entry.language,
                i32::from(entry.needs_recovery),
                i32::from(entry.cancelled),
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.prune_history(max_unpinned)?;
        Ok(id)
    }

    /// Keeps pinned entries forever and retains at most `max_unpinned` most recent unpinned entries.
    pub fn prune_history(&self, max_unpinned: usize) -> Result<usize> {
        let limit = max_unpinned.max(1) as i64;
        let deleted = self.conn.execute(
            "DELETE FROM history
             WHERE pinned = 0
               AND id NOT IN (
                   SELECT id FROM history WHERE pinned = 0 ORDER BY id DESC LIMIT ?1
               )",
            params![limit],
        )?;
        Ok(deleted)
    }

    pub fn list_history(&self, query: &str, limit: usize) -> Result<Vec<HistoryEntry>> {
        let q = query.trim();
        let limit = limit.max(1) as i64;
        let mut entries = Vec::new();
        if q.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT id, text, created_at, duration_ms, target_app, window_title, engine, language, pinned, needs_recovery, cancelled
                 FROM history
                 ORDER BY pinned DESC, id DESC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], map_history_row)?;
            for r in rows {
                entries.push(r?);
            }
        } else {
            let like = format!("%{}%", q);
            let mut stmt = self.conn.prepare(
                "SELECT id, text, created_at, duration_ms, target_app, window_title, engine, language, pinned, needs_recovery, cancelled
                 FROM history
                 WHERE text LIKE ?1 OR target_app LIKE ?1 OR window_title LIKE ?1
                 ORDER BY pinned DESC, id DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![like, limit], map_history_row)?;
            for r in rows {
                entries.push(r?);
            }
        }
        Ok(entries)
    }

    pub fn toggle_pin(&self, id: i64) -> Result<bool> {
        self.conn.execute(
            "UPDATE history SET pinned = CASE WHEN pinned = 0 THEN 1 ELSE 0 END WHERE id = ?1",
            params![id],
        )?;
        let pinned: i32 = self.conn.query_row(
            "SELECT pinned FROM history WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        Ok(pinned != 0)
    }

    pub fn clear_recovery(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE history SET needs_recovery = 0 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn delete_history(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM history WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_unpinned_history(&self) -> Result<usize> {
        Ok(self
            .conn
            .execute("DELETE FROM history WHERE pinned = 0", [])?)
    }

    pub fn history_stats(&self) -> Result<HistoryStats> {
        self.conn.query_row(
            "SELECT
                COUNT(*),
                COALESCE(SUM(CASE WHEN pinned = 1 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN needs_recovery = 1 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(duration_ms), 0)
             FROM history",
            [],
            |r| {
                Ok(HistoryStats {
                    total_entries: r.get::<_, i64>(0)? as usize,
                    pinned_entries: r.get::<_, i64>(1)? as usize,
                    recovery_entries: r.get::<_, i64>(2)? as usize,
                    total_duration_ms: r.get::<_, i64>(3)? as u64,
                })
            },
        )
        .map_err(Into::into)
    }

    pub fn export_history_json(&self, out_path: &Path) -> Result<usize> {
        let entries = self.list_history("", 100_000)?;
        let json = serde_json::to_string_pretty(&entries)?;
        std::fs::write(out_path, json.as_bytes())?;
        Ok(entries.len())
    }

    pub fn export_history_txt(&self, out_path: &Path) -> Result<usize> {
        let entries = self.list_history("", 100_000)?;
        let mut out = String::new();
        for e in &entries {
            let pin = if e.pinned { " [FIJADO]" } else { "" };
            let rec = if e.needs_recovery { " [RECUPERAR]" } else { "" };
            out.push_str(&format!(
                "[{}] ({}, {:.1}s, {}){}{}\n{}\n\n",
                e.created_at,
                e.target_app,
                e.duration_ms as f64 / 1000.0,
                e.engine,
                pin,
                rec,
                e.text
            ));
        }
        std::fs::write(out_path, out.as_bytes())?;
        Ok(entries.len())
    }

    pub fn list_dictionary(&self) -> Result<Vec<DictionaryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, spoken, replacement, notes, enabled
             FROM dictionary
             ORDER BY replacement COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DictionaryEntry {
                id: r.get(0)?,
                spoken: r.get(1)?,
                replacement: r.get(2)?,
                notes: r.get(3)?,
                enabled: r.get::<_, i32>(4)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn upsert_dictionary(
        &self,
        spoken: &str,
        replacement: &str,
        notes: &str,
        enabled: bool,
    ) -> Result<i64> {
        let spoken = spoken.trim();
        let replacement = replacement.trim();
        anyhow::ensure!(!spoken.is_empty() && !replacement.is_empty(), "empty dictionary term");
        self.conn.execute(
            "INSERT INTO dictionary (spoken, replacement, notes, enabled)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(spoken) DO UPDATE SET
                 replacement = excluded.replacement,
                 notes = excluded.notes,
                 enabled = excluded.enabled",
            params![spoken, replacement, notes.trim(), i32::from(enabled)],
        )?;
        let id: i64 = self.conn.query_row(
            "SELECT id FROM dictionary WHERE spoken = ?1 COLLATE NOCASE",
            params![spoken],
            |r| r.get(0),
        )?;
        Ok(id)
    }

    pub fn toggle_dictionary(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE dictionary SET enabled = CASE WHEN enabled = 0 THEN 1 ELSE 0 END WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn delete_dictionary(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM dictionary WHERE id = ?1", params![id])?;
        Ok(())
    }
}

fn map_history_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: r.get(0)?,
        text: r.get(1)?,
        created_at: r.get(2)?,
        duration_ms: r.get::<_, i64>(3)? as u64,
        target_app: r.get(4)?,
        window_title: r.get(5)?,
        engine: r.get(6)?,
        language: r.get(7)?,
        pinned: r.get::<_, i32>(8)? != 0,
        needs_recovery: r.get::<_, i32>(9)? != 0,
        cancelled: r.get::<_, i32>(10)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_respects_limit_and_keeps_pinned() {
        let store = Storage::open_in_memory().unwrap();
        let pinned_id = store
            .add_history(
                &NewHistoryEntry {
                    text: "importante".into(),
                    duration_ms: 1200,
                    target_app: "OpenCode".into(),
                    window_title: "sesión".into(),
                    engine: "tinyasr".into(),
                    language: "es".into(),
                    needs_recovery: false,
                    cancelled: false,
                },
                3,
            )
            .unwrap();
        assert!(store.toggle_pin(pinned_id).unwrap());

        for i in 0..5 {
            store
                .add_history(
                    &NewHistoryEntry {
                        text: format!("dictado {i}"),
                        duration_ms: 500,
                        target_app: "WhatsApp".into(),
                        window_title: "chat".into(),
                        engine: "tinyasr".into(),
                        language: "es".into(),
                        needs_recovery: i == 4,
                        cancelled: false,
                    },
                    3,
                )
                .unwrap();
        }

        let all = store.list_history("", 50).unwrap();
        assert_eq!(all.len(), 4); // 1 pinned + 3 newest unpinned
        assert_eq!(all[0].text, "importante");
        assert!(all[0].pinned);
        assert_eq!(all[1].text, "dictado 4");
        assert!(all[1].needs_recovery);

        let search = store.list_history("OpenCode", 50).unwrap();
        assert_eq!(search.len(), 1);
    }

    #[test]
    fn dictionary_crud_works() {
        let store = Storage::open_in_memory().unwrap();
        let id = store
            .upsert_dictionary("royovoz", "RoyoVoz", "marca", true)
            .unwrap();
        assert_eq!(store.list_dictionary().unwrap().len(), 1);
        store.toggle_dictionary(id).unwrap();
        assert!(!store.list_dictionary().unwrap()[0].enabled);
        store.delete_dictionary(id).unwrap();
        assert!(store.list_dictionary().unwrap().is_empty());
    }
}
