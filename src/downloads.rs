//! 文件下载监测：自动追踪主流 Chromium 浏览器（Edge / Chrome / Brave / Vivaldi / Opera）
//! 的 `History` 下载记录与系统下载目录的常见临时下载文件（`.crdownload` / `.part` / `.xltd` 等），
//! 实时产出下载进度、速率与完成事件，零文件锁冲突、低频低耗运行。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveDownload {
    pub name: String,
    pub path: PathBuf,
    pub received: u64,
    pub total: Option<u64>,
    pub speed_bps: f64,
    /// 总大小已知时为 `Some(0.0..=1.0)`；未知总大小（如部分第三方下载器）为 `None`。
    pub progress: Option<f32>,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompletedDownload {
    pub name: String,
    pub path: PathBuf,
    pub seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub active: Option<ActiveDownload>,
    pub completed: Option<CompletedDownload>,
}

const TEMP_EXTS: &[&str] = &[
    ".crdownload",
    ".part",
    ".download",
    ".xltd",
    ".fdmdownload",
    ".aria2",
    ".opdownload",
    ".bc!",
    ".!ut",
    ".!qb",
    ".tmp",
];

/// 判断路径是否为下载临时文件，若是则返回去掉临时后缀后的最终文件名与推测最终路径。
pub fn parse_temp_download(path: &Path) -> Option<(String, PathBuf)> {
    let fname = path.file_name()?.to_string_lossy();
    let lower = fname.to_ascii_lowercase();
    for ext in TEMP_EXTS {
        if lower.ends_with(ext) && fname.len() > ext.len() {
            let trimmed = &fname[..fname.len() - ext.len()];
            // 忽略浏览器内部极短或隐藏临时文件（如 "Unconfirmed 12345" 仍可展示，但跳过以 "." 开头的隐藏文件）
            if trimmed.starts_with('.') {
                return None;
            }
            let target = path.with_file_name(trimmed);
            return Some((trimmed.to_string(), target));
        }
    }
    None
}

/// 读取标准 aria2 控制文件（`.aria2`）中的总字节数（v1 规范：2B version + 4B ext + 4B info_hash_len + hash + 4B piece_len + 8B total_length）。
fn read_aria2_total(path: &Path) -> Option<u64> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("aria2")) {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    if data.len() < 22 {
        return None;
    }
    let hash_len = u32::from_be_bytes([data[6], data[7], data[8], data[9]]) as usize;
    let off = 10usize.checked_add(hash_len)?.checked_add(4)?;
    if data.len() < off + 8 {
        return None;
    }
    let total = u64::from_be_bytes(data[off..off + 8].try_into().ok()?);
    (total > 0).then_some(total)
}

