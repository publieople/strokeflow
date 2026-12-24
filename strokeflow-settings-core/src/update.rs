//! GitHub 正式 Release 检查、更新下载、SHA-256 校验与安装流程。
//! 只读公开仓库；隔离测试不联网。下载地址只按仓库发布约定拼出，重定向只允许 GitHub 官方主机。

use std::ffi::c_void;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use gesture_core::update::{
    compare_versions, evaluate, parse_latest_release, release_asset_name, release_download_url,
    select_asset, AssetKind as CoreAssetKind, ReleaseAsset, UpdateVerdict, CHECKSUMS_ASSET,
    LATEST_RELEASE_API_PATH, RELEASES_PAGE_URL,
};
use sha2::{Digest, Sha256};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0,
};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, ERROR_WINHTTP_CANNOT_CONNECT, ERROR_WINHTTP_CONNECTION_ERROR,
    ERROR_WINHTTP_NAME_NOT_RESOLVED, ERROR_WINHTTP_SECURE_FAILURE, ERROR_WINHTTP_TIMEOUT,
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_SUMS_BYTES: u64 = 64 * 1024;
const MAX_UPDATE_ASSET_BYTES: u64 = 100 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const RESOLVE_TIMEOUT_MS: i32 = 4_000;
const CONNECT_TIMEOUT_MS: i32 = 4_000;
const SEND_TIMEOUT_MS: i32 = 5_000;
const RECEIVE_TIMEOUT_MS: i32 = 30_000;
const ALLOWED_DOWNLOAD_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// 便携包固定包含的四个文件；更新只读取并替换这四个，不碰配置目录。
pub const PORTABLE_FILES: [&str; 4] = [
    "strokeflow.exe",
    "strokeflow-gpui.exe",
    "USAGE.md",
    "LICENSE",
];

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
        matches!(self, UpdateStatus::UpdateAvailable { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            UpdateStatus::UpToDate { current, latest } => {
                format!("已是最新正式版 v{latest}（当前 v{current}）")
            }
            UpdateStatus::UpdateAvailable {
                current, latest, ..
            } => {
                format!("发现新版本 v{latest}（当前 v{current}）")
            }
            UpdateStatus::NotPublished => {
                "未找到公开仓库或正式 Release（可能尚未发布）".to_string()
            }
            UpdateStatus::Timeout => "检查更新超时，请检查网络后重试".to_string(),
            UpdateStatus::Offline { detail } => format!("无法连接 GitHub：{detail}"),
            UpdateStatus::HttpError { status: 403 } => {
                "GitHub 拒绝了请求（HTTP 403，可能触发访问限流）".to_string()
            }
            UpdateStatus::HttpError { status: 429 } => {
                "GitHub 限流（HTTP 429），请稍后再试".to_string()
            }
            UpdateStatus::HttpError { status } => {
                format!("GitHub 返回 HTTP {status}，暂时无法检查更新")
            }
            UpdateStatus::Invalid { reason } => format!("发布信息无法识别：{reason}"),
            UpdateStatus::Skipped { reason } => format!("未检查更新：{reason}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    /// Inno Setup 安装版：目录里有 unins000.exe，下载后启动安装程序。
    Installed,
    /// 便携版：下载 zip，退出后替换当前目录的四个文件并重启。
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
    /// SHA256SUMS 中记录的整包校验值；点击安装时再校验一次。
    pub sha256: String,
    pub staging: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipLayout {
    pub prefix: Option<String>,
}

pub fn releases_page_url() -> &'static str {
    RELEASES_PAGE_URL
}

/// 打开官方发布页（默认浏览器）；不下载或执行任何文件。
pub fn open_releases_page() -> Result<(), String> {
    let verb = wide("open");
    let url = wide(RELEASES_PAGE_URL);
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        Err(format!(
            "无法打开浏览器（ShellExecute 返回 {}）",
            result.0 as isize
        ))
    } else {
        Ok(())
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn header_units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn last_error_code() -> u32 {
    unsafe { GetLastError().0 }
}

fn error_code(error: windows::core::Error) -> u32 {
    error.code().0 as u32 & 0xFFFF
}

fn classify_error(code: u32) -> UpdateStatus {
    match code {
        ERROR_WINHTTP_TIMEOUT => UpdateStatus::Timeout,
        ERROR_WINHTTP_NAME_NOT_RESOLVED => UpdateStatus::Offline {
            detail: "无法解析 api.github.com（可能离线）".into(),
        },
        ERROR_WINHTTP_CANNOT_CONNECT => UpdateStatus::Offline {
            detail: "无法连接到 GitHub 服务器".into(),
        },
        ERROR_WINHTTP_CONNECTION_ERROR => UpdateStatus::Offline {
            detail: "连接中断或被重置".into(),
        },
        ERROR_WINHTTP_SECURE_FAILURE => UpdateStatus::Offline {
            detail: "安全连接失败（证书或 TLS）".into(),
        },
        other => UpdateStatus::Offline {
            detail: format!("网络请求失败（WinHTTP {other}）"),
        },
    }
}

fn classify_transport_error(code: u32) -> String {
    match code {
        ERROR_WINHTTP_TIMEOUT => "下载超时，请检查网络后重试".to_string(),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => "无法解析 GitHub 域名（可能离线）".to_string(),
        ERROR_WINHTTP_CANNOT_CONNECT => "无法连接到 GitHub 服务器".to_string(),
        ERROR_WINHTTP_CONNECTION_ERROR => "连接中断或被重置".to_string(),
        ERROR_WINHTTP_SECURE_FAILURE => "安全连接失败（证书或 TLS）".to_string(),
        other => format!("网络请求失败（WinHTTP {other}）"),
    }
}

fn disable_redirects(request: *mut c_void) -> Result<(), windows::core::Error> {
    let never: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    let bytes = unsafe {
        std::slice::from_raw_parts(
            &never as *const u32 as *const u8,
            std::mem::size_of::<u32>(),
        )
    };
    unsafe {
        WinHttpSetOption(
            Some(request as *const c_void),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(bytes),
        )
    }
}

fn fetch_latest_json() -> Result<(u16, String), UpdateStatus> {
    unsafe {
        let agent = wide(concat!("strokeflow/", env!("CARGO_PKG_VERSION")));
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err(classify_error(last_error_code()));
        }
        let session = Handle(session);
        WinHttpSetTimeouts(
            session.0,
            RESOLVE_TIMEOUT_MS,
            CONNECT_TIMEOUT_MS,
            SEND_TIMEOUT_MS,
            RECEIVE_TIMEOUT_MS,
        )
        .map_err(|error| classify_error(error_code(error)))?;
        let host = wide("api.github.com");
        let connect = WinHttpConnect(
            session.0,
            PCWSTR(host.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        );
        if connect.is_null() {
            return Err(classify_error(last_error_code()));
        }
        let connect = Handle(connect);
        let verb = wide("GET");
        let path = wide(LATEST_RELEASE_API_PATH);
        let request = WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            return Err(classify_error(last_error_code()));
        }
        let request = Handle(request);
        disable_redirects(request.0).map_err(|error| classify_error(error_code(error)))?;
        let headers = header_units(
            "Accept: application/vnd.github+json\r\nUser-Agent: strokeflow\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
        );
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)
            .map_err(|error| classify_error(error_code(error)))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|error| classify_error(error_code(error)))?;
        let mut status = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|error| classify_error(error_code(error)))?;
        let mut body = Vec::new();
        loop {
            let mut buffer = [0u8; 8192];
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
                &mut read,
            )
            .map_err(|error| classify_error(error_code(error)))?;
            if read == 0 {
                break;
            }
            if body.len() + read as usize > MAX_BODY_BYTES {
                return Err(UpdateStatus::Invalid {
                    reason: "发布响应过大".into(),
                });
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
        let body = String::from_utf8(body).map_err(|_| UpdateStatus::Invalid {
            reason: "发布响应不是有效文本".into(),
        })?;
        Ok((status as u16, body))
    }
}

