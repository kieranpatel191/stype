use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::persistence::{atomic_write, data_dir};

const ASSISTANT_DIR: &str = "assistant";
const SESSIONS_DIR: &str = "sessions";
const INDEX_FILE: &str = "index.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantTokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<AssistantToolCall>,
    #[serde(default)]
    pub usage: Option<AssistantTokenUsage>,
    pub created_at: String,
}

impl AssistantMessage {
    #[cfg(test)]
    pub fn user(content: String) -> Self {
        Self::plain("user", content)
    }

    pub fn user_with_images(content: String, images: Vec<String>) -> Self {
        let mut message = Self::plain("user", content);
        message.images = images;
        message
    }

    pub fn assistant(content: String) -> Self {
        Self::plain("assistant", content)
    }

    pub fn assistant_with_usage(content: String, usage: Option<AssistantTokenUsage>) -> Self {
        let mut message = Self::plain("assistant", content);
        message.usage = usage;
        message
    }

    pub fn tool(tool_call_id: String, content: String) -> Self {
        Self {
            role: "tool".to_string(),
            content,
            images: Vec::new(),
            tool_call_id: Some(tool_call_id),
            tool_calls: Vec::new(),
            usage: None,
            created_at: Utc::now().to_rfc3339(),
        }
    }

    pub fn assistant_tool_calls(tool_calls: Vec<AssistantToolCall>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: String::new(),
            images: Vec::new(),
            tool_call_id: None,
            tool_calls,
            usage: None,
            created_at: Utc::now().to_rfc3339(),
        }
    }

    fn plain(role: &str, content: String) -> Self {
        Self {
            role: role.to_string(),
            content,
            images: Vec::new(),
            tool_call_id: None,
            tool_calls: Vec::new(),
            usage: None,
            created_at: Utc::now().to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantSession {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub system_prompt_snapshot: String,
    #[serde(default)]
    pub messages: Vec<AssistantMessage>,
}

impl AssistantSession {
    pub fn new(system_prompt_snapshot: String) -> Self {
        let now = Utc::now().to_rfc3339();
        Self {
            id: Uuid::new_v4().to_string(),
            title: "新会话".to_string(),
            created_at: now.clone(),
            updated_at: now,
            pinned: false,
            summary: String::new(),
            system_prompt_snapshot,
            messages: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantSessionIndexEntry {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub summary: String,
}

impl From<&AssistantSession> for AssistantSessionIndexEntry {
    fn from(session: &AssistantSession) -> Self {
        Self {
            id: session.id.clone(),
            title: session.title.clone(),
            created_at: session.created_at.clone(),
            updated_at: session.updated_at.clone(),
            pinned: session.pinned,
            summary: session.summary.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct AssistantSessionIndex {
    #[serde(default)]
    sessions: Vec<AssistantSessionIndexEntry>,
}

pub struct AssistantStore {
    root: PathBuf,
    lock: Mutex<()>,
}

impl AssistantStore {
    pub fn new() -> Result<Self> {
        Self::new_at(data_dir()?.join(ASSISTANT_DIR))
    }

    pub fn new_at(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join(SESSIONS_DIR))
            .with_context(|| format!("create assistant dir failed: {}", root.display()))?;
        Ok(Self {
            root,
            lock: Mutex::new(()),
        })
    }

    pub fn list(&self) -> Result<Vec<AssistantSessionIndexEntry>> {
        let _guard = self.lock.lock();
        let mut sessions = self.read_index_locked()?.sessions;
        sort_index_entries(&mut sessions);
        Ok(sessions)
    }

    pub fn get(&self, id: &str) -> Result<Option<AssistantSession>> {
        let _guard = self.lock.lock();
        let path = self.session_path(id);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path).with_context(|| format!("read failed: {}", path.display()))?;
        serde_json::from_slice(&bytes)
            .with_context(|| format!("decode failed: {}", path.display()))
            .map(Some)
    }

    pub fn create(&self, system_prompt_snapshot: String) -> Result<AssistantSession> {
        let session = AssistantSession::new(system_prompt_snapshot);
        self.save(&session)?;
        Ok(session)
    }

    pub fn save(&self, session: &AssistantSession) -> Result<()> {
        let _guard = self.lock.lock();
        self.write_session_locked(session)?;
        let mut index = self.read_index_locked()?;
        index.sessions.retain(|entry| entry.id != session.id);
        index
            .sessions
            .insert(0, AssistantSessionIndexEntry::from(session));
        sort_index_entries(&mut index.sessions);
        self.write_index_locked(&index)
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        let _guard = self.lock.lock();
        let mut removed = false;
        let path = self.session_path(id);
        if path.exists() {
            fs::remove_file(&path).with_context(|| format!("delete failed: {}", path.display()))?;
            removed = true;
        }
        let mut index = self.read_index_locked()?;
        let before = index.sessions.len();
        index.sessions.retain(|entry| entry.id != id);
        if index.sessions.len() != before {
            removed = true;
            self.write_index_locked(&index)?;
        }
        Ok(removed)
    }

    pub fn delete_many(&self, ids: &[String]) -> Result<usize> {
        let _guard = self.lock.lock();
        let targets: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if targets.is_empty() {
            return Ok(0);
        }

        let mut removed_ids = HashSet::new();
        for id in &targets {
            let path = self.session_path(id);
            if path.exists() {
                fs::remove_file(&path)
                    .with_context(|| format!("delete failed: {}", path.display()))?;
                removed_ids.insert((*id).to_string());
            }
        }

        let mut index = self.read_index_locked()?;
        let before = index.sessions.len();
        index.sessions.retain(|entry| {
            let remove = targets.contains(entry.id.as_str());
            if remove {
                removed_ids.insert(entry.id.clone());
            }
            !remove
        });
        if index.sessions.len() != before {
            self.write_index_locked(&index)?;
        }
        Ok(removed_ids.len())
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<Option<AssistantSession>> {
        let _guard = self.lock.lock();
        let path = self.session_path(id);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path).with_context(|| format!("read failed: {}", path.display()))?;
        let mut session: AssistantSession = serde_json::from_slice(&bytes)
            .with_context(|| format!("decode failed: {}", path.display()))?;
        session.title = title.trim().chars().take(80).collect();
        session.updated_at = Utc::now().to_rfc3339();
        self.write_session_locked(&session)?;

        let mut index = self.read_index_locked()?;
        index.sessions.retain(|entry| entry.id != session.id);
        index
            .sessions
            .insert(0, AssistantSessionIndexEntry::from(&session));
        sort_index_entries(&mut index.sessions);
        self.write_index_locked(&index)?;
        Ok(Some(session))
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<Option<AssistantSession>> {
        let _guard = self.lock.lock();
        let path = self.session_path(id);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path).with_context(|| format!("read failed: {}", path.display()))?;
        let mut session: AssistantSession = serde_json::from_slice(&bytes)
            .with_context(|| format!("decode failed: {}", path.display()))?;
        session.pinned = pinned;
        self.write_session_locked(&session)?;

        let mut index = self.read_index_locked()?;
        index.sessions.retain(|entry| entry.id != session.id);
        index
            .sessions
            .insert(0, AssistantSessionIndexEntry::from(&session));
        sort_index_entries(&mut index.sessions);
        self.write_index_locked(&index)?;
        Ok(Some(session))
    }

    fn session_path(&self, id: &str) -> PathBuf {
        self.root.join(SESSIONS_DIR).join(format!("{id}.json"))
    }

    fn index_path(&self) -> PathBuf {
        self.root.join(INDEX_FILE)
    }

    fn read_index_locked(&self) -> Result<AssistantSessionIndex> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(AssistantSessionIndex::default());
        }
        let bytes = fs::read(&path).with_context(|| format!("read failed: {}", path.display()))?;
        if bytes.is_empty() {
            return Ok(AssistantSessionIndex::default());
        }
        serde_json::from_slice(&bytes).with_context(|| format!("decode failed: {}", path.display()))
    }

    fn write_session_locked(&self, session: &AssistantSession) -> Result<()> {
        let json = serde_json::to_vec_pretty(session).context("encode assistant session failed")?;
        atomic_write(&self.session_path(&session.id), &json)
    }

    fn write_index_locked(&self, index: &AssistantSessionIndex) -> Result<()> {
        let json = serde_json::to_vec_pretty(index).context("encode assistant index failed")?;
        atomic_write(&self.index_path(), &json)
    }
}

fn sort_index_entries(sessions: &mut [AssistantSessionIndexEntry]) {
    sessions.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then(b.updated_at.cmp(&a.updated_at))
            .then(a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "openless-assistant-store-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn store_writes_session_and_keeps_index_consistent() {
        let root = temp_root("index");
        let store = AssistantStore::new_at(root.clone()).unwrap();
        let mut session = store.create("system snapshot".to_string()).unwrap();
        session.title = "第一轮".to_string();
        session.summary = "已确认目标".to_string();
        session
            .messages
            .push(AssistantMessage::user("你好".to_string()));
        session.updated_at = "2026-07-07T00:00:00Z".to_string();
        store.save(&session).unwrap();

        let loaded = store.get(&session.id).unwrap().unwrap();
        assert_eq!(loaded.messages[0].content, "你好");
        let index = store.list().unwrap();
        assert_eq!(index.len(), 1);
        assert_eq!(index[0].id, session.id);
        assert_eq!(index[0].title, "第一轮");
        assert_eq!(index[0].summary, "已确认目标");
        assert!(!index[0].pinned);

        assert!(store.delete(&session.id).unwrap());
        assert!(store.get(&session.id).unwrap().is_none());
        assert!(store.list().unwrap().is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn assistant_message_defaults_images_for_legacy_json() {
        let json = r#"{
            "role": "user",
            "content": "旧会话消息",
            "createdAt": "2026-07-07T00:00:00Z"
        }"#;

        let message: AssistantMessage = serde_json::from_str(json).unwrap();

        assert_eq!(message.content, "旧会话消息");
        assert!(message.images.is_empty());
        assert!(message.usage.is_none());
    }

    #[test]
    fn store_renames_session_and_updates_index_title() {
        let root = temp_root("rename");
        let store = AssistantStore::new_at(root.clone()).unwrap();
        let session = store.create("system snapshot".to_string()).unwrap();

        let renamed = store.rename(&session.id, "  项目复盘  ").unwrap().unwrap();

        assert_eq!(renamed.title, "项目复盘");
        assert_eq!(store.get(&session.id).unwrap().unwrap().title, "项目复盘");
        assert_eq!(store.list().unwrap()[0].title, "项目复盘");
        assert!(store.rename("missing", "不会创建").unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn store_deletes_multiple_sessions_in_one_index_update() {
        let root = temp_root("delete-many");
        let store = AssistantStore::new_at(root.clone()).unwrap();
        let first = store.create("system snapshot".to_string()).unwrap();
        let second = store.create("system snapshot".to_string()).unwrap();
        let third = store.create("system snapshot".to_string()).unwrap();

        let removed = store
            .delete_many(&[first.id.clone(), third.id.clone(), "missing".to_string()])
            .unwrap();

        assert_eq!(removed, 2);
        assert!(store.get(&first.id).unwrap().is_none());
        assert!(store.get(&third.id).unwrap().is_none());
        assert!(store.get(&second.id).unwrap().is_some());
        let index = store.list().unwrap();
        assert_eq!(index.len(), 1);
        assert_eq!(index[0].id, second.id);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn store_sets_session_pinned_and_sorts_pinned_first() {
        let root = temp_root("pin");
        let store = AssistantStore::new_at(root.clone()).unwrap();
        let mut old = store.create("system snapshot".to_string()).unwrap();
        old.title = "旧会话".to_string();
        old.updated_at = "2026-07-07T00:00:00Z".to_string();
        store.save(&old).unwrap();
        let mut recent = store.create("system snapshot".to_string()).unwrap();
        recent.title = "新会话".to_string();
        recent.updated_at = "2026-07-07T00:10:00Z".to_string();
        store.save(&recent).unwrap();

        let pinned = store.set_pinned(&old.id, true).unwrap().unwrap();

        assert!(pinned.pinned);
        assert!(store.get(&old.id).unwrap().unwrap().pinned);
        let index = store.list().unwrap();
        assert_eq!(index[0].id, old.id);
        assert!(index[0].pinned);
        assert_eq!(index[1].id, recent.id);
        assert!(!index[1].pinned);

        let unpinned = store.set_pinned(&old.id, false).unwrap().unwrap();

        assert!(!unpinned.pinned);
        assert!(!store.get(&old.id).unwrap().unwrap().pinned);
        assert!(store.set_pinned("missing", true).unwrap().is_none());
        let index = store.list().unwrap();
        assert_eq!(index[0].id, recent.id);
        assert_eq!(index[1].id, old.id);
        let _ = fs::remove_dir_all(root);
    }
}
