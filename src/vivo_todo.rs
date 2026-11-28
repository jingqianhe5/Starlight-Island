//! Read a versioned, locally produced snapshot without touching the local TodoList.

use serde::Deserialize;
use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ITEMS: usize = 1000;

#[derive(Deserialize)]
pub(crate) struct Item {
    pub id: String,
    pub text: String,
    // Some provider formats cannot prove completion yet.
    pub done: Option<bool>,
}

#[derive(Default, Deserialize)]
struct Snapshot {
    version: u32,
    last_success: Option<String>,
    last_attempt: String,
    issue: Option<String>,
    items: Vec<Item>,
}

impl Snapshot {
    fn confirmed(&self) -> bool {
        self.issue.is_none() && self.last_success.is_some()
    }

    fn read(path: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        File::open(path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        Self::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() as u64 > MAX_BYTES { return None; }
        let mut snapshot: Self = serde_json::from_slice(bytes).ok()?;
        let mut ids = HashSet::new();
        if snapshot.version != 1 || snapshot.items.len() > MAX_ITEMS
            || snapshot.items.iter().any(|item| {
                item.id.is_empty() || item.id.len() > 128 || item.text.trim().is_empty()
                    || item.text.len() > 4096 || !ids.insert(item.id.as_str())
            })
        {
            return None;
        }
        snapshot.items.sort_by_key(|item| item.done == Some(true));
        Some(snapshot)
    }
}

#[derive(Default)]
pub(crate) struct Feed {
    path: Option<PathBuf>,
    local_done: BTreeSet<String>,
    overlay_path: Option<PathBuf>,
    overlay_error: bool,
    overlay_prune_failed: bool,
    next_poll: f64,
    loaded_stamp: Option<(SystemTime, u64)>,
    read_failed: bool,
    snapshot: Snapshot,
}

impl Feed {
    pub fn from_environment() -> Self {
        let path = std::env::var_os("DAOZAI_VIVO_TODO_FILE")
            .filter(|value| !value.is_empty()).map(PathBuf::from);
        let overlay_path = path.as_ref().map(|_| crate::model::config_dir().join("vivo-todo-local-completion.json"));
        let mut feed = Self { path, overlay_path, ..Self::default() };
        if let Some(path) = feed.overlay_path.as_deref() {
            match fs::read(path) {
                Ok(bytes) => match serde_json::from_slice::<BTreeSet<String>>(&bytes) {
                    Ok(ids) if ids.len() <= MAX_ITEMS && ids.iter().all(|id| !id.is_empty() && id.len() <= 128) => {
                        feed.local_done = ids;
                    }
                    _ => feed.overlay_error = true,
                },
                Err(error) => feed.overlay_error = error.kind() != std::io::ErrorKind::NotFound,
            }
        }
        feed
    }

    pub fn enabled(&self) -> bool { self.path.is_some() }

    pub fn done_count(&self) -> usize {
        self.items().iter().filter(|item| item.done == Some(true)).count()
    }

    pub fn items(&self) -> &[Item] { &self.snapshot.items }

    pub fn confirmed_items(&self) -> Option<&[Item]> {
        (!self.read_failed && self.snapshot.confirmed()).then(|| self.items())
    }

    pub fn local_done(&self, id: &str) -> bool {
        self.local_done.contains(id)
    }

    pub fn overlay_error(&self) -> bool { self.overlay_error || self.overlay_prune_failed }

    pub fn set_local_done(&mut self, id: &str, completed: bool) -> Result<(), &'static str> {
        let item = self.items().iter().find(|item| item.id == id).ok_or("这条 vivo 待办已移除")?;
        if item.done != Some(false) {
            return Err("vivo 状态已经变化，请在 vivo 中修改");
        }
        let mut next = self.local_done.clone();
        if completed { next.insert(id.to_owned()); } else { next.remove(id); }
        self.save_overlay(next)
    }