struct Exchange {
    _session: Handle,
    _connect: Handle,
    request: Handle,
    status: u16,
}

fn open_get_exchange(host: &str, path: &str) -> Result<Exchange, String> {
    unsafe {
        let agent = wide(concat!("strokeflow/", env!("CARGO_PKG_VERSION")));
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err(classify_transport_error(last_error_code()));
        }
        let session = Handle(session);
        WinHttpSetTimeouts(
            session.0,
            RESOLVE_TIMEOUT_MS,
            CONNECT_TIMEOUT_MS,
            SEND_TIMEOUT_MS,
            RECEIVE_TIMEOUT_MS,
        )
        .map_err(|error| classify_transport_error(error_code(error)))?;
        let host_w = wide(host);
        let connect = WinHttpConnect(
            session.0,
            PCWSTR(host_w.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        );
        if connect.is_null() {
            return Err(classify_transport_error(last_error_code()));
        }
        let connect = Handle(connect);
        let verb = wide("GET");
        let path_w = wide(path);
        let request = WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            return Err(classify_transport_error(last_error_code()));
        }
        let request = Handle(request);
        disable_redirects(request.0)
            .map_err(|error| classify_transport_error(error_code(error)))?;
        let headers =
            header_units("Accept: application/octet-stream\r\nUser-Agent: strokeflow\r\n");
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)
            .map_err(|error| classify_transport_error(error_code(error)))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|error| classify_transport_error(error_code(error)))?;
        let mut status = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|error| classify_transport_error(error_code(error)))?;
        Ok(Exchange {
            _session: session,
            _connect: connect,
            request,
            status: status as u16,
        })
    }
}

fn query_location(exchange: &Exchange) -> Result<String, String> {
    let mut buffer = [0u16; 4096];
    let mut len = (buffer.len() * 2) as u32;
    unsafe {
        WinHttpQueryHeaders(
            exchange.request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(buffer.as_mut_ptr() as *mut c_void),
            &mut len,
            std::ptr::null_mut(),
        )
    }
    .map_err(|error| format!("读取重定向地址失败（WinHTTP {}）", error_code(error)))?;
    let units = (len as usize / 2).min(buffer.len());
    let location = String::from_utf16_lossy(&buffer[..units]);
    let location = location.trim_matches('\0').trim().to_string();
    if location.is_empty() {
        return Err("下载重定向缺少 Location".to_string());
    }
    Ok(location)
}

fn parse_allowed_https_url(url: &str) -> Result<(String, String), String> {
    if url.is_empty()
        || url.len() > 4096
        || url.chars().any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err("下载地址不合法".to_string());
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "只允许 HTTPS 下载地址".to_string())?;
    let split_at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..split_at];
    if host.is_empty() || host.contains('@') || host.contains(':') {
        return Err("下载地址主机不合法".to_string());
    }
    let host = host.to_ascii_lowercase();
    if !ALLOWED_DOWNLOAD_HOSTS.contains(&host.as_str()) {
        return Err(format!("拒绝从非 GitHub 主机下载：{host}"));
    }
    let mut path = &rest[split_at..];
    if let Some((before, _)) = path.split_once('#') {
        path = before;
    }
    let path = if path.is_empty() {
        "/".to_string()
    } else if path.starts_with('?') {
        format!("/{path}")
    } else {
        path.to_string()
    };
    Ok((host, path))
}

fn resolve_redirect(current_host: &str, location: &str) -> Result<String, String> {
    if location.starts_with("//") {
        Err("下载重定向地址不合法".to_string())
    } else if location.starts_with('/') {
        Ok(format!("https://{current_host}{location}"))
    } else if location.starts_with("https://") {
        Ok(location.to_string())
    } else {
        Err("下载重定向地址不合法".to_string())
    }
}

fn classify_http_status(status: u16) -> String {
    match status {
        403 => "GitHub 拒绝了下载请求（HTTP 403，可能触发访问限流）".to_string(),
        404 | 410 => "发布资产不存在（HTTP 404），可能该版本尚未上传完整".to_string(),
        429 => "GitHub 限流（HTTP 429），请稍后再试".to_string(),
        other => format!("下载失败（HTTP {other}）"),
    }
}

fn http_get_follow(
    initial_url: &str,
    max_bytes: u64,
    on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    let mut url = initial_url.to_string();
    for hop in 0..=MAX_REDIRECTS {
        let (host, path) = parse_allowed_https_url(&url)?;
        let exchange = open_get_exchange(&host, &path)?;
        if matches!(exchange.status, 301 | 302 | 303 | 307 | 308) {
            let location = query_location(&exchange)?;
            drop(exchange);
            if hop == MAX_REDIRECTS {
                return Err("下载重定向次数过多".to_string());
            }
            url = resolve_redirect(&host, &location)?;
            continue;
        }
        if exchange.status != 200 {
            return Err(classify_http_status(exchange.status));
        }
        let mut total = 0u64;
        loop {
            let mut buffer = [0u8; 16 * 1024];
            let mut read = 0u32;
            unsafe {
                WinHttpReadData(
                    exchange.request.0,
                    buffer.as_mut_ptr() as *mut c_void,
                    buffer.len() as u32,
                    &mut read,
                )
            }
            .map_err(|error| classify_transport_error(error_code(error)))?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > max_bytes {
                return Err(format!("下载内容超过允许大小（{} 字节）", max_bytes));
            }
            on_chunk(&buffer[..read as usize])?;
        }
        return Ok(total);
    }
    Err("下载重定向次数过多".to_string())
}

