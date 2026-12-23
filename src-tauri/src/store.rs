use std::collections::HashSet;
use std::path::Path;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{params, Connection};
use thiserror::Error;

use crate::models::{
    Annotation, AnnotationStatus, Bookmark, BranchEdge, BranchKind, HarnessKind, PendingLink,
    UserPreferences, WorktreeRecord,
};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("store mutex poisoned")]
    LockPoisoned,
    #[error("invalid {kind} value in database: {value}")]
    InvalidEnumValue { kind: &'static str, value: String },
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub struct Store {
    conn: Mutex<Connection>,
}

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS annotations (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    quote TEXT NOT NULL,
    prefix TEXT NOT NULL,
    suffix TEXT NOT NULL,
    start_offset INTEGER NOT NULL,
    end_offset INTEGER NOT NULL,
    body TEXT NOT NULL,
    status TEXT NOT NULL,
    batch_id TEXT,
    created_at TEXT NOT NULL,
    sent_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_annotations_session
    ON annotations (session_id, status);

CREATE TABLE IF NOT EXISTS branch_edges (
    child_session_id TEXT PRIMARY KEY,
    parent_session_id TEXT NOT NULL,
    parent_turn_id TEXT NOT NULL,
    parent_turn_index INTEGER NOT NULL,
    harness TEXT NOT NULL,
    branch_kind TEXT NOT NULL,
    label TEXT NOT NULL,
    notes TEXT NOT NULL,
    worktree_path TEXT,
    git_base_ref TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS dismissed_branches (
    session_id TEXT PRIMARY KEY
);

CREATE TABLE IF NOT EXISTS pending_links (
    id TEXT PRIMARY KEY,
    parent_session_id TEXT NOT NULL,
    parent_turn_index INTEGER NOT NULL,
    label TEXT NOT NULL,
    notes TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS worktrees (
    path TEXT PRIMARY KEY,
    repo_root TEXT NOT NULL,
    branch_name TEXT NOT NULL,
    base_ref TEXT NOT NULL,
    label TEXT NOT NULL,
    session_id TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS bookmarks (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    quote TEXT NOT NULL,
    prefix TEXT NOT NULL,
    suffix TEXT NOT NULL,
    start_offset INTEGER NOT NULL,
    end_offset INTEGER NOT NULL,
    note TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_bookmarks_session
    ON bookmarks (session_id);

CREATE TABLE IF NOT EXISTS preferences (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    language TEXT NOT NULL,
    hotkey TEXT NOT NULL,
    auto_enter INTEGER NOT NULL,
    feedback_template_en TEXT NOT NULL,
    feedback_template_zh TEXT NOT NULL,
    hide_dock_icon INTEGER NOT NULL,
    default_terminal TEXT NOT NULL DEFAULT 'ghostty',
    auto_expand_on_scroll INTEGER NOT NULL DEFAULT 0,
    hide_on_blur INTEGER NOT NULL DEFAULT 1,
    window_draggable INTEGER NOT NULL DEFAULT 1,
    locked_session_id TEXT
);
"#;

fn parse_enum<T: FromStr<Err = String>>(kind: &'static str, value: String) -> Result<T> {
    T::from_str(&value).map_err(|_| StoreError::InvalidEnumValue { kind, value })
}

fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA_SQL)?;
    let existing_cols: HashSet<String> = {
        let mut stmt = conn.prepare("PRAGMA table_info(preferences)")?;
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .collect();
        cols
    };
    let migrations = [
        (
            "default_terminal",
            "ALTER TABLE preferences ADD COLUMN default_terminal TEXT NOT NULL DEFAULT 'ghostty'",
        ),
        (
            "auto_expand_on_scroll",
            "ALTER TABLE preferences ADD COLUMN auto_expand_on_scroll INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "hide_on_blur",
            "ALTER TABLE preferences ADD COLUMN hide_on_blur INTEGER NOT NULL DEFAULT 1",
        ),
        (
            "window_draggable",
            "ALTER TABLE preferences ADD COLUMN window_draggable INTEGER NOT NULL DEFAULT 1",
        ),
        (
            "locked_session_id",
            "ALTER TABLE preferences ADD COLUMN locked_session_id TEXT",
        ),
    ];
    for (col, sql) in migrations {
        if !existing_cols.contains(col) {
            conn.execute(sql, [])?;
        }
    }
    let defaults = UserPreferences::default();
    conn.execute(
        "INSERT OR IGNORE INTO preferences
         (id, language, hotkey, auto_enter, feedback_template_en, feedback_template_zh, hide_dock_icon, default_terminal, auto_expand_on_scroll, hide_on_blur, window_draggable, locked_session_id)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            defaults.language,
            defaults.hotkey,
            i64::from(defaults.auto_enter),
            defaults.feedback_template_en,
            defaults.feedback_template_zh,
            i64::from(defaults.hide_dock_icon),
            defaults.default_terminal,
            i64::from(defaults.auto_expand_on_scroll),
            i64::from(defaults.hide_on_blur),
            i64::from(defaults.window_draggable),
            defaults.locked_session_id,
        ],
    )?;
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| StoreError::LockPoisoned)
    }

    pub fn upsert_annotation(&self, ann: &Annotation) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO annotations
             (id, session_id, turn_id, quote, prefix, suffix, start_offset, end_offset, body, status, batch_id, created_at, sent_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET
               session_id = excluded.session_id,
               turn_id = excluded.turn_id,
               quote = excluded.quote,
               prefix = excluded.prefix,
               suffix = excluded.suffix,
               start_offset = excluded.start_offset,
               end_offset = excluded.end_offset,
               body = excluded.body,
               status = excluded.status,
               batch_id = excluded.batch_id,
               created_at = excluded.created_at,
               sent_at = excluded.sent_at",
            params![
                ann.id,
                ann.session_id,
                ann.turn_id,
                ann.quote,
                ann.prefix,
                ann.suffix,
                ann.start_offset as i64,
                ann.end_offset as i64,
                ann.body,
                ann.status.as_str(),
                ann.batch_id,
                ann.created_at,
                ann.sent_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_annotations(&self, session_id: &str, include_sent: bool) -> Result<Vec<Annotation>> {
        let conn = self.lock()?;
        let sql = if include_sent {
            "SELECT id, session_id, turn_id, quote, prefix, suffix, start_offset, end_offset, body, status, batch_id, created_at, sent_at
             FROM annotations
             WHERE session_id = ?1
             ORDER BY created_at ASC, id ASC"
        } else {
            "SELECT id, session_id, turn_id, quote, prefix, suffix, start_offset, end_offset, body, status, batch_id, created_at, sent_at
             FROM annotations
             WHERE session_id = ?1 AND status = 'draft'
             ORDER BY created_at ASC, id ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![session_id], |row| {
            let status_raw: String = row.get(9)?;
            let start_raw: i64 = row.get(6)?;
            let end_raw: i64 = row.get(7)?;
            Ok((
                Annotation {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    turn_id: row.get(2)?,
                    quote: row.get(3)?,
                    prefix: row.get(4)?,
                    suffix: row.get(5)?,
                    start_offset: usize::try_from(start_raw).unwrap_or(0),
                    end_offset: usize::try_from(end_raw).unwrap_or(0),
                    body: row.get(8)?,
                    status: AnnotationStatus::Draft,
                    batch_id: row.get(10)?,
                    created_at: row.get(11)?,
                    sent_at: row.get(12)?,
                },
                status_raw,
            ))
        })?;
        let mut items = Vec::new();
        for row in rows {
            let (mut ann, status_raw) = row?;
            ann.status = parse_enum("annotation status", status_raw)?;
            items.push(ann);
        }
        Ok(items)
    }

    pub fn delete_annotation(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM annotations WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn mark_annotations_sent(
        &self,
        ids: &[String],
        batch_id: &str,
        sent_at: &str,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE annotations
                 SET status = 'sent', batch_id = ?1, sent_at = ?2
                 WHERE id = ?3",
            )?;
            for id in ids {
                stmt.execute(params![batch_id, sent_at, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn insert_branch_edge(&self, edge: &BranchEdge) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM dismissed_branches WHERE session_id = ?1",
            params![edge.child_session_id],
        )?;
        conn.execute(
            "INSERT INTO branch_edges
             (child_session_id, parent_session_id, parent_turn_id, parent_turn_index, harness, branch_kind, label, notes, worktree_path, git_base_ref, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(child_session_id) DO UPDATE SET
               parent_session_id = excluded.parent_session_id,
               parent_turn_id = excluded.parent_turn_id,
               parent_turn_index = excluded.parent_turn_index,
               harness = excluded.harness,
               branch_kind = excluded.branch_kind,
               label = excluded.label,
               notes = excluded.notes,
               worktree_path = excluded.worktree_path,
               git_base_ref = excluded.git_base_ref,
               created_at = excluded.created_at",
            params![
                edge.child_session_id,
                edge.parent_session_id,
                edge.parent_turn_id,
                edge.parent_turn_index as i64,
                edge.harness.as_str(),
                edge.branch_kind.as_str(),
                edge.label,
                edge.notes,
                edge.worktree_path,
                edge.git_base_ref,
                edge.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_branch_edge(&self, child_session_id: &str) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM branch_edges WHERE child_session_id = ?1",
            params![child_session_id],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO dismissed_branches (session_id) VALUES (?1)",
            params![child_session_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_dismissed_branch_ids(&self) -> Result<HashSet<String>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT session_id FROM dismissed_branches")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut ids = HashSet::new();
        for row in rows {
            ids.insert(row?);
        }
        Ok(ids)
    }

    pub fn list_branch_edges(&self) -> Result<Vec<BranchEdge>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT child_session_id, parent_session_id, parent_turn_id, parent_turn_index, harness, branch_kind, label, notes, worktree_path, git_base_ref, created_at
             FROM branch_edges
             ORDER BY created_at ASC, child_session_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let parent_turn_raw: i64 = row.get(3)?;
            let harness_raw: String = row.get(4)?;
            let branch_kind_raw: String = row.get(5)?;
            Ok((
                BranchEdge {
                    child_session_id: row.get(0)?,
                    parent_session_id: row.get(1)?,
                    parent_turn_id: row.get(2)?,
                    parent_turn_index: usize::try_from(parent_turn_raw).unwrap_or(0),
                    harness: HarnessKind::Claude,
                    branch_kind: BranchKind::NativeFork,
                    label: row.get(6)?,
                    notes: row.get(7)?,
                    worktree_path: row.get(8)?,
                    git_base_ref: row.get(9)?,
                    created_at: row.get(10)?,
                },
                harness_raw,
                branch_kind_raw,
            ))
        })?;
        let mut edges = Vec::new();
        for row in rows {
            let (mut edge, harness_raw, branch_kind_raw) = row?;
            edge.harness = parse_enum("harness kind", harness_raw)?;
            edge.branch_kind = parse_enum("branch kind", branch_kind_raw)?;
            edges.push(edge);
        }
        Ok(edges)
    }

    pub fn update_branch_meta(&self, child_session_id: &str, label: &str, notes: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE branch_edges SET label = ?1, notes = ?2 WHERE child_session_id = ?3",
            params![label, notes, child_session_id],
        )?;
        Ok(())
    }

    pub fn insert_pending_link(&self, link: &PendingLink) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO pending_links
             (id, parent_session_id, parent_turn_index, label, notes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                link.id,
                link.parent_session_id,
                link.parent_turn_index as i64,
                link.label,
                link.notes,
                link.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_pending_links(&self) -> Result<Vec<PendingLink>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, parent_session_id, parent_turn_index, label, notes, created_at
             FROM pending_links
             ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let turn_raw: i64 = row.get(2)?;
            Ok(PendingLink {
                id: row.get(0)?,
                parent_session_id: row.get(1)?,
                parent_turn_index: usize::try_from(turn_raw).unwrap_or(0),
                label: row.get(3)?,
                notes: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
        let mut links = Vec::new();
        for row in rows {
            links.push(row?);
        }
        Ok(links)
    }

    pub fn delete_pending_link(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM pending_links WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn upsert_worktree(&self, wt: &WorktreeRecord) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO worktrees
             (path, repo_root, branch_name, base_ref, label, session_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET
               repo_root = excluded.repo_root,
               branch_name = excluded.branch_name,
               base_ref = excluded.base_ref,
               label = excluded.label,
               session_id = excluded.session_id,
               created_at = excluded.created_at",
            params![
                wt.path,
                wt.repo_root,
                wt.branch_name,
                wt.base_ref,
                wt.label,
                wt.session_id,
                wt.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_worktrees(&self) -> Result<Vec<WorktreeRecord>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT path, repo_root, branch_name, base_ref, label, session_id, created_at
             FROM worktrees
             ORDER BY created_at DESC, path ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(WorktreeRecord {
                path: row.get(0)?,
                repo_root: row.get(1)?,
                branch_name: row.get(2)?,
                base_ref: row.get(3)?,
                label: row.get(4)?,
                session_id: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        let mut worktrees = Vec::new();
        for row in rows {
            worktrees.push(row?);
        }
        Ok(worktrees)
    }

    pub fn delete_worktree(&self, path: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM worktrees WHERE path = ?1", params![path])?;
        Ok(())
    }

    pub fn clear_branch_worktree_path(&self, wt_path: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE branch_edges SET worktree_path = NULL WHERE worktree_path = ?1",
            params![wt_path],
        )?;
        Ok(())
    }

    pub fn upsert_bookmark(&self, bookmark: &Bookmark) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO bookmarks
             (id, session_id, turn_id, quote, prefix, suffix, start_offset, end_offset, note, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
               session_id = excluded.session_id,
               turn_id = excluded.turn_id,
               quote = excluded.quote,
               prefix = excluded.prefix,
               suffix = excluded.suffix,
               start_offset = excluded.start_offset,
               end_offset = excluded.end_offset,
               note = excluded.note,
               created_at = excluded.created_at",
            params![
                bookmark.id,
                bookmark.session_id,
                bookmark.turn_id,
                bookmark.quote,
                bookmark.prefix,
                bookmark.suffix,
                bookmark.start_offset as i64,
                bookmark.end_offset as i64,
                bookmark.note,
                bookmark.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_bookmarks(&self, session_id: &str) -> Result<Vec<Bookmark>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, session_id, turn_id, quote, prefix, suffix, start_offset, end_offset, note, created_at
             FROM bookmarks
             WHERE session_id = ?1
             ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            let start_raw: i64 = row.get(6)?;
            let end_raw: i64 = row.get(7)?;
            Ok(Bookmark {
                id: row.get(0)?,
                session_id: row.get(1)?,
                turn_id: row.get(2)?,
                quote: row.get(3)?,
                prefix: row.get(4)?,
                suffix: row.get(5)?,
                start_offset: usize::try_from(start_raw).unwrap_or(0),
                end_offset: usize::try_from(end_raw).unwrap_or(0),
                note: row.get(8)?,
                created_at: row.get(9)?,
            })
        })?;
        let mut bookmarks = Vec::new();
        for row in rows {
            bookmarks.push(row?);
        }
        Ok(bookmarks)
    }

    pub fn delete_bookmark(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM bookmarks WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn set_locked_session_id(&self, session_id: Option<&str>) -> Result<()> {
        let conn = self.lock()?;
        let normalized = session_id.map(str::trim).filter(|s| !s.is_empty());
        conn.execute(
            "UPDATE preferences SET locked_session_id = ?1 WHERE id = 1",
            params![normalized],
        )?;
        Ok(())
    }

    pub fn get_preferences(&self) -> Result<UserPreferences> {
        let conn = self.lock()?;
        let prefs = conn.query_row(
            "SELECT language, hotkey, auto_enter, feedback_template_en, feedback_template_zh, hide_dock_icon, default_terminal, auto_expand_on_scroll, hide_on_blur, window_draggable, locked_session_id
             FROM preferences
             WHERE id = 1",
            [],
            |row| {
                let auto_enter_raw: i64 = row.get(2)?;
                let hide_dock_raw: i64 = row.get(5)?;
                let default_terminal_raw: String = row
                    .get::<_, Option<String>>(6)?
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "ghostty".to_string());
                let auto_expand_raw: i64 = row.get(7)?;
                let hide_on_blur_raw: i64 = row.get(8)?;
                let draggable_raw: i64 = row.get(9)?;
                let locked_session_id: Option<String> = row
                    .get::<_, Option<String>>(10)?
                    .filter(|s| !s.trim().is_empty());
                Ok(UserPreferences {
                    language: row.get(0)?,
                    hotkey: row.get(1)?,
                    auto_enter: auto_enter_raw != 0,
                    feedback_template_en: row.get(3)?,
                    feedback_template_zh: row.get(4)?,
                    hide_dock_icon: hide_dock_raw != 0,
                    default_terminal: default_terminal_raw,
                    auto_expand_on_scroll: auto_expand_raw != 0,
                    hide_on_blur: hide_on_blur_raw != 0,
                    window_draggable: draggable_raw != 0,
                    locked_session_id,
                })
            },
        )?;
        Ok(prefs)
    }

    pub fn save_preferences(&self, prefs: &UserPreferences) -> Result<()> {
        let conn = self.lock()?;
        let terminal = if prefs.default_terminal.trim().is_empty() {
            "ghostty"
        } else {
            prefs.default_terminal.trim()
        };
        let locked = prefs
            .locked_session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        conn.execute(
            "INSERT INTO preferences
             (id, language, hotkey, auto_enter, feedback_template_en, feedback_template_zh, hide_dock_icon, default_terminal, auto_expand_on_scroll, hide_on_blur, window_draggable, locked_session_id)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
               language = excluded.language,
               hotkey = excluded.hotkey,
               auto_enter = excluded.auto_enter,
               feedback_template_en = excluded.feedback_template_en,
               feedback_template_zh = excluded.feedback_template_zh,
               hide_dock_icon = excluded.hide_dock_icon,
               default_terminal = excluded.default_terminal,
               auto_expand_on_scroll = excluded.auto_expand_on_scroll,
               hide_on_blur = excluded.hide_on_blur,
               window_draggable = excluded.window_draggable,
               locked_session_id = excluded.locked_session_id",
            params![
                prefs.language,
                prefs.hotkey,
                i64::from(prefs.auto_enter),
                prefs.feedback_template_en,
                prefs.feedback_template_zh,
                i64::from(prefs.hide_dock_icon),
                terminal,
                i64::from(prefs.auto_expand_on_scroll),
                i64::from(prefs.hide_on_blur),
                i64::from(prefs.window_draggable),
                locked,
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AnnotationStatus, BranchKind, HarnessKind};

    #[test]
    fn default_preferences_match_spec() {
        let store = Store::open_in_memory().unwrap();
        let prefs = store.get_preferences().unwrap();
        assert_eq!(prefs.language, "en");
        assert_eq!(prefs.hotkey, "Option+Space");
        assert!(!prefs.auto_enter);
        assert!(prefs.hide_dock_icon);
        assert_eq!(prefs.default_terminal, "ghostty");
        assert!(!prefs.auto_expand_on_scroll);
        assert!(prefs.hide_on_blur);
        assert!(prefs.window_draggable);
        assert!(prefs.locked_session_id.is_none());
        assert!(prefs.feedback_template_en.contains("{{items}}"));
        assert!(prefs.feedback_template_en.contains("{{note}}"));
        assert!(prefs.feedback_template_zh.contains("{{items}}"));
        assert!(prefs.feedback_template_zh.contains("{{note}}"));

        let updated = UserPreferences {
            language: "zh".into(),
            hotkey: "Ctrl+Shift+Space".into(),
            auto_enter: true,
            feedback_template_en: "EN:\n{{items}}\n{{note}}".into(),
            feedback_template_zh: "ZH:\n{{items}}\n{{note}}".into(),
            hide_dock_icon: false,
            default_terminal: "iterm2".into(),
            auto_expand_on_scroll: true,
            hide_on_blur: false,
            window_draggable: false,
            locked_session_id: Some("sess-locked-1".into()),
        };
        store.save_preferences(&updated).unwrap();
        assert_eq!(store.get_preferences().unwrap(), updated);

        store.set_locked_session_id(None).unwrap();
        assert!(store.get_preferences().unwrap().locked_session_id.is_none());

        let bm = Bookmark {
            id: "bm-1".into(),
            session_id: "sess-1".into(),
            turn_id: "turn-2".into(),
            quote: "important decision".into(),
            prefix: "Here is the ".into(),
            suffix: " for v2.".into(),
            start_offset: 12,
            end_offset: 30,
            note: "Key architecture note".into(),
            created_at: "2026-12-23T05:00:00Z".into(),
        };
        store.upsert_bookmark(&bm).unwrap();
        assert_eq!(store.list_bookmarks("sess-1").unwrap(), vec![bm]);
        store.delete_bookmark("bm-1").unwrap();
        assert!(store.list_bookmarks("sess-1").unwrap().is_empty());
    }

    #[test]
    fn annotation_lifecycle_preserves_quotes_and_batch_marks_sent() {
        let store = Store::open_in_memory().unwrap();
        let mut ann = Annotation {
            id: "a1".into(),
            session_id: "s1".into(),
            turn_id: "t4".into(),
            quote: "use \"Redis\" & 'JWT'\nline2".into(),
            prefix: "First, we ".into(),
            suffix: ", and then".into(),
            start_offset: 10,
            end_offset: 34,
            body: "Use stateless JWT instead?".into(),
            status: AnnotationStatus::Draft,
            batch_id: None,
            created_at: "2026-12-22T01:00:00Z".into(),
            sent_at: None,
        };
        store.upsert_annotation(&ann).unwrap();
        let drafts = store.list_annotations("s1", false).unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].quote, "use \"Redis\" & 'JWT'\nline2");

        ann.body = "Updated comment".into();
        store.upsert_annotation(&ann).unwrap();
        assert_eq!(
            store.list_annotations("s1", false).unwrap()[0].body,
            "Updated comment"
        );

        let a2 = Annotation {
            id: "a2".into(),
            session_id: "s1".into(),
            turn_id: "t5".into(),
            quote: "retry loop".into(),
            prefix: "an ".into(),
            suffix: " here".into(),
            start_offset: 3,
            end_offset: 13,
            body: "Add backoff".into(),
            status: AnnotationStatus::Draft,
            batch_id: None,
            created_at: "2026-12-22T01:01:00Z".into(),
            sent_at: None,
        };
        store.upsert_annotation(&a2).unwrap();
        store.delete_annotation("a2").unwrap();
        assert_eq!(store.list_annotations("s1", true).unwrap().len(), 1);

        store.mark_annotations_sent(&[], "empty", "2026-12-22T01:02:00Z").unwrap();
        assert_eq!(store.list_annotations("s1", false).unwrap().len(), 1);

        store
            .mark_annotations_sent(&["a1".into()], "b1", "2026-12-22T01:05:00Z")
            .unwrap();
        assert_eq!(store.list_annotations("s1", false).unwrap().len(), 0);
        let all = store.list_annotations("s1", true).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].status, AnnotationStatus::Sent);
        assert_eq!(all[0].batch_id.as_deref(), Some("b1"));
        assert_eq!(all[0].sent_at.as_deref(), Some("2026-12-22T01:05:00Z"));
    }

    #[test]
    fn branch_edges_pending_links_and_worktrees_roundtrip() {
        let store = Store::open_in_memory().unwrap();

        let edge = BranchEdge {
            child_session_id: "child-1".into(),
            parent_session_id: "parent-1".into(),
            parent_turn_id: "turn-4".into(),
            parent_turn_index: 4,
            harness: HarnessKind::Claude,
            branch_kind: BranchKind::NativeFork,
            label: "try-grpc".into(),
            notes: "Explore gRPC streaming".into(),
            worktree_path: Some("/tmp/wt/try-grpc".into()),
            git_base_ref: Some("abc1234".into()),
            created_at: "2026-12-22T02:00:00Z".into(),
        };
        store.insert_branch_edge(&edge).unwrap();
        assert_eq!(store.list_branch_edges().unwrap(), vec![edge.clone()]);

        store
            .update_branch_meta("child-1", "try-grpc-v2", "Switched to bidi stream")
            .unwrap();
        let edges = store.list_branch_edges().unwrap();
        assert_eq!(edges[0].label, "try-grpc-v2");
        assert_eq!(edges[0].notes, "Switched to bidi stream");

        let link = PendingLink {
            id: "pl-1".into(),
            parent_session_id: "agy-parent".into(),
            parent_turn_index: 3,
            label: "alt-approach".into(),
            notes: "Context handoff from turn 3".into(),
            created_at: "2026-12-22T02:05:00Z".into(),
        };
        store.insert_pending_link(&link).unwrap();
        assert_eq!(store.list_pending_links().unwrap(), vec![link]);
        store.delete_pending_link("pl-1").unwrap();
        assert!(store.list_pending_links().unwrap().is_empty());

        let mut wt = WorktreeRecord {
            path: "/tmp/wt/repo-try-grpc".into(),
            repo_root: "/tmp/repo".into(),
            branch_name: "nf/try-grpc-ab12".into(),
            base_ref: "abc1234".into(),
            label: "try-grpc".into(),
            session_id: None,
            created_at: "2026-12-22T02:00:00Z".into(),
        };
        store.upsert_worktree(&wt).unwrap();
        assert_eq!(store.list_worktrees().unwrap(), vec![wt.clone()]);

        wt.session_id = Some("child-1".into());
        store.upsert_worktree(&wt).unwrap();
        assert_eq!(
            store.list_worktrees().unwrap()[0].session_id.as_deref(),
            Some("child-1")
        );

        store.delete_worktree(&wt.path).unwrap();
        assert!(store.list_worktrees().unwrap().is_empty());

        store.clear_branch_worktree_path("/tmp/wt/try-grpc").unwrap();
        assert!(store.list_branch_edges().unwrap()[0].worktree_path.is_none());

        // Deleting a branch edge removes it and records a dismissal tombstone
        store.delete_branch_edge("child-1").unwrap();
        assert!(store.list_branch_edges().unwrap().is_empty());
        assert!(store
            .list_dismissed_branch_ids()
            .unwrap()
            .contains("child-1"));

        // Re-inserting clears the dismissal tombstone
        store.insert_branch_edge(&edge).unwrap();
        assert_eq!(store.list_branch_edges().unwrap().len(), 1);
        assert!(!store
            .list_dismissed_branch_ids()
            .unwrap()
            .contains("child-1"));
    }

    #[test]
    fn store_open_persists_across_reopen_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("state.db");

        {
            let store = Store::open(&db_path).unwrap();
            let mut prefs = store.get_preferences().unwrap();
            prefs.language = "zh".into();
            store.save_preferences(&prefs).unwrap();

            let link = PendingLink {
                id: "pl-disk".into(),
                parent_session_id: "agy-1".into(),
                parent_turn_index: 2,
                label: "disk-branch".into(),
                notes: "persisted".into(),
                created_at: "2026-12-22T03:00:00Z".into(),
            };
            store.insert_pending_link(&link).unwrap();
        }

        assert!(db_path.exists());
        let reopened = Store::open(&db_path).unwrap();
        assert_eq!(reopened.get_preferences().unwrap().language, "zh");
        assert_eq!(reopened.list_pending_links().unwrap().len(), 1);
    }
}
