//! GitHub 正式 Release 检查：只读公开仓库 API，不发送本地数据、不下载或安装。
//! 隔离测试只接受模拟响应，绝不联网。

use gesture_core::update::{
    compare_versions, evaluate_json, UpdateVerdict, LATEST_RELEASE_API_PATH, RELEASES_PAGE_URL,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::GetLastError;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts, ERROR_WINHTTP_CANNOT_CONNECT,
    ERROR_WINHTTP_CONNECTION_ERROR, ERROR_WINHTTP_NAME_NOT_RESOLVED, ERROR_WINHTTP_SECURE_FAILURE,
    ERROR_WINHTTP_TIMEOUT, INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const MAX_BODY_BYTES: usize = 256 * 1024;
const RESOLVE_TIMEOUT_MS: i32 = 4_000;
const CONNECT_TIMEOUT_MS: i32 = 4_000;
const SEND_TIMEOUT_MS: i32 = 5_000;
const RECEIVE_TIMEOUT_MS: i32 = 6_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpToDate { current: String, latest: String },
    UpdateAvailable { current: String, latest: String },
    NotPublished,
    Timeout,
    Offline { detail: String },
    HttpError { status: u16 },
    Invalid { reason: String },
    Skipped { reason: String },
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
            UpdateStatus::UpdateAvailable { current, latest } => {
                format!("发现新版本 v{latest}（当前 v{current}）")
            }
            UpdateStatus::NotPublished => "未找到公开仓库或正式 Release（可能尚未发布）".to_string(),
            UpdateStatus::Timeout => "检查更新超时，请检查网络后重试".to_string(),
            UpdateStatus::Offline { detail } => format!("无法连接 GitHub：{detail}"),
            UpdateStatus::HttpError { status: 403 } => {
                "GitHub 拒绝了请求（HTTP 403，可能触发访问限流）".to_string()
            }
            UpdateStatus::HttpError { status: 429 } => "GitHub 限流（HTTP 429），请稍后再试".to_string(),
            UpdateStatus::HttpError { status } => format!("GitHub 返回 HTTP {status}，暂时无法检查更新"),
            UpdateStatus::Invalid { reason } => format!("发布信息无法识别：{reason}"),
            UpdateStatus::Skipped { reason } => format!("未检查更新：{reason}"),
        }
    }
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
        Err(format!("无法打开浏览器（ShellExecute 返回 {}）", result.0 as isize))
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

struct Handle(*mut core::ffi::c_void);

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
        ERROR_WINHTTP_NAME_NOT_RESOLVED => UpdateStatus::Offline { detail: "无法解析 api.github.com（可能离线）".into() },
        ERROR_WINHTTP_CANNOT_CONNECT => UpdateStatus::Offline { detail: "无法连接到 GitHub 服务器".into() },
        ERROR_WINHTTP_CONNECTION_ERROR => UpdateStatus::Offline { detail: "连接中断或被重置".into() },
        ERROR_WINHTTP_SECURE_FAILURE => UpdateStatus::Offline { detail: "安全连接失败（证书或 TLS）".into() },
        other => UpdateStatus::Offline { detail: format!("网络请求失败（WinHTTP {other}）") },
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
        WinHttpSetTimeouts(session.0, RESOLVE_TIMEOUT_MS, CONNECT_TIMEOUT_MS, SEND_TIMEOUT_MS, RECEIVE_TIMEOUT_MS)
            .map_err(|error| classify_error(error_code(error)))?;
        let host = wide("api.github.com");
        let connect = WinHttpConnect(session.0, PCWSTR(host.as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0);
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
            Some(&mut status as *mut u32 as *mut core::ffi::c_void),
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
                buffer.as_mut_ptr() as *mut core::ffi::c_void,
                buffer.len() as u32,
                &mut read,
            )
            .map_err(|error| classify_error(error_code(error)))?;
            if read == 0 {
                break;
            }
            if body.len() + read as usize > MAX_BODY_BYTES {
                return Err(UpdateStatus::Invalid { reason: "发布响应过大".into() });
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
        let body = String::from_utf8(body).map_err(|_| UpdateStatus::Invalid { reason: "发布响应不是有效文本".into() })?;
        Ok((status as u16, body))
    }
}