fn fetch_bytes(url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    {
        let mut push = |chunk: &[u8]| {
            data.extend_from_slice(chunk);
            Ok(())
        };
        http_get_follow(url, max_bytes, &mut push)?;
    }
    Ok(data)
}

fn download_to_file(
    url: &str,
    part: &Path,
    max_bytes: u64,
    progress: &dyn Fn(u64),
) -> Result<u64, String> {
    let mut file =
        fs::File::create(part).map_err(|error| format!("创建下载文件失败（{error}）"))?;
    let mut total = 0u64;
    let result = {
        let mut write_chunk = |chunk: &[u8]| {
            file.write_all(chunk)
                .map_err(|error| format!("写入下载文件失败（{error}）"))?;
            total += chunk.len() as u64;
            progress(total);
            Ok(())
        };
        http_get_follow(url, max_bytes, &mut write_chunk)
    };
    match result {
        Ok(bytes) => {
            let _ = file.flush();
            Ok(bytes)
        }
        Err(error) => {
            drop(file);
            let _ = fs::remove_file(part);
            Err(error)
        }
    }
}

/// 把 HTTP 状态与响应体解释成界面可直接展示的状态（纯逻辑，便于模拟响应测试）。
pub fn interpret_http(status: u16, body: &str, current: &str) -> UpdateStatus {
    match status {
        200 => match parse_latest_release(body) {
            Ok(release) => match evaluate(current, &release) {
                Ok(UpdateVerdict::UpdateAvailable { current, latest }) => {
                    UpdateStatus::UpdateAvailable {
                        current,
                        latest,
                        notes: release.notes,
                        assets: release.assets,
                    }
                }
                Ok(UpdateVerdict::UpToDate { current, latest }) => {
                    UpdateStatus::UpToDate { current, latest }
                }
                Err(reason) => UpdateStatus::Invalid { reason },
            },
            Err(reason) => UpdateStatus::Invalid { reason },
        },
        404 | 410 | 451 => UpdateStatus::NotPublished,
        other => UpdateStatus::HttpError { status: other },
    }
}

fn simulated_response(spec: &str, current: &str) -> UpdateStatus {
    match spec.trim() {
        "uptodate" => {
            let cur = current.trim_start_matches(['v', 'V']).to_string();
            UpdateStatus::UpToDate {
                current: cur.clone(),
                latest: cur,
            }
        }
        "notfound" => UpdateStatus::NotPublished,
        "timeout" => UpdateStatus::Timeout,
        "offline" => UpdateStatus::Offline {
            detail: "模拟网络不可用".into(),
        },
        "invalid" => UpdateStatus::Invalid {
            reason: "模拟响应无法识别".into(),
        },
        value if value.starts_with("update:") => {
            let latest = value["update:".len()..].trim();
            match compare_versions(latest, current) {
                Ok(order) => {
                    let cur = current.trim_start_matches(['v', 'V']).to_string();
                    let latest = latest.trim_start_matches(['v', 'V']).to_string();
                    if order == std::cmp::Ordering::Greater {
                        UpdateStatus::UpdateAvailable {
                            current: cur,
                            latest,
                            notes: String::new(),
                            assets: Vec::new(),
                        }
                    } else {
                        UpdateStatus::UpToDate {
                            current: cur,
                            latest,
                        }
                    }
                }
                Err(reason) => UpdateStatus::Invalid { reason },
            }
        }
        value if value.starts_with("http:") => {
            let status = value["http:".len()..].trim().parse::<u16>().unwrap_or(0);
            UpdateStatus::HttpError { status }
        }
        other => UpdateStatus::Invalid {
            reason: format!("未知模拟响应：{other}"),
        },
    }
}

/// 检查公开仓库最新正式 Release。隔离测试只使用模拟响应，绝不联网。
pub fn check_latest_release(current: &str) -> UpdateStatus {
    if std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some() {
        if let Ok(spec) = std::env::var("STROKEFLOW_TEST_UPDATE_RESPONSE") {
            return simulated_response(&spec, current);
        }
        return UpdateStatus::Skipped {
            reason: "隔离测试模式不联网".into(),
        };
    }
    match fetch_latest_json() {
        Ok((status, body)) => interpret_http(status, &body, current),
        Err(status) => status,
    }
}

pub fn host_arch() -> Result<&'static str, String> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("x64"),
        "aarch64" => Ok("arm64"),
        other => Err(format!("暂不支持当前架构的自动更新：{other}")),
    }
}

pub fn detect_install_kind(exe_dir: &Path) -> InstallKind {
    if exe_dir.join("unins000.exe").is_file() {
        InstallKind::Installed
    } else {
        InstallKind::Portable
    }
}

pub fn plan_download_for(
    version: &str,
    assets: &[ReleaseAsset],
    arch: &str,
    kind: InstallKind,
) -> Result<DownloadPlan, String> {
    let core_kind = match kind {
        InstallKind::Installed => CoreAssetKind::Installer,
        InstallKind::Portable => CoreAssetKind::Portable,
    };
    let asset_name = release_asset_name(version, core_kind, arch)?;
    let asset = select_asset(assets, &asset_name)?;
    if asset.size > MAX_UPDATE_ASSET_BYTES {
        return Err(format!(
            "更新包过大（{} MB），请前往发布页手动下载",
            asset.size / (1024 * 1024)
        ));
    }
    select_asset(assets, CHECKSUMS_ASSET)?;
    let asset_url = release_download_url(version, &asset_name)?;
    let sums_url = release_download_url(version, CHECKSUMS_ASSET)?;
    Ok(DownloadPlan {
        version: version.trim_start_matches(['v', 'V']).to_string(),
        asset_name,
        asset_size: asset.size,
        asset_url,
        sums_url,
        kind,
    })
}

pub fn parse_sha256sums(text: &str, asset_name: &str) -> Result<String, String> {
    let mut found: Option<String> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() != 2 {
            return Err("SHA256SUMS 格式无法识别".to_string());
        }
        let hash = fields[0];
        if hash.len() != 64 || !hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err("SHA256SUMS 里的校验值不是 64 位十六进制".to_string());
        }
        let name = fields[1].strip_prefix('*').unwrap_or(fields[1]);
        if name == asset_name {
            if found.is_some() {
                return Err(format!("SHA256SUMS 里 {asset_name} 出现多次"));
            }
            found = Some(hash.to_ascii_lowercase());
        }
    }
    found.ok_or_else(|| format!("SHA256SUMS 里找不到 {asset_name}"))
}

pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|error| format!("读取文件失败（{error}）：{}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("读取文件失败（{error}）"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

/// 校验下载的临时文件，通过后放到最终路径；校验失败删除临时文件且不覆盖目标。
pub fn verify_and_place(part: &Path, expected_hex: &str, final_path: &Path) -> Result<(), String> {
    let actual = match sha256_file_hex(part) {
        Ok(actual) => actual,
        Err(error) => {
            let _ = fs::remove_file(part);
            return Err(error);
        }
    };
    if !actual.eq_ignore_ascii_case(expected_hex) {
        let _ = fs::remove_file(part);
        return Err(format!(
            "SHA-256 校验失败（期望 {expected_hex}，实际 {actual}），已删除下载文件"
        ));
    }
    // Windows 的 rename 会替换已有文件；失败时保留原文件，只清掉临时文件。
    fs::rename(part, final_path).map_err(|error| {
        let _ = fs::remove_file(part);
        format!("保存更新文件失败（{error}）")
    })
}

pub fn updates_root() -> Result<PathBuf, String> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if !local.is_empty() {
            return Ok(PathBuf::from(local).join("strokeflow").join("updates"));
        }
    }
    Err("找不到 LOCALAPPDATA，无法放置更新文件".to_string())
}

pub fn validate_zip_entries(entries: &[String]) -> Result<ZipLayout, String> {
    let mut files: Vec<(Option<String>, String)> = Vec::new();
    for raw in entries {
        let raw = raw.trim_end_matches(['\r', '\n']);
        let entry = raw.strip_prefix("./").unwrap_or(raw);
        if entry.is_empty() {
            continue;
        }
        if entry.ends_with('/') {
            let dir = entry.trim_end_matches('/');
            validate_relative_path(dir)?;
            if dir.contains('/') {
                return Err(format!("更新包包含嵌套目录：{entry}"));
            }
            if !is_safe_component(dir) {
                return Err(format!("更新包目录名不安全：{entry}"));
            }
            continue;
        }
        validate_relative_path(entry)?;
        let parts: Vec<&str> = entry.split('/').collect();
        let (layout_prefix, name) = match parts.as_slice() {
            [name] if PORTABLE_FILES.contains(name) => (None, (*name).to_string()),
            [prefix, name] if PORTABLE_FILES.contains(name) => {
                if !is_safe_component(prefix) {
                    return Err(format!("更新包顶层目录不安全：{prefix}"));
                }
                (Some((*prefix).to_string()), (*name).to_string())
            }
            _ => return Err(format!("更新包包含意外路径：{entry}")),
        };
        if files.iter().any(|(_, existing)| existing == &name) {
            return Err(format!("更新包里有重复文件：{name}"));
        }
        files.push((layout_prefix, name));
    }
    let prefix = files.first().and_then(|(prefix, _)| prefix.clone());
    if files
        .iter()
        .any(|(entry_prefix, _)| entry_prefix != &prefix)
    {
        return Err("更新包目录结构不一致".to_string());
    }
    for expected in PORTABLE_FILES {
        if !files.iter().any(|(_, name)| name == expected) {
            return Err(format!("更新包缺少文件：{expected}"));
        }
    }
    if files.len() != PORTABLE_FILES.len() {
        return Err("更新包包含多余文件".to_string());
    }
    Ok(ZipLayout { prefix })
}

fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path.chars().any(|ch| ch.is_control())
    {
        return Err(format!("更新包路径不安全：{path}"));
    }
    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(format!("更新包路径不安全：{path}"));
        }
    }
    Ok(())
}

fn is_safe_component(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// 解压前限制单个文件与总大小，避免压缩包在校验通过后仍把磁盘写满。
fn validate_zip_sizes(listing: &str) -> Result<(), String> {
    const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
    const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
    let mut total = 0u64;
    let mut files = 0usize;
    for line in listing.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 6 {
            return Err("无法识别更新包文件大小".to_string());
        }
        // bsdtar -tvf：权限、链接数、属主、属组、大小、日期时间、路径。
        let size = fields[4]
            .parse::<u64>()
            .map_err(|_| format!("无法识别更新包文件大小：{line}"))?;
        if size > MAX_FILE_BYTES {
            return Err(format!("更新包内单个文件过大（{size} 字节）"));
        }
        total = total.saturating_add(size);
        if total > MAX_TOTAL_BYTES {
            return Err(format!("更新包解压后过大（{total} 字节）"));
        }
        files += 1;
    }
    if files == 0 {
        return Err("更新包为空".to_string());
    }
    Ok(())
}

pub fn extract_portable_zip(zip: &Path, staging: &Path, raw: &Path) -> Result<(), String> {
    if !zip.is_file() {
        return Err("更新包不存在".to_string());
    }
    let listing = Command::new("tar.exe")
        .arg("-tf")
        .arg(zip)
        .output()
        .map_err(|error| format!("无法运行系统 tar 读取更新包（{error}）"))?;
    if !listing.status.success() {
        return Err(format!(
            "读取更新包失败：{}",
            String::from_utf8_lossy(&listing.stderr).trim()
        ));
    }
    let stdout =
        String::from_utf8(listing.stdout).map_err(|_| "更新包文件列表不是有效文本".to_string())?;
    let entries: Vec<String> = stdout.lines().map(|line| line.trim().to_string()).collect();
    let layout = validate_zip_entries(&entries)?;
    let details = Command::new("tar.exe")
        .arg("-tvf")
        .arg(zip)
        .output()
        .map_err(|error| format!("无法运行系统 tar 读取更新包大小（{error}）"))?;
    if !details.status.success() {
        return Err(format!(
            "读取更新包大小失败：{}",
            String::from_utf8_lossy(&details.stderr).trim()
        ));
    }
    validate_zip_sizes(&String::from_utf8_lossy(&details.stdout))?;
    if raw.exists() {
        fs::remove_dir_all(raw).map_err(|error| format!("清理旧更新缓存失败（{error}）"))?;
    }
    if staging.exists() {
        fs::remove_dir_all(staging).map_err(|error| format!("清理旧更新缓存失败（{error}）"))?;
    }
    fs::create_dir_all(raw).map_err(|error| format!("创建解压目录失败（{error}）"))?;
    fs::create_dir_all(staging).map_err(|error| format!("创建暂存目录失败（{error}）"))?;
    let cleanup = || {
        let _ = fs::remove_dir_all(raw);
        let _ = fs::remove_dir_all(staging);
    };
    let extracted = Command::new("tar.exe")
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(raw)
        .output()
        .map_err(|error| format!("无法运行系统 tar 解压更新包（{error}）"))?;
    if !extracted.status.success() {
        cleanup();
        return Err(format!(
            "解压更新包失败：{}",
            String::from_utf8_lossy(&extracted.stderr).trim()
        ));
    }
    let source_root = match &layout.prefix {
        Some(prefix) => raw.join(prefix),
        None => raw.to_path_buf(),
    };
    for name in PORTABLE_FILES {
        let source = source_root.join(name);
        let meta = match fs::symlink_metadata(&source) {
            Ok(meta) => meta,
            Err(error) => {
                cleanup();
                return Err(format!("更新包里缺少 {name}（{error}）"));
            }
        };
        if !meta.file_type().is_file() || meta.len() == 0 {
            cleanup();
            return Err(format!("更新包里的 {name} 不是有效文件"));
        }
        if let Err(error) = fs::copy(&source, staging.join(name)) {
            cleanup();
            return Err(format!("暂存 {name} 失败（{error}）"));
        }
    }
    let _ = fs::remove_dir_all(raw);
    Ok(())
}

