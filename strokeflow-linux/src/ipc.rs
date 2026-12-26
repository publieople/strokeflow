//! 同一用户的设置窗口与后台通信。只允许固定命令，所有状态由引擎线程确认。
use crate::control::EngineControl;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Status,
    Pause,
    Resume,
    Reload,
    Restart,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub paused: bool,
    pub reload_failed: bool,
    pub config: Option<PathBuf>,
    pub instance: u128,
}

#[derive(Debug)]
pub(crate) struct Request {
    pub command: Command,
    pub deadline: Instant,
    pub reply: mpsc::Sender<Status>,
}

fn socket_path() -> io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("缺少 XDG_RUNTIME_DIR"))?;
    let meta = fs::symlink_metadata(&dir)?;
    if !dir.is_absolute()
        || !meta.is_dir()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o077 != 0
    {
        return Err(io::Error::other("运行目录必须由当前用户独占"));
    }
    Ok(dir.join("strokeflow-control.sock"))
}

fn exchange(mut stream: UnixStream, command: Command) -> io::Result<Status> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(&serde_json::to_vec(&command)?)?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut data = Vec::new();
    stream.take(32768).read_to_end(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

pub fn send(command: Command) -> io::Result<Status> {
    exchange(UnixStream::connect(socket_path()?)?, command)
}

fn handle(mut stream: UnixStream, control: &EngineControl) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(300)))?;
    stream.set_write_timeout(Some(Duration::from_millis(300)))?;
    let mut buf = Vec::new();
    Read::by_ref(&mut stream).take(64).read_to_end(&mut buf)?;
    let command = serde_json::from_slice(&buf)?;
    let (reply, response) = mpsc::channel();
    let timeout = Duration::from_millis(1200);
    control.enqueue(Request {
        command,
        deadline: Instant::now() + timeout,
        reply,
    });
    let status = response.recv_timeout(timeout).map_err(io::Error::other)?;
    stream.write_all(&serde_json::to_vec(&status)?)?;
    if command == Command::Restart {
        control.request_restart();
    }
    Ok(())
}

fn bind(path: &Path) -> io::Result<UnixListener> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.file_type().is_socket()
            || UnixStream::connect(path).err().map(|e| e.kind())
                != Some(io::ErrorKind::ConnectionRefused)
        {
            return Err(io::Error::other("控制地址已占用"));
        }
        fs::remove_file(path)?;
    }
    UnixListener::bind(path)
}

pub fn start(control: EngineControl) -> io::Result<()> {
    let listener = bind(&socket_path()?)?;
    std::thread::Builder::new()
        .name("strokeflow-control".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if control.is_quit_requested() {
                    break;
                }
                if let Ok(stream) = stream {
                    let _ = handle(stream, &control);
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn response_is_the_engine_snapshot() {
        let control = EngineControl::default();
        let engine = control.clone();
        let (client, server) = UnixStream::pair().unwrap();
        let worker = std::thread::spawn(move || handle(server, &control).unwrap());
        let caller = std::thread::spawn(move || exchange(client, Command::Reload).unwrap());
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            if let Some(req) = engine.take_command() {
                assert_eq!(req.command, Command::Reload);
                req.reply
                    .send(Status {
                        paused: true,
                        reload_failed: true,
                        config: None,
                        instance: 7,
                    })
                    .unwrap();
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let status = caller.join().unwrap();
        assert!(status.paused && status.reload_failed);
        worker.join().unwrap();
    }
    #[test]
    fn invalid_or_expired_requests_cannot_change_engine_state() {
        let control = EngineControl::default();
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"\"Unknown\"").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(handle(server, &control).is_err());
        let (reply, _) = mpsc::channel();
        control.enqueue(Request {
            command: Command::Pause,
            deadline: Instant::now(),
            reply,
        });
        assert!(control.take_command().is_none());
        assert!(!control.is_paused() && !control.is_quit_requested());
    }

    #[test]
    fn stale_socket_recovers_without_deleting_other_files() {
        let path = std::env::temp_dir().join(format!("sf-ctrl-{}", std::process::id()));
        let listener = bind(&path).unwrap();
        assert!(bind(&path).is_err());
        drop(listener);
        drop(bind(&path).unwrap());
        fs::remove_file(&path).unwrap();
        fs::File::create_new(&path).unwrap();
        assert!(bind(&path).is_err());
        assert!(path.is_file());
        fs::remove_file(path).unwrap();
    }
}
