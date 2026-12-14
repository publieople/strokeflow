//! 唤起通道：常驻进程不开窗，等命令行或托盘发来指令。
//!
//! 现在只实现一个本地回环 TCP 通道；托盘要接进来只需再实现 [`WakeSource`]。

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// 常驻进程听得懂的指令。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Show,
    Quit,
}

impl Command {
    pub fn as_str(self) -> &'static str {
        match self {
            Command::Show => "show",
            Command::Quit => "quit",
        }
    }

    pub fn parse(text: &str) -> Option<Command> {
        match text.trim() {
            "show" => Some(Command::Show),
            "quit" => Some(Command::Quit),
            _ => None,
        }
    }
}

/// 指令来源：常驻进程每个周期向所有来源要一次指令。
pub trait WakeSource: Send + Sync + 'static {
    fn poll(&self) -> Vec<Command>;
}

/// 跨线程的指令队列。
#[derive(Debug, Clone, Default)]
pub struct CommandQueue {
    inner: Arc<Mutex<VecDeque<Command>>>,
}

impl CommandQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, command: Command) {
        self.lock().push_back(command);
    }

    pub fn drain(&self) -> Vec<Command> {
        self.lock().drain(..).collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Command>> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 本地回环 TCP 唤起通道：命令行 `--wake` / `--quit` 走这里。
pub struct TcpWakeSource {
    queue: CommandQueue,
    addr: SocketAddr,
}

impl TcpWakeSource {
    pub fn bind(addr: SocketAddr) -> io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        let addr = listener.local_addr()?;
        let queue = CommandQueue::new();
        let sink = queue.clone();

        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let _ = handle(stream, &sink);
            }
        });

        Ok(Self { queue, addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }
}

impl WakeSource for TcpWakeSource {
    fn poll(&self) -> Vec<Command> {
        self.queue.drain()
    }
}

fn handle(mut stream: TcpStream, queue: &CommandQueue) -> io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));

    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;

    match Command::parse(&line) {
        Some(command) => {
            queue.push(command);
            stream.write_all(b"ok\n")
        }
        None => stream.write_all(b"err\n"),
    }
}

/// 往常驻进程发一条指令。
pub fn send(addr: SocketAddr, command: Command) -> io::Result<()> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(command.as_str().as_bytes())?;
    stream.write_all(b"\n")?;

    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply)?;

    if reply.trim() == "ok" {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, "常驻进程没认这条指令"))
    }
}

pub const DEFAULT_ADDR: &str = "127.0.0.1:47820";

/// 唤起地址：默认本地回环固定端口，可用环境变量 `STROKEFLOW_SETTINGS_ICED_ADDR` 覆盖。
pub fn default_addr() -> SocketAddr {
    std::env::var("STROKEFLOW_SETTINGS_ICED_ADDR")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| DEFAULT_ADDR.parse().expect("默认地址是合法地址"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip_through_text() {
        for command in [Command::Show, Command::Quit] {
            assert_eq!(Command::parse(command.as_str()), Some(command));
            assert_eq!(Command::parse(&format!("{}\r\n", command.as_str())), Some(command));
        }
    }

    #[test]
    fn unknown_commands_are_rejected() {
        assert_eq!(Command::parse(""), None);
        assert_eq!(Command::parse("open"), None);
        assert_eq!(Command::parse("show me"), None);
    }

    #[test]
    fn the_queue_hands_out_commands_in_order() {
        let queue = CommandQueue::new();
        assert!(queue.drain().is_empty());
        queue.push(Command::Show);
        queue.push(Command::Quit);
        assert_eq!(queue.drain(), vec![Command::Show, Command::Quit]);
        assert!(queue.drain().is_empty());
    }

    #[test]
    fn a_wake_command_reaches_a_running_source() {
        let source = TcpWakeSource::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = source.local_addr();

        send(addr, Command::Show).unwrap();

        let mut commands = Vec::new();
        for _ in 0..100 {
            commands = source.poll();
            if !commands.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(commands, vec![Command::Show]);
    }
}