fn replace_file(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    match fs::rename(tmp, dest) {
        Ok(()) => Ok(()),
        Err(first) if dest.exists() => {
            fs::remove_file(dest)?;
            fs::rename(tmp, dest).map_err(|_| first)
        }
        Err(error) => Err(error),
    }
}

fn restore_backups(target: &Path, backup: &Path) -> Result<(), String> {
    let mut failures = Vec::new();
    for name in PORTABLE_FILES {
        let dest = target.join(name);
        let _ = fs::remove_file(&dest);
        let source = backup.join(name);
        if source.is_file() {
            if let Err(error) = fs::copy(&source, &dest) {
                failures.push(format!("{name}（{error}）"));
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("、"))
    }
}

/// 用暂存好的四个文件替换便携目录：先备份旧文件，替换失败时恢复，目录内其他文件不动。
pub fn apply_staged_files(staging: &Path, target: &Path, backup: &Path) -> Result<(), String> {
    if !staging.is_dir() {
        return Err("暂存目录不存在".to_string());
    }
    if !target.is_dir() {
        return Err("安装目录不存在".to_string());
    }
    let mut sources: Vec<(&str, PathBuf)> = Vec::new();
    for name in PORTABLE_FILES {
        let source = staging.join(name);
        let meta = fs::symlink_metadata(&source)
            .map_err(|error| format!("暂存文件缺失 {name}（{error}）"))?;
        if !meta.file_type().is_file() || meta.len() == 0 {
            return Err(format!("暂存文件无效：{name}"));
        }
        let dest = target.join(name);
        if dest.exists()
            && !fs::symlink_metadata(&dest)
                .map_err(|error| format!("无法检查现有文件 {name}（{error}）"))?
                .file_type()
                .is_file()
        {
            return Err(format!("安装目录里的 {name} 不是普通文件，拒绝覆盖"));
        }
        sources.push((name, source));
    }
    if backup.exists() {
        fs::remove_dir_all(backup).map_err(|error| format!("清理旧备份失败（{error}）"))?;
    }
    fs::create_dir_all(backup).map_err(|error| format!("创建备份目录失败（{error}）"))?;
    for (name, _) in &sources {
        let dest = target.join(name);
        if dest.is_file() {
            fs::copy(&dest, backup.join(name))
                .map_err(|error| format!("备份现有文件 {name} 失败（{error}）"))?;
        }
    }
    let mut staged: Vec<(&str, PathBuf)> = Vec::new();
    for (name, source) in &sources {
        let tmp = target.join(format!("{name}.update-tmp"));
        let _ = fs::remove_file(&tmp);
        if let Err(error) = fs::copy(source, &tmp) {
            for (_, created) in &staged {
                let _ = fs::remove_file(created);
            }
            let _ = fs::remove_file(&tmp);
            let _ = fs::remove_dir_all(backup);
            return Err(format!("写入更新文件失败（{name}）：{error}"));
        }
        staged.push((name, tmp));
    }
    for (name, tmp) in &staged {
        if let Err(error) = replace_file(tmp, &target.join(name)) {
            for (_, created) in &staged {
                let _ = fs::remove_file(created);
            }
            let restored = restore_backups(target, backup);
            let _ = fs::remove_dir_all(backup);
            return match restored {
                Ok(()) => Err(format!("替换更新文件失败（{name}）：{error}；已恢复旧文件")),
                Err(restore) => Err(format!(
                    "替换更新文件失败（{name}）：{error}；恢复旧文件也失败：{restore}"
                )),
            };
        }
    }
    let _ = fs::remove_dir_all(backup);
    Ok(())
}

fn wait_pid_exit(pid: u32, deadline: Instant) -> Result<(), String> {
    if pid == 0 {
        return Ok(());
    }
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => handle,
        Err(error) => {
            let code = error.code().0 as u32 & 0xFFFF;
            if code == ERROR_INVALID_PARAMETER.0 {
                return Ok(());
            }
            return Err(format!(
                "无法确认旧进程已退出（PID {pid}，Win32 {code}），未替换文件"
            ));
        }
    };
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .as_millis()
        .min(i32::MAX as u128) as u32;
    let waited = unsafe { WaitForSingleObject(handle, remaining) };
    let _ = unsafe { CloseHandle(handle) };
    if waited == WAIT_OBJECT_0 {
        Ok(())
    } else {
        Err(format!("等待旧进程退出超时（PID {pid}），未替换文件"))
    }
}

fn append_log(log_path: Option<&Path>, message: &str) {
    if let Some(path) = log_path {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{message}");
        }
    }
}

fn canonical_inside_updates(path: &Path) -> Result<PathBuf, String> {
    let root = fs::canonicalize(updates_root()?)
        .map_err(|error| format!("更新缓存目录不可用（{error}）"))?;
    let path = fs::canonicalize(path).map_err(|error| format!("更新文件路径不可用（{error}）"))?;
    if !path.starts_with(&root) {
        return Err("更新文件不在更新缓存目录，拒绝处理".to_string());
    }
    Ok(path)
}

/// 只有更新缓存里由旧程序复制出的助手才能进入隐藏更新模式。
pub fn is_update_helper_exe(path: &Path) -> Result<bool, String> {
    let path = canonical_inside_updates(path)?;
    Ok(path.file_name().and_then(|name| name.to_str()) == Some("apply-update-helper.exe"))
}

fn shell_execute_succeeded(code: isize) -> bool {
    code > 32 && code != 1223 // 1223：用户在 UAC 提示里点了「否」
}

