//! Linux 更新共享状态 API；Linux 下载和安装尚未实现。
use gesture_core::update::ReleaseAsset;
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpToDate {
        current: String,
        latest: String,
    },
    UpdateAvailable {
        current: String,
        latest: String,
        notes: String,
        assets: Vec<ReleaseAsset>,
    },
    NotPublished,
    Timeout,
    Offline {
        detail: String,
    },
    HttpError {
        status: u16,
    },
    Invalid {
        reason: String,
    },
    Skipped {
        reason: String,
    },
}
impl UpdateStatus {
    pub fn is_update_available(&self) -> bool {
        matches!(self, Self::UpdateAvailable { .. })
    }
    pub fn summary(&self) -> String {
        match self {
            Self::UpToDate { latest, .. } => format!("已是最新正式版 v{latest}"),
            Self::UpdateAvailable { latest, .. } => format!("发现新版本 v{latest}"),
            Self::NotPublished => "未找到公开 Release".into(),
            Self::Timeout => "检查更新超时".into(),
            Self::Offline { detail } => format!("检查更新失败：{detail}"),
            Self::HttpError { status } => format!("检查更新失败（HTTP {status}）"),
            Self::Invalid { reason } => format!("更新信息无效：{reason}"),
            Self::Skipped { reason } => reason.clone(),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    Installed,
    Portable,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadPlan {
    pub version: String,
    pub asset_name: String,
    pub asset_size: u64,
    pub asset_url: String,
    pub sums_url: String,
    pub kind: InstallKind,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedUpdate {
    pub version: String,
    pub kind: InstallKind,
    pub path: PathBuf,
    pub sha256: String,
    pub staging: Option<PathBuf>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipLayout {
    pub prefix: Option<String>,
}
pub fn releases_page_url() -> &'static str {
    "https://github.com/strokeflow/strokeflow/releases"
}
pub fn open_releases_page() -> Result<(), String> {
    std::process::Command::new("xdg-open")
        .arg(releases_page_url())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开发布页失败（{e}）"))
}
pub fn check_latest_release(current: &str) -> UpdateStatus {
    UpdateStatus::Skipped {
        reason: format!("Linux 尚未实现在线更新检查（当前版本 {current}）"),
    }
}
pub fn detect_install_kind(_exe_dir: &Path) -> InstallKind {
    InstallKind::Portable
}
pub fn host_arch() -> Result<&'static str, String> {
    match std::env::consts::ARCH {
        "x86_64" | "aarch64" | "arm" => Ok(std::env::consts::ARCH),
        arch => Err(format!("Linux 更新尚不支持架构 {arch}")),
    }
}
pub fn plan_download_for(
    _version: &str,
    _assets: &[ReleaseAsset],
    _arch: &str,
    _kind: InstallKind,
) -> Result<DownloadPlan, String> {
    Err("Linux 尚未实现更新下载计划".into())
}
pub fn download_update(
    _version: &str,
    _assets: &[ReleaseAsset],
    _kind: InstallKind,
    _arch: &str,
    _progress: &dyn Fn(u64),
) -> Result<PreparedUpdate, String> {
    Err("Linux 尚未实现更新下载".into())
}
pub fn run_installer(_path: &Path, _sha256: &str) -> Result<(), String> {
    Err("Linux 尚未实现更新安装".into())
}
pub fn launch_portable_install(
    _exe: &Path,
    _version: &str,
    _path: &Path,
    _sha256: &str,
    _wait_pids: &[u32],
) -> Result<(), String> {
    Err("Linux 尚未实现便携版更新安装".into())
}
