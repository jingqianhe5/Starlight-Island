//! 通过已连接的官方 CLI 获取额度，复用岛仔的 AI 额度面板。
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod cli;
#[cfg(any(windows, test))]
mod parse;

pub(crate) const INSTALL_URL: &str = "https://antigravity.google/docs/getting-started?tab=cli";
pub(crate) const CLI_MISSING: &str = "请先安装 Antigravity CLI";
pub(crate) const CLI_OLD: &str = "请更新 Antigravity CLI 后再连接";
pub(crate) const CLI_UNTRUSTED: &str = "无法验证 Antigravity CLI 的 Google 签名，请从官网重新安装";
pub(crate) const LOGIN_REQUIRED: &str = "请在 Antigravity CLI 中登录";
pub(crate) const SLASH_DISABLED: &str = "请在 Antigravity CLI 启用斜杠命令后刷新";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    Workspace,
    WorkspaceDenied,
    Enterprise,
    Cloud,
    ApiKey,
}

impl Mode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace 暂无可读取额度",
            Self::WorkspaceDenied => "组织未开放访问",
            Self::Enterprise => "企业共享额度",
            Self::Cloud => "Google Cloud 按量计费",
            Self::ApiKey => "API Key 模式",
        }
    }

    pub(crate) fn url(self) -> Option<&'static str> {
        match self {
            Self::Workspace | Self::WorkspaceDenied => {
                Some("https://antigravity.google/docs/workspace")
            }
            Self::Enterprise => Some("https://console.cloud.google.com/gemini-enterprise"),
            Self::Cloud => Some("https://console.cloud.google.com/billing"),
            Self::ApiKey => Some("https://aistudio.google.com/usage"),
        }
    }
}

#[cfg(windows)]
fn lock_official_cli(exe: &Path) -> Option<std::fs::File> {
    crate::messenger::trust::lock_signed_executable(exe, |publisher| {
        publisher.eq_ignore_ascii_case("Google LLC")
    })
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct UnavailableWindow {
    pub label: String,
    pub reset: Option<i64>,
    pub disabled: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Details {
    pub credits: Option<f64>,
    #[serde(default)]
    pub credits_at: Option<i64>,
    pub unavailable: Vec<UnavailableWindow>,
    pub mode: Option<Mode>,
}

#[cfg(windows)]
enum Failure {
    Message(String),
    Login,
    UnsupportedMode(Mode),
    Temporary(String),
}

pub(super) fn discover() -> Option<PathBuf> {
    #[cfg(windows)]
    return cli::discover();
    #[cfg(not(windows))]
    None
}

const OAUTH_PROBE_URL: &str = "https://oauth2.googleapis.com/";
const NETWORK_UNAVAILABLE: &str = "无法连接 Google 登录服务，请检查网络或代理";
const PAUSE_COOLDOWN_SECS: u64 = 86_400 * 30;
const NETWORK_COOLDOWN_SECS: u64 = 1_800;

fn oauth_reachable(agent: &ureq::Agent, url: &str) -> bool {
    !matches!(
        agent
            .get(url)
            .timeout(std::time::Duration::from_secs(3))
            .call(),
        Err(ureq::Error::Transport(_))
    )
}

pub(super) fn fetch(source: &Path) -> Result<super::Snapshot, (String, u64)> {
    #[cfg(windows)]
    {
        let exe = discover().ok_or((CLI_MISSING.into(), 0))?;
        if source != exe {
            return Err(("Antigravity CLI 位置已变化，请重新连接".into(), 0));
        }
        let exe = exe.canonicalize().map_err(|_| (CLI_MISSING.into(), 0))?;
        let _verified_file = lock_official_cli(&exe).ok_or((CLI_UNTRUSTED.into(), 0))?;
        let probe = super::http_agent_with_connect_timeout(std::time::Duration::from_secs(3));
        fetch_with_runner(&probe, OAUTH_PROBE_URL, |credits| cli::report(&exe, credits))
    }
    #[cfg(not(windows))]
    {
        let _ = source;
        Err((CLI_MISSING.into(), 0))
    }
}

#[cfg(any(windows, test))]
fn fetch_with_runner(
    probe_agent: &ureq::Agent,
    probe_url: &str,
    mut run_report: impl FnMut(bool) -> Result<serde_json::Value, Failure>,
) -> Result<super::Snapshot, (String, u64)> {
    // 断网或无法连通 Google OAuth 时绝不拉起 agy.exe，避免后台自动弹出浏览器登录页。
    if !oauth_reachable(probe_agent, probe_url) {
        return Err((NETWORK_UNAVAILABLE.into(), NETWORK_COOLDOWN_SECS));
    }
    let mut snapshot = super::Snapshot {
        plan: "当前 CLI 账号".into(),
        ..Default::default()
    };
    let usage_report = run_report(false);
    snapshot.at = chrono::Utc::now().timestamp();
    let details = match usage_report {
        Ok(json) => {
            let usage = parse::usage(&json).map_err(|error| (error, 300))?;
            snapshot.windows = usage.windows;
            // 两个报告都不含账号 ID，单独记录积分的查询时间，不将其视为同一时刻的读数。
            let credits = match run_report(true) {
                Ok(json) => parse::credits(&json),
                Err(Failure::Login | Failure::UnsupportedMode(_)) => {
                    return Err(("CLI 登录状态已变化，请确认当前账号后刷新".into(), PAUSE_COOLDOWN_SECS))
                }
                Err(_) => None,
            };
            Details {
                credits,
                credits_at: credits.map(|_| chrono::Utc::now().timestamp()),
                unavailable: usage.unavailable,
                mode: None,
            }
        }
        Err(Failure::UnsupportedMode(mode)) => Details {
            mode: Some(mode),
            ..Default::default()
        },
        Err(Failure::Login) => return Err((LOGIN_REQUIRED.into(), PAUSE_COOLDOWN_SECS)),
        Err(Failure::Message(error)) => return Err((error, 0)),
        Err(Failure::Temporary(error)) => {
            let cooldown = if error == cli::TIMEOUT { PAUSE_COOLDOWN_SECS } else { 300 };
            return Err((error, cooldown));
        }
    };
    snapshot.antigravity = Some(details);
    Ok(snapshot)
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn offline_oauth_probe_stops_before_launching_cli() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let agent = crate::quota::http_agent_with_connect_timeout(std::time::Duration::from_millis(300));
        let url = format!("http://{addr}/");
        let err = fetch_with_runner(&agent, &url, |_| panic!("断网/不可达时不能启动 CLI 触发浏览器登录")).unwrap_err();
        assert_eq!(err.0, NETWORK_UNAVAILABLE);
        assert!(err.1 >= 300, "不可达退避时间必须长于自动刷新周期：{}", err.1);
    }

    #[test]
    fn cli_login_or_timeout_pauses_background_retries() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let _handle = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = server.accept() {
                    use std::io::Write;
                    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n");
                }
            }
        });
        let agent = crate::quota::http_agent_with_connect_timeout(std::time::Duration::from_millis(500));
        let url = format!("http://{addr}/");
        let login_err = fetch_with_runner(&agent, &url, |_| Err(Failure::Login)).unwrap_err();
        assert!(login_err.1 >= 86_400, "需要登录时应暂停后台自动重试，避免反复弹浏览器：{}", login_err.1);
        let timeout_err = fetch_with_runner(&agent, &url, |_| Err(Failure::Temporary(cli::TIMEOUT.into()))).unwrap_err();
        assert!(timeout_err.1 >= 86_400, "CLI 超时多为等待交互式 OAuth，必须暂停后台自动重试：{}", timeout_err.1);
    }
}