/// 便携版更新助手（隐藏模式）：等旧进程退出后重新校验更新包、解压、替换并启动新版本。
pub fn run_update_helper(args: &[String]) -> Result<(), String> {
    let mut zip: Option<PathBuf> = None;
    let mut sha256: Option<String> = None;
    let mut target: Option<PathBuf> = None;
    let mut log: Option<PathBuf> = None;
    let mut wait_pids: Vec<u32> = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--zip" => zip = Some(PathBuf::from(iter.next().ok_or("缺少 --zip 参数")?)),
            "--sha256" => sha256 = Some(iter.next().ok_or("缺少 --sha256 参数")?.to_string()),
            "--target" => target = Some(PathBuf::from(iter.next().ok_or("缺少 --target 参数")?)),
            "--log" => log = Some(PathBuf::from(iter.next().ok_or("缺少 --log 参数")?)),
            "--wait-pid" => {
                let value = iter.next().ok_or("缺少 --wait-pid 参数")?;
                wait_pids.push(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("--wait-pid 不是数字：{value}"))?,
                );
            }
            other => return Err(format!("未知更新助手参数：{other}")),
        }
    }
    let zip = canonical_inside_updates(&zip.ok_or("缺少 --zip 参数")?)?;
    let sha256 = sha256.ok_or("缺少 --sha256 参数")?;
    if sha256.len() != 64 || !sha256.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("更新包校验值格式无效".to_string());
    }
    let target = target.ok_or("缺少 --target 参数")?;
    let launch = target.join("strokeflow.exe");
    if !target.is_dir() || !launch.is_file() {
        return Err("便携目录或 strokeflow.exe 不存在，未替换文件".to_string());
    }
    let update_dir = zip
        .parent()
        .ok_or_else(|| "更新包没有所在目录".to_string())?
        .to_path_buf();
    let staging = update_dir.join("staging");
    let raw = update_dir.join("raw");
    let backup = update_dir.join("backup");
    append_log(
        log.as_deref(),
        &format!("helper start pid={}", std::process::id()),
    );
    let result = (|| -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        for pid in &wait_pids {
            wait_pid_exit(*pid, deadline)?;
        }
        let actual = sha256_file_hex(&zip)?;
        if !actual.eq_ignore_ascii_case(&sha256) {
            return Err("更新包在安装前未通过 SHA-256 复核，未替换文件".to_string());
        }
        extract_portable_zip(&zip, &staging, &raw)?;
        apply_staged_files(&staging, &target, &backup)?;
        let mut command = Command::new(&launch);
        command.current_dir(&target);
        command
            .spawn()
            .map_err(|error| format!("启动新版本失败：{error}"))?;
        Ok(())
    })();
    match &result {
        Ok(()) => append_log(log.as_deref(), "helper apply ok"),
        Err(error) => {
            append_log(log.as_deref(), &format!("helper apply failed: {error}"));
            if launch.is_file() {
                let _ = Command::new(&launch).current_dir(&target).spawn();
            }
        }
    }
    result
}

pub fn prepare_update_helper(current_exe: &Path, version: &str) -> Result<PathBuf, String> {
    let root = updates_root()?;
    let dir = root.join(format!("v{version}"));
    fs::create_dir_all(&dir).map_err(|error| format!("创建更新目录失败（{error}）"))?;
    let helper = dir.join("apply-update-helper.exe");
    if helper.exists() {
        let _ = fs::remove_file(&helper);
    }
    fs::copy(current_exe, &helper).map_err(|error| format!("准备更新助手失败（{error}）"))?;
    Ok(helper)
}

pub fn launch_portable_install(
    current_exe: &Path,
    version: &str,
    zip: &Path,
    sha256: &str,
    wait_pids: &[u32],
) -> Result<(), String> {
    let target = current_exe
        .parent()
        .ok_or_else(|| "找不到当前程序所在目录".to_string())?
        .to_path_buf();
    if !target.join("strokeflow.exe").is_file() {
        return Err(
            "未找到同目录的 strokeflow.exe，无法自动替换重启；请前往发布页手动下载便携包"
                .to_string(),
        );
    }
    let zip = canonical_inside_updates(zip)?;
    let helper = prepare_update_helper(current_exe, version)?;
    let log_path = helper.with_file_name("apply-update.log");
    use std::os::windows::process::CommandExt;
    let mut command = Command::new(&helper);
    command
        .arg("--apply-update")
        .arg("--zip")
        .arg(&zip)
        .arg("--sha256")
        .arg(sha256)
        .arg("--target")
        .arg(&target)
        .arg("--log")
        .arg(&log_path);
    for pid in wait_pids {
        command.arg("--wait-pid").arg(pid.to_string());
    }
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command.current_dir(&target);
    command
        .spawn()
        .map_err(|error| format!("启动更新助手失败（{error}）"))?;
    Ok(())
}

pub fn run_installer(path: &Path, expected_sha256: &str) -> Result<(), String> {
    if !path.is_file() {
        return Err("安装程序不存在，请重新下载".to_string());
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if !file_name.starts_with("strokeflow-gpui-setup-v") || !file_name.ends_with(".exe") {
        return Err("安装程序文件名不符合发布约定，拒绝执行".to_string());
    }
    canonical_inside_updates(path)?;
    let actual = sha256_file_hex(path)?;
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(path);
        return Err("安装程序在启动前未通过 SHA-256 复核，已删除，请重新下载".to_string());
    }
    let verb = wide("runas");
    let target = wide(&path.to_string_lossy());
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if shell_execute_succeeded(code) {
        Ok(())
    } else {
        Err(format!(
            "启动安装程序失败（ShellExecute 返回 {code}），可能取消了管理员授权"
        ))
    }
}