/// 格式化下载速率（如 `12.4 MB/s` / `480 KB/s`）。
pub fn format_speed(bps: f64) -> String {
    if bps <= 1.0 {
        return String::new();
    }
    if bps >= 1_048_576.0 {
        format!("{:.1} MB/s", bps / 1_048_576.0)
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

#[derive(Clone, Debug)]
struct TrackedEntry {
    name: String,
    target_path: PathBuf,
    temp_path: PathBuf,
    received: u64,
    total: Option<u64>,
    last_bytes: u64,
    last_time: Instant,
    speed_bps: f64,
    last_seen: Instant,
}

#[derive(Clone, Debug)]
struct BrowserRow {
    target_path: PathBuf,
    current_path: PathBuf,
    received: u64,
    total: u64,
}

#[derive(Default)]
struct Scanner {
    tracked: HashMap<PathBuf, TrackedEntry>,
    completed_seq: u64,
    last_completed: Option<CompletedDownload>,
    history_mtimes: HashMap<PathBuf, SystemTime>,
    cached_browser_rows: Vec<BrowserRow>,
}

impl Scanner {
    fn poll(&mut self, dirs: &[PathBuf], history_dbs: &[PathBuf], now: Instant) -> Snapshot {
        let mut active_keys: HashMap<PathBuf, (String, PathBuf, PathBuf, u64, Option<u64>)> = HashMap::new();

        // 1) 扫描下载目录中的活跃临时文件（仅纳入 20 秒内有写入或正在增长的文件，过滤陈旧残留）
        let sys_now = SystemTime::now();
        let mut saw_crdownload = false;
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            for entry in rd.flatten() {
                let path = entry.path();
                let Some((name, target)) = parse_temp_download(&path) else { continue };
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                let len = meta.len();
                let recent = meta
                    .modified()
                    .ok()
                    .and_then(|m| sys_now.duration_since(m).ok())
                    .is_some_and(|age| age <= Duration::from_secs(20));
                let growing = self.tracked.get(&path).is_some_and(|prev| len > prev.received);
                if !recent && !growing {
                    continue;
                }
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("crdownload"))
                {
                    saw_crdownload = true;
                }
                let total = read_aria2_total(&path);
                let effective_len = if total.is_some() {
                    std::fs::metadata(&target).map(|m| m.len()).unwrap_or(len)
                } else {
                    len
                };
                active_keys.insert(path.clone(), (name, target, path, effective_len, total));
            }
        }

        // 2) 查询 Chromium 浏览器 History 数据库（获取精确 total_bytes 与真实目标文件名）
        #[cfg(windows)]
        {
            let mut need_query = saw_crdownload;
            for db in history_dbs {
                if let Ok(mtime) = std::fs::metadata(db).and_then(|m| m.modified()) {
                    if self.history_mtimes.get(db) != Some(&mtime) {
                        self.history_mtimes.insert(db.clone(), mtime);
                        need_query = true;
                    }
                }
            }
            if need_query {
                let mut rows = Vec::new();
                for db in history_dbs {
                    rows.extend(read_chromium_in_progress(db));
                }
                self.cached_browser_rows = rows;
            }
        }
        #[cfg(not(windows))]
        let _ = history_dbs;

        for row in &self.cached_browser_rows {
            // 优先使用磁盘当前临时文件的实时字节数，避免 History 延迟刷新导致进度条一跳一跳
            let disk_len = std::fs::metadata(&row.current_path)
                .map(|m| m.len())
                .unwrap_or(row.received);
            let received = disk_len.max(row.received);
            let total = (row.total > 0).then_some(row.total);
            let name = row
                .target_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "下载文件".into());
            active_keys.insert(
                row.current_path.clone(),
                (name, row.target_path.clone(), row.current_path.clone(), received, total),
            );
        }

        // 3) 更新速率与已跟踪条目
        for (key, (name, target_path, temp_path, received, total)) in &active_keys {
            if let Some(prev) = self.tracked.get_mut(key) {
                let dt = now.duration_since(prev.last_time).as_secs_f64();
                if dt >= 0.25 {
                    let delta = received.saturating_sub(prev.last_bytes) as f64;
                    let inst = delta / dt;
                    prev.speed_bps = if prev.speed_bps <= 1.0 {
                        inst
                    } else {
                        prev.speed_bps * 0.65 + inst * 0.35
                    };
                    prev.last_bytes = *received;
                    prev.last_time = now;
                }
                prev.name = name.clone();
                prev.target_path = target_path.clone();
                prev.received = *received;
                if total.is_some() {
                    prev.total = *total;
                }
                prev.last_seen = now;
            } else {
                self.tracked.insert(
                    key.clone(),
                    TrackedEntry {
                        name: name.clone(),
                        target_path: target_path.clone(),
                        temp_path: temp_path.clone(),
                        received: *received,
                        total: *total,
                        last_bytes: *received,
                        last_time: now,
                        speed_bps: 0.0,
                        last_seen: now,
                    },
                );
            }
        }

        // 4) 检查消失的条目：若最终目标文件已落盘则判定为下载完成
        let vanished: Vec<PathBuf> = self
            .tracked
            .keys()
            .filter(|k| !active_keys.contains_key(*k))
            .cloned()
            .collect();
        for key in vanished {
            if let Some(entry) = self.tracked.remove(&key) {
                if !entry.temp_path.exists() && entry.target_path.exists() {
                    self.completed_seq += 1;
                    self.last_completed = Some(CompletedDownload {
                        name: entry.name,
                        path: entry.target_path,
                        seq: self.completed_seq,
                    });
                }
            }
        }

        // 5) 汇总当前活跃下载（多任务时合并总进度与总速率，优先展示已知总大小的任务名）
        let active = if self.tracked.is_empty() {
            None
        } else {
            let count = self.tracked.len();
            let mut sum_received = 0u64;
            let mut sum_total = 0u64;
            let mut all_have_total = true;
            let mut sum_speed = 0.0f64;
            let mut primary: Option<&TrackedEntry> = None;

            for entry in self.tracked.values() {
                sum_received = sum_received.saturating_add(entry.received);
                sum_speed += entry.speed_bps;
                match entry.total {
                    Some(t) if t > 0 => sum_total = sum_total.saturating_add(t),
                    _ => all_have_total = false,
                }
                if primary.is_none_or(|p| {
                    (entry.total.is_some(), entry.received) > (p.total.is_some(), p.received)
                }) {
                    primary = Some(entry);
                }
            }
            let p = primary.unwrap();
            let progress = if all_have_total && sum_total > 0 {
                Some((sum_received as f64 / sum_total as f64).clamp(0.0, 1.0) as f32)
            } else {
                p.total
                    .filter(|&t| t > 0)
                    .map(|t| (p.received as f64 / t as f64).clamp(0.0, 1.0) as f32)
            };
            Some(ActiveDownload {
                name: p.name.clone(),
                path: p.target_path.clone(),
                received: sum_received,
                total: if all_have_total && sum_total > 0 {
                    Some(sum_total)
                } else {
                    p.total
                },
                speed_bps: sum_speed,
                progress,
                count,
            })
        };

        Snapshot {
            active,
            completed: self.last_completed.clone(),
        }
    }
}