    fn save_overlay(&mut self, next: BTreeSet<String>) -> Result<(), &'static str> {
        let error = "无法保存仅电脑端的完成状态";
        if self.overlay_error { return Err(error); }
        if next != self.local_done {
            let path = self.overlay_path.as_deref().ok_or(error)?;
            let bytes = serde_json::to_vec(&next).map_err(|_| error)?;
            let parent = path.parent().ok_or(error)?;
            fs::create_dir_all(parent).and_then(|_| crate::model::atomic_write(path, &bytes))
                .map_err(|_| error)?;
            self.local_done = next;
        }
        Ok(())
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        if snapshot.confirmed() && !self.local_done.is_empty() {
            // A confirmed delete or vendor completion retires the local overlay.
            // An unavailable source and items with unknown completion retain it.
            let keep = snapshot.items.iter()
                .filter(|item| item.done != Some(true) && self.local_done(&item.id))
                .map(|item| item.id.clone()).collect();
            self.overlay_prune_failed = self.save_overlay(keep).is_err();
        }
        self.snapshot = snapshot;
    }

    pub fn poll(&mut self, time: f64) {
        let Some(path) = self.path.as_deref() else { return; };
        if time < self.next_poll { return; }
        self.next_poll = time + 2.0;
        let stamp = fs::metadata(path).ok().and_then(|meta| Some((meta.modified().ok()?, meta.len())));
        if stamp.is_some() && stamp == self.loaded_stamp && !self.read_failed && !self.overlay_prune_failed { return; }
        if let Some(snapshot) = Snapshot::read(path) {
            self.apply_snapshot(snapshot);
            self.loaded_stamp = stamp;
            self.read_failed = false;
        } else {
            self.read_failed = true;
        }
    }

    pub fn status(&self) -> &'static str {
        if self.snapshot.issue.as_deref() == Some("source_unverified") {
            return "尚未确认手机数据源";
        }
        if self.read_failed || self.snapshot.issue.is_some() {
            return if self.snapshot.last_success.is_some() { "同步异常 · 上次数据" } else { "等待可读数据" };
        }
        if chrono::DateTime::parse_from_rfc3339(&self.snapshot.last_attempt).ok()
            .is_some_and(|time| (chrono::Utc::now() - time.with_timezone(&chrono::Utc)).num_seconds() > 90)
        {
            return "同步暂停 · 上次数据";
        }
        if self.snapshot.last_success.is_some() { "只读同步" } else { "等待首次同步" }
    }

    pub fn sync_time(&self) -> Option<String> {
        let time = chrono::DateTime::parse_from_rfc3339(self.snapshot.last_success.as_deref()?).ok()?;
        Some(time.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::Snapshot;

    #[test]
    fn local_completion_survives_offline_refresh_and_reconciles_confirmed_changes() {
        use super::{Feed, Item, Snapshot};
        let root = std::env::temp_dir().join(format!("daozai-vivo-overlay-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("completion.json");
        let snapshot = |done: Option<bool>, include: bool, issue: Option<&str>| Snapshot {
            last_success: Some("2026-11-20T09:00:00+08:00".into()),
            issue: issue.map(str::to_owned),
            items: [("a", done, include), ("b", Some(false), true)].into_iter()
                .filter(|(_, _, include)| *include)
                .map(|(id, done, _)| Item { id: id.into(), text: "same title".into(), done })
                .collect(),
            ..Default::default()
        };
        let mut feed = Feed { overlay_path: Some(path.clone()), ..Default::default() };
        feed.apply_snapshot(snapshot(Some(false), true, None));
        feed.set_local_done("a", true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"["a"]"#);
        feed.apply_snapshot(snapshot(None, false, Some("cache_unavailable")));
        assert!(feed.local_done("a"));
        feed.apply_snapshot(snapshot(Some(false), true, None));
        assert!(feed.local_done("a"));
        assert!(!feed.local_done("b"));
        feed.set_local_done("a", false).unwrap();
        assert!(!feed.local_done("a"));
        feed.set_local_done("a", true).unwrap();
        feed.apply_snapshot(snapshot(Some(true), true, None));
        assert!(!feed.local_done("a"));
        assert_eq!(feed.done_count(), 1);
        assert!(feed.set_local_done("a", false).is_err());
        feed.apply_snapshot(snapshot(Some(false), true, None));
        assert!(!feed.local_done("a"));
        feed.set_local_done("a", true).unwrap();
        feed.apply_snapshot(snapshot(None, false, None));
        assert!(!feed.local_done("a"));
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn loads_distinct_states_and_rejects_duplicate_ids() {
        let data = br#"{"version":1,"last_success":null,"last_attempt":"now","issue":null,
            "items":[{"id":"a","text":"same","done":false},{"id":"b","text":"same","done":true}]}"#;
        let snapshot = Snapshot::decode(data).unwrap();
        assert_eq!(snapshot.items.len(), 2);
        assert_eq!(snapshot.items[0].done, Some(false));
        assert_eq!(snapshot.items[1].done, Some(true));
        let duplicate = std::str::from_utf8(data).unwrap().replace(r#""id":"b""#, r#""id":"a""#);
        assert!(Snapshot::decode(duplicate.as_bytes()).is_none());
    }

    #[test]
    fn retains_metadata_for_last_success_when_source_fails() {
        let data = br#"{"version":1,"last_success":"2026-11-19T13:50:00+00:00",
            "last_attempt":"2026-11-19T13:51:00+00:00","issue":"cache_busy",
            "items":[{"id":"a","text":"previous","done":null}]}"#;
        let snapshot = Snapshot::decode(data).unwrap();
        assert_eq!(snapshot.issue.as_deref(), Some("cache_busy"));
        assert!(snapshot.last_success.is_some());
        assert_eq!(snapshot.items[0].text, "previous");
    }
}