/// 下载校验并准备更新：安装版给出 setup 路径，便携版另外解压到暂存目录。
pub fn download_update(
    version: &str,
    assets: &[ReleaseAsset],
    kind: InstallKind,
    arch: &str,
    progress: &dyn Fn(u64),
) -> Result<PreparedUpdate, String> {
    if std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some() {
        return Err("隔离测试模式不下载更新".to_string());
    }
    let plan = plan_download_for(version, assets, arch, kind)?;
    let root = updates_root()?;
    let dir = root.join(format!("v{}", plan.version));
    fs::create_dir_all(&dir).map_err(|error| format!("创建更新目录失败（{error}）"))?;
    let sums_bytes = fetch_bytes(&plan.sums_url, MAX_SUMS_BYTES)?;
    let sums_text =
        String::from_utf8(sums_bytes).map_err(|_| "SHA256SUMS 不是有效文本".to_string())?;
    let expected = parse_sha256sums(&sums_text, &plan.asset_name)?;
    let final_path = dir.join(&plan.asset_name);
    let reuse = final_path.is_file()
        && sha256_file_hex(&final_path).is_ok_and(|actual| actual.eq_ignore_ascii_case(&expected));
    if reuse {
        progress(plan.asset_size);
    } else {
        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        let part = dir.join(format!("{}.part", plan.asset_name));
        let _ = fs::remove_file(&part);
        progress(0);
        let downloaded = download_to_file(&plan.asset_url, &part, plan.asset_size, &|bytes| {
            progress(bytes)
        })?;
        if downloaded != plan.asset_size {
            let _ = fs::remove_file(&part);
            return Err(format!(
                "下载文件大小不符（期望 {} 字节，实际 {} 字节），已删除下载文件",
                plan.asset_size, downloaded
            ));
        }
        verify_and_place(&part, &expected, &final_path)?;
    }
    match kind {
        InstallKind::Installed => Ok(PreparedUpdate {
            version: plan.version,
            kind,
            path: final_path,
            sha256: expected.clone(),
            staging: None,
        }),
        InstallKind::Portable => {
            let staging = dir.join("staging");
            let raw = dir.join("raw");
            extract_portable_zip(&final_path, &staging, &raw)?;
            Ok(PreparedUpdate {
                version: plan.version,
                kind,
                path: final_path,
                sha256: expected.clone(),
                staging: Some(staging),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(name: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "strokeflow-update-test-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn http_responses_map_to_accurate_statuses() {
        let body = r#"{"tag_name":"v0.2.0","body":"更新说明","assets":[{"name":"SHA256SUMS","size":202},{"name":"strokeflow-gpui-setup-v0.2.0-x64.exe","size":9588592}]}"#;
        assert_eq!(
            interpret_http(200, body, "0.1.0"),
            UpdateStatus::UpdateAvailable {
                current: "0.1.0".into(),
                latest: "0.2.0".into(),
                notes: "更新说明".into(),
                assets: vec![
                    ReleaseAsset {
                        name: "SHA256SUMS".into(),
                        size: 202
                    },
                    ReleaseAsset {
                        name: "strokeflow-gpui-setup-v0.2.0-x64.exe".into(),
                        size: 9588592
                    },
                ],
            }
        );
        assert_eq!(
            interpret_http(200, r#"{"tag_name":"v0.1.0"}"#, "0.1.0"),
            UpdateStatus::UpToDate {
                current: "0.1.0".into(),
                latest: "0.1.0".into()
            }
        );
        assert_eq!(interpret_http(404, "", "0.1.0"), UpdateStatus::NotPublished);
        assert_eq!(
            interpret_http(403, "", "0.1.0"),
            UpdateStatus::HttpError { status: 403 }
        );
        assert_eq!(
            interpret_http(503, "", "0.1.0"),
            UpdateStatus::HttpError { status: 503 }
        );
        assert!(matches!(
            interpret_http(200, "not json", "0.1.0"),
            UpdateStatus::Invalid { .. }
        ));
    }

    #[test]
    fn network_error_codes_and_simulated_responses_are_classified() {
        assert_eq!(classify_error(ERROR_WINHTTP_TIMEOUT), UpdateStatus::Timeout);
        assert!(matches!(
            classify_error(ERROR_WINHTTP_NAME_NOT_RESOLVED),
            UpdateStatus::Offline { .. }
        ));
        assert!(matches!(
            classify_error(ERROR_WINHTTP_CANNOT_CONNECT),
            UpdateStatus::Offline { .. }
        ));
        assert!(matches!(
            classify_error(ERROR_WINHTTP_SECURE_FAILURE),
            UpdateStatus::Offline { .. }
        ));

        assert_eq!(
            simulated_response("notfound", "0.1.0"),
            UpdateStatus::NotPublished
        );
        assert_eq!(
            simulated_response("timeout", "0.1.0"),
            UpdateStatus::Timeout
        );
        assert!(matches!(
            simulated_response("offline", "0.1.0"),
            UpdateStatus::Offline { .. }
        ));
        assert!(matches!(
            simulated_response("invalid", "0.1.0"),
            UpdateStatus::Invalid { .. }
        ));
        assert!(matches!(
            simulated_response("update:0.2.0", "0.1.0"),
            UpdateStatus::UpdateAvailable { current, latest, .. } if current == "0.1.0" && latest == "0.2.0"
        ));
        assert!(simulated_response("update:bad", "0.1.0")
            .summary()
            .contains("无法识别"));
        assert!(UpdateStatus::UpdateAvailable {
            current: "0.1.0".into(),
            latest: "0.2.0".into(),
            notes: String::new(),
            assets: Vec::new()
        }
        .is_update_available());
        assert!(!UpdateStatus::NotPublished.is_update_available());
        assert!(UpdateStatus::HttpError { status: 403 }
            .summary()
            .contains("403"));
        assert!(UpdateStatus::Timeout.summary().contains("超时"));
    }

    #[test]
    fn download_plan_selects_asset_by_install_kind() {
        let assets = vec![
            ReleaseAsset {
                name: "SHA256SUMS".into(),
                size: 202,
            },
            ReleaseAsset {
                name: "strokeflow-gpui-setup-v0.2.0-x64.exe".into(),
                size: 9_588_592,
            },
            ReleaseAsset {
                name: "strokeflow-gpui-v0.2.0-x64.zip".into(),
                size: 12_153_760,
            },
        ];
        let installed =
            plan_download_for("v0.2.0", &assets, "x64", InstallKind::Installed).unwrap();
        assert_eq!(installed.asset_name, "strokeflow-gpui-setup-v0.2.0-x64.exe");
        assert_eq!(
            installed.asset_url,
            "https://github.com/publieople/strokeflow/releases/download/v0.2.0/strokeflow-gpui-setup-v0.2.0-x64.exe"
        );
        let portable = plan_download_for("0.2.0", &assets, "x64", InstallKind::Portable).unwrap();
        assert_eq!(portable.asset_name, "strokeflow-gpui-v0.2.0-x64.zip");
        assert!(plan_download_for("0.2.0", &assets, "arm64", InstallKind::Portable).is_err());
        let no_sums: Vec<ReleaseAsset> = assets
            .iter()
            .filter(|asset| asset.name != "SHA256SUMS")
            .cloned()
            .collect();
        assert!(plan_download_for("0.2.0", &no_sums, "x64", InstallKind::Installed).is_err());
        let huge = vec![
            ReleaseAsset {
                name: "SHA256SUMS".into(),
                size: 202,
            },
            ReleaseAsset {
                name: "strokeflow-gpui-v0.2.0-x64.zip".into(),
                size: MAX_UPDATE_ASSET_BYTES + 1,
            },
        ];
        assert!(plan_download_for("0.2.0", &huge, "x64", InstallKind::Portable).is_err());
    }

    #[test]
    fn download_hosts_are_restricted_to_github() {
        assert_eq!(
            parse_allowed_https_url("https://github.com/a/b?x=1").unwrap(),
            ("github.com".to_string(), "/a/b?x=1".to_string())
        );
        assert!(parse_allowed_https_url("https://objects.githubusercontent.com/a").is_ok());
        assert!(parse_allowed_https_url("https://release-assets.githubusercontent.com/a").is_ok());
        assert!(parse_allowed_https_url("http://github.com/a").is_err());
        assert!(parse_allowed_https_url("https://evil.example/a").is_err());
        assert!(parse_allowed_https_url("https://github.com.evil.example/a").is_err());
        assert!(parse_allowed_https_url("https://github.com@evil.example/a").is_err());
        assert!(parse_allowed_https_url("https://github.com:8443/a").is_err());
        assert!(resolve_redirect("github.com", "/path")
            .unwrap()
            .starts_with("https://github.com/"));
        assert!(resolve_redirect("github.com", "//evil.example/x").is_err());
        assert!(resolve_redirect("github.com", "https://evil.example/x")
            .and_then(|url| parse_allowed_https_url(&url))
            .is_err());
    }

    #[test]
    fn checksum_parsing_and_verification_reject_tampering() {
        let expected = "f8a519638a00eb905563c05e4618d546ffc219c65b162df2c8983ff2e23858c3";
        let sums = format!("{expected}  strokeflow-gpui-setup-v0.1.2-x64.exe\r\n7335f7f2609cd4421df300b8d938b7077f39406a1d8412b4cf204c038bf5a131  other.zip\r\n");
        assert_eq!(
            parse_sha256sums(&sums, "strokeflow-gpui-setup-v0.1.2-x64.exe").unwrap(),
            expected
        );
        assert!(parse_sha256sums(&sums, "missing.exe").is_err());
        assert!(parse_sha256sums("not-a-hash  x.exe", "x.exe").is_err());
        let dup = format!("{expected}  x.exe\n{expected}  x.exe\n");
        assert!(parse_sha256sums(&dup, "x.exe").is_err());

        let dir = temp_dir("place");
        let part = dir.join("file.part");
        fs::write(&part, b"hello update").unwrap();
        let good = sha256_file_hex(&part).unwrap();
        let final_path = dir.join("file.exe");
        verify_and_place(
            &part,
            "0000000000000000000000000000000000000000000000000000000000000000",
            &final_path,
        )
        .unwrap_err();
        assert!(!part.exists(), "校验失败要删除临时文件");
        assert!(!final_path.exists(), "校验失败不能覆盖目标");
        fs::write(&part, b"hello update").unwrap();
        verify_and_place(&part, &good, &final_path).unwrap();
        assert!(final_path.exists());
        assert!(!part.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_kind_detection_uses_uninstaller_marker() {
        let dir = temp_dir("detect");
        assert_eq!(detect_install_kind(&dir), InstallKind::Portable);
        fs::write(dir.join("unins000.exe"), b"x").unwrap();
        assert_eq!(detect_install_kind(&dir), InstallKind::Installed);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_entries_validation_blocks_traversal_and_extras() {
        let flat: Vec<String> = PORTABLE_FILES.iter().map(|name| name.to_string()).collect();
        assert_eq!(validate_zip_entries(&flat).unwrap().prefix, None);
        let mut prefixed: Vec<String> = vec!["strokeflow-gpui-v0.2.0-x64/".to_string()];
        prefixed.extend(
            PORTABLE_FILES
                .iter()
                .map(|name| format!("strokeflow-gpui-v0.2.0-x64/{name}")),
        );
        assert_eq!(
            validate_zip_entries(&prefixed).unwrap().prefix.as_deref(),
            Some("strokeflow-gpui-v0.2.0-x64")
        );
        let mut traversal = flat.clone();
        traversal[0] = "../strokeflow.exe".into();
        assert!(validate_zip_entries(&traversal).is_err());
        let mut extra = flat.clone();
        extra.push("evil.exe".into());
        assert!(validate_zip_entries(&extra).is_err());
        let mut missing = flat.clone();
        missing.pop();
        assert!(validate_zip_entries(&missing).is_err());
        let mut nested = flat.clone();
        nested[0] = "a/b/strokeflow.exe".into();
        assert!(validate_zip_entries(&nested).is_err());
    }

    #[test]
    fn staged_files_replace_portable_directory_without_touching_others() {
        let root = temp_dir("apply");
        let staging = root.join("staging");
        let target = root.join("target");
        let backup = root.join("backup");
        fs::create_dir_all(&staging).unwrap();
        fs::create_dir_all(&target).unwrap();
        for name in PORTABLE_FILES {
            fs::write(staging.join(name), format!("new-{name}")).unwrap();
            fs::write(target.join(name), format!("old-{name}")).unwrap();
        }
        fs::write(target.join("user-notes.txt"), b"keep me").unwrap();
        apply_staged_files(&staging, &target, &backup).unwrap();
        assert!(!backup.exists(), "替换成功后应清理备份");
        for name in PORTABLE_FILES {
            assert_eq!(
                fs::read_to_string(target.join(name)).unwrap(),
                format!("new-{name}")
            );
        }
        assert_eq!(
            fs::read_to_string(target.join("user-notes.txt")).unwrap(),
            "keep me"
        );
        fs::remove_file(staging.join("LICENSE")).unwrap();
        assert!(apply_staged_files(&staging, &target, &backup).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn helper_arguments_are_validated_before_doing_work() {
        assert!(run_update_helper(&[]).is_err());
        assert!(run_update_helper(&["--nope".into()]).is_err());
        assert!(run_update_helper(&["--wait-pid".into(), "x".into()]).is_err());
    }

    #[test]
    fn extracts_real_tar_zip_into_staging_only_whitelisted_files() {
        let root = temp_dir("extract");
        let folder = "strokeflow-gpui-v0.9.0-x64";
        let pkg = root.join(folder);
        fs::create_dir_all(&pkg).unwrap();
        for name in PORTABLE_FILES {
            fs::write(pkg.join(name), format!("payload-{name}")).unwrap();
        }
        let zip = root.join("pkg.zip");
        let created = Command::new("tar.exe")
            .args(["-a", "-cf"])
            .arg(&zip)
            .arg("-C")
            .arg(&root)
            .arg(folder)
            .output()
            .unwrap();
        assert!(created.status.success(), "tar 创建测试包失败");
        let staging = root.join("staging");
        let raw = root.join("raw");
        extract_portable_zip(&zip, &staging, &raw).unwrap();
        for name in PORTABLE_FILES {
            assert_eq!(
                fs::read_to_string(staging.join(name)).unwrap(),
                format!("payload-{name}")
            );
        }
        assert!(!raw.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn uac_cancel_and_zip_size_limits_are_rejected() {
        assert!(shell_execute_succeeded(33));
        assert!(!shell_execute_succeeded(32));
        assert!(!shell_execute_succeeded(1223));
        assert!(
            validate_zip_sizes("-rw-r--r-- 0 user group 12 Dec 20 00:00 strokeflow.exe").is_ok()
        );
        assert!(validate_zip_sizes(
            "-rw-r--r-- 0 user group 300000000 Dec 20 00:00 strokeflow.exe"
        )
        .is_err());
        assert!(validate_zip_sizes("unexpected").is_err());
        assert!(validate_zip_sizes("").is_err());
    }
}