/// 后台下载监测器句柄：每 700ms 轻量轮询并在状态变化时唤醒 UI 重绘。
pub struct Monitor {
    latest: Arc<Mutex<Snapshot>>,
}

impl Monitor {
    pub fn start(ctx: eframe::egui::Context) -> Self {
        let latest = Arc::new(Mutex::new(Snapshot::default()));
        let shared = Arc::clone(&latest);
        std::thread::Builder::new()
            .name("daozai-downloads".into())
            .spawn(move || {
                let mut scanner = Scanner::default();
                let dirs = default_download_dirs();
                let dbs = discover_chromium_histories();
                let mut prev = Snapshot::default();
                loop {
                    let snap = scanner.poll(&dirs, &dbs, Instant::now());
                    if snap != prev {
                        if let Ok(mut guard) = shared.lock() {
                            *guard = snap.clone();
                        }
                        prev = snap;
                        ctx.request_repaint();
                    }
                    let sleep_ms = if prev.active.is_some() { 450 } else { 900 };
                    std::thread::sleep(Duration::from_millis(sleep_ms));
                }
            })
            .ok();
        Self { latest }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.latest
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

fn default_download_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
        if let Ok(raw) = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) } {
            if let Ok(s) = unsafe { raw.to_string() } {
                let p = PathBuf::from(s);
                if p.is_dir() {
                    dirs.push(p);
                }
            }
            unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(raw.0 as _)); }
        }
    }
    if dirs.is_empty() {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let p = PathBuf::from(home).join("Downloads");
            if p.is_dir() {
                dirs.push(p);
            }
        }
    }
    dirs
}

fn discover_chromium_histories() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return out;
    };
    let root = PathBuf::from(local);
    let user_data_roots = [
        root.join("Microsoft/Edge/User Data"),
        root.join("Google/Chrome/User Data"),
        root.join("BraveSoftware/Brave-Browser/User Data"),
        root.join("Vivaldi/User Data"),
        root.join("Chromium/User Data"),
    ];
    let profiles = ["Default", "Profile 1", "Profile 2", "Profile 3"];
    for ud in user_data_roots {
        if !ud.is_dir() {
            continue;
        }
        for prof in profiles {
            let h = ud.join(prof).join("History");
            if h.is_file() {
                out.push(h);
            }
        }
    }
    out
}

