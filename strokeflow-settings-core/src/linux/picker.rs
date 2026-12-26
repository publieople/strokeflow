//! niri 的单次 IPC 请求。拾取由合成器完成，设置窗口不需要抓取输入。
use super::Pick;
use gesture_core::config::WindowInfo;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;
use strokeflow_linux::niri;

#[derive(Debug, Clone)]
pub struct SceneWindow {
    pub id: u64,
    pub info: WindowInfo,
}

#[derive(Debug, Deserialize)]
struct Window {
    id: u64,
    app_id: Option<String>,
    title: Option<String>,
    pid: Option<u32>,
}

impl Window {
    fn candidate(self) -> Option<SceneWindow> {
        if self.pid == Some(std::process::id()) {
            return None;
        }
        let info = niri::Window {
            id: self.id,
            app_id: self.app_id.filter(|s| !s.trim().is_empty()),
            title: self.title.filter(|s| !s.trim().is_empty()),
            pid: self.pid,
            is_focused: false,
            is_floating: false,
        }
        .info();
        (info != WindowInfo::default()).then_some(SceneWindow { id: self.id, info })
    }
}

#[derive(Debug, Deserialize)]
enum Response {
    PickedWindow(Option<Window>),
    Windows(Vec<Window>),
}

fn request(message: &[u8], seconds: u64) -> Result<Response, String> {
    let path = std::env::var_os("NIRI_SOCKET")
        .ok_or("请在 niri 会话中使用窗口选择，或手动填写匹配条件")?;
    let stream = UnixStream::connect(path).map_err(|e| format!("连接 niri 失败（{e}）"))?;
    exchange(stream, message, seconds)
}

fn exchange(mut stream: UnixStream, message: &[u8], seconds: u64) -> Result<Response, String> {
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .and_then(|_| stream.set_read_timeout(Some(Duration::from_secs(seconds))))
        .and_then(|_| stream.write_all(message))
        .map_err(|e| format!("发送 niri 请求失败（{e}）"))?;
    let mut line = Vec::new();
    BufReader::new(stream)
        .take(8 * 1024 * 1024)
        .read_until(b'\n', &mut line)
        .map_err(|e| format!("等待 niri 响应失败（{e}）"))?;
    serde_json::from_slice::<Result<Response, String>>(&line)
        .map_err(|e| format!("无法解析 niri 窗口信息（{e}）"))?
        .map_err(|error| format!("niri 请求失败（{error}）"))
}

fn picked() -> Result<Option<Window>, String> {
    match request(b"\"PickWindow\"\n", 60)? {
        Response::PickedWindow(window) => Ok(window),
        _ => Err("niri 未返回拾取结果".into()),
    }
}

pub fn pick_scene_window() -> Result<Option<SceneWindow>, String> {
    picked()?
        .map(|window| {
            window
                .candidate()
                .ok_or_else(|| "请选取其他应用的可识别窗口".into())
        })
        .transpose()
}

pub fn list_scene_windows() -> Result<Vec<SceneWindow>, String> {
    let Response::Windows(windows) = request(b"\"Windows\"\n", 3)? else {
        return Err("niri 未返回窗口列表".into());
    };
    let mut entries: Vec<_> = windows.into_iter().filter_map(Window::candidate).collect();
    entries.sort_by_key(|w| w.id);
    Ok(entries)
}

// 规则编辑和测试页的共享 Pick 只接受真实进程名，不能把 app_id 当成进程。
pub fn pick_window() -> Result<Pick, String> {
    let Some(window) = picked()? else {
        return Ok(Pick::Cancelled);
    };
    if window.pid == Some(std::process::id()) {
        return Ok(Pick::OwnWindow);
    }
    let Some(window) = window.candidate() else {
        return Ok(Pick::NoWindow);
    };
    let name = window
        .info
        .process
        .ok_or("无法读取进程名，请手动填写应用 ID")?;
    Ok(Pick::Process {
        name,
        path: window.info.path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(bytes: &[u8]) -> Result<Response, String> {
        let (client, mut server) = UnixStream::pair().unwrap();
        server.write_all(bytes).unwrap();
        let result = exchange(client, b"\"PickWindow\"\n", 1);
        let mut request = String::new();
        BufReader::new(server).read_line(&mut request).unwrap();
        assert_eq!(request, "\"PickWindow\"\n");
        result
    }

    #[test]
    fn niri_pick_replies_are_typed_and_cancellable() {
        let Response::PickedWindow(Some(w)) =
            reply(b"{\"Ok\":{\"PickedWindow\":{\"id\":42,\"app_id\":\"org.app\",\"pid\":null}}}\n")
                .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            w.candidate().unwrap().info.app_id.as_deref(),
            Some("org.app")
        );
        assert!(matches!(
            reply(b"{\"Ok\":{\"PickedWindow\":null}}\n"),
            Ok(Response::PickedWindow(None))
        ));
        assert!(reply(b"{\"Err\":\"unsupported\"}\n")
            .unwrap_err()
            .contains("unsupported"));
        assert!(reply(b"invalid\n").is_err());
    }

    #[test]
    fn niri_list_excludes_own_and_unidentifiable_windows() {
        let json = format!(
            r#"{{"Ok":{{"Windows":[{{"id":1,"pid":{},"title":"settings"}},{{"id":2,"app_id":" "}},{{"id":3,"title":"Example"}}]}}}}
"#,
            std::process::id()
        );
        let Response::Windows(windows) = reply(json.as_bytes()).unwrap() else {
            panic!()
        };
        let entries: Vec<_> = windows.into_iter().filter_map(Window::candidate).collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, 3);
    }
}