/// 把 HTTP 状态与响应体解释成界面可直接展示的状态（纯逻辑，便于模拟响应测试）。
pub fn interpret_http(status: u16, body: &str, current: &str) -> UpdateStatus {
    match status {
        200 => match evaluate_json(current, body) {
            Ok(UpdateVerdict::UpdateAvailable { current, latest }) => UpdateStatus::UpdateAvailable { current, latest },
            Ok(UpdateVerdict::UpToDate { current, latest }) => UpdateStatus::UpToDate { current, latest },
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
            UpdateStatus::UpToDate { current: cur.clone(), latest: cur }
        }
        "notfound" => UpdateStatus::NotPublished,
        "timeout" => UpdateStatus::Timeout,
        "offline" => UpdateStatus::Offline { detail: "模拟网络不可用".into() },
        "invalid" => UpdateStatus::Invalid { reason: "模拟响应无法识别".into() },
        value if value.starts_with("update:") => {
            let latest = value["update:".len()..].trim();
            match compare_versions(latest, current) {
                Ok(order) => {
                    let cur = current.trim_start_matches(['v', 'V']).to_string();
                    let latest = latest.trim_start_matches(['v', 'V']).to_string();
                    if order == std::cmp::Ordering::Greater {
                        UpdateStatus::UpdateAvailable { current: cur, latest }
                    } else {
                        UpdateStatus::UpToDate { current: cur, latest }
                    }
                }
                Err(reason) => UpdateStatus::Invalid { reason },
            }
        }
        value if value.starts_with("http:") => {
            let status = value["http:".len()..].trim().parse::<u16>().unwrap_or(0);
            UpdateStatus::HttpError { status }
        }
        other => UpdateStatus::Invalid { reason: format!("未知模拟响应：{other}") },
    }
}

/// 检查公开仓库最新正式 Release。隔离测试只使用模拟响应，绝不联网。
pub fn check_latest_release(current: &str) -> UpdateStatus {
    if std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some() {
        if let Ok(spec) = std::env::var("STROKEFLOW_TEST_UPDATE_RESPONSE") {
            return simulated_response(&spec, current);
        }
        return UpdateStatus::Skipped { reason: "隔离测试模式不联网".into() };
    }
    match fetch_latest_json() {
        Ok((status, body)) => interpret_http(status, &body, current),
        Err(status) => status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_responses_map_to_accurate_statuses() {
        assert_eq!(
            interpret_http(200, r#"{"tag_name":"v0.2.0"}"#, "0.1.0"),
            UpdateStatus::UpdateAvailable { current: "0.1.0".into(), latest: "0.2.0".into() }
        );
        assert_eq!(
            interpret_http(200, r#"{"tag_name":"0.1.0"}"#, "0.1.0"),
            UpdateStatus::UpToDate { current: "0.1.0".into(), latest: "0.1.0".into() }
        );
        assert_eq!(interpret_http(404, "", "0.1.0"), UpdateStatus::NotPublished);
        assert_eq!(interpret_http(403, "", "0.1.0"), UpdateStatus::HttpError { status: 403 });
        assert_eq!(interpret_http(503, "", "0.1.0"), UpdateStatus::HttpError { status: 503 });
        assert!(matches!(interpret_http(200, "not json", "0.1.0"), UpdateStatus::Invalid { .. }));
    }

    #[test]
    fn network_error_codes_and_simulated_responses_are_classified() {
        assert_eq!(classify_error(ERROR_WINHTTP_TIMEOUT), UpdateStatus::Timeout);
        assert!(matches!(classify_error(ERROR_WINHTTP_NAME_NOT_RESOLVED), UpdateStatus::Offline { .. }));
        assert!(matches!(classify_error(ERROR_WINHTTP_CANNOT_CONNECT), UpdateStatus::Offline { .. }));
        assert!(matches!(classify_error(ERROR_WINHTTP_SECURE_FAILURE), UpdateStatus::Offline { .. }));

        assert_eq!(simulated_response("notfound", "0.1.0"), UpdateStatus::NotPublished);
        assert_eq!(simulated_response("timeout", "0.1.0"), UpdateStatus::Timeout);
        assert!(matches!(simulated_response("offline", "0.1.0"), UpdateStatus::Offline { .. }));
        assert!(matches!(simulated_response("invalid", "0.1.0"), UpdateStatus::Invalid { .. }));
        assert_eq!(
            simulated_response("update:0.2.0", "0.1.0"),
            UpdateStatus::UpdateAvailable { current: "0.1.0".into(), latest: "0.2.0".into() }
        );
        assert!(simulated_response("update:bad", "0.1.0").summary().contains("无法识别"));
        assert!(UpdateStatus::UpdateAvailable { current: "0.1.0".into(), latest: "0.2.0".into() }.is_update_available());
        assert!(!UpdateStatus::NotPublished.is_update_available());
        assert!(UpdateStatus::HttpError { status: 403 }.summary().contains("403"));
        assert!(UpdateStatus::Timeout.summary().contains("超时"));
    }
}