#[cfg(windows)]
fn read_chromium_in_progress(history_path: &Path) -> Vec<BrowserRow> {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::ptr;

    type RowCb = unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int;
    #[link(name = "winsqlite3")]
    extern "C" {
        fn sqlite3_open_v2(name: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
        fn sqlite3_exec(db: *mut c_void, sql: *const c_char, cb: Option<RowCb>, data: *mut c_void, err: *mut *mut c_char) -> c_int;
        fn sqlite3_close(db: *mut c_void) -> c_int;
    }

    // 复制只读快照，避免与浏览器写锁冲突
    let tmp = std::env::temp_dir().join(format!("daozai-dl-snap-{}.db", std::process::id()));
    if std::fs::copy(history_path, &tmp).is_err() {
        return Vec::new();
    }
    let Some(cname) = CString::new(tmp.to_string_lossy().as_bytes()).ok() else {
        let _ = std::fs::remove_file(&tmp);
        return Vec::new();
    };
    let sql = CString::new(
        "SELECT target_path, current_path, received_bytes, total_bytes \
         FROM downloads WHERE state = 0 ORDER BY start_time DESC LIMIT 4",
    )
    .unwrap();

    unsafe extern "C" fn collect(
        data: *mut c_void,
        count: c_int,
        values: *mut *mut c_char,
        _: *mut *mut c_char,
    ) -> c_int {
        if count >= 4 && !values.is_null() {
            let s = |idx: isize| -> String {
                let p = *values.offset(idx);
                if p.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            let target = s(0);
            let current = s(1);
            let received = s(2).parse::<u64>().unwrap_or(0);
            let total = s(3).parse::<u64>().unwrap_or(0);
            if !current.is_empty() {
                let rows = &mut *data.cast::<Vec<BrowserRow>>();
                rows.push(BrowserRow {
                    target_path: PathBuf::from(if target.is_empty() { &current } else { &target }),
                    current_path: PathBuf::from(current),
                    received,
                    total,
                });
            }
        }
        0
    }

    let mut rows = Vec::<BrowserRow>::new();
    let mut db = ptr::null_mut();
    unsafe {
        if sqlite3_open_v2(cname.as_ptr(), &mut db, 1, ptr::null()) == 0 {
            let _ = sqlite3_exec(
                db,
                sql.as_ptr(),
                Some(collect),
                (&mut rows as *mut Vec<BrowserRow>).cast(),
                ptr::null_mut(),
            );
        }
        if !db.is_null() {
            sqlite3_close(db);
        }
    }
    let _ = std::fs::remove_file(&tmp);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_temp_download_recognizes_common_extensions() {
        let (name, target) = parse_temp_download(Path::new("C:/Downloads/installer.exe.crdownload")).unwrap();
        assert_eq!(name, "installer.exe");
        assert_eq!(target, PathBuf::from("C:/Downloads/installer.exe"));

        let (name2, _) = parse_temp_download(Path::new("C:/Downloads/archive.zip.part")).unwrap();
        assert_eq!(name2, "archive.zip");

        assert!(parse_temp_download(Path::new("C:/Downloads/normal.pdf")).is_none());
        assert!(parse_temp_download(Path::new("C:/Downloads/.hidden.tmp")).is_none());
    }

    #[test]
    fn scanner_tracks_temp_download_and_emits_completion() {
        let dir = std::env::temp_dir().join(format!("daozai-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let temp = dir.join("model.bin.crdownload");
        let final_path = dir.join("model.bin");
        std::fs::write(&temp, vec![0u8; 4096]).unwrap();

        let mut scanner = Scanner::default();
        let t0 = Instant::now();
        let s1 = scanner.poll(&[dir.clone()], &[], t0);
        let active = s1.active.expect("should detect active .crdownload");
        assert_eq!(active.name, "model.bin");
        assert_eq!(active.received, 4096);
        assert!(s1.completed.is_none());

        // 模拟下载完成：临时文件改名为正式文件
        std::fs::rename(&temp, &final_path).unwrap();
        let s2 = scanner.poll(&[dir.clone()], &[], t0 + Duration::from_secs(1));
        assert!(s2.active.is_none());
        let done = s2.completed.expect("should emit completion");
        assert_eq!(done.name, "model.bin");
        assert_eq!(done.path, final_path);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_speed_human_readable() {
        assert_eq!(format_speed(0.0), "");
        assert_eq!(format_speed(512_000.0), "500 KB/s");
        assert_eq!(format_speed(12.5 * 1_048_576.0), "12.5 MB/s");
    }
}
