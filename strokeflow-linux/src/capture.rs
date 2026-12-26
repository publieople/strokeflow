//! 设置窗口独占的临时录制连接。握手由引擎确认，断开即取消，试画只查表。
use gesture_core::{
    action::{Action, KeySequence},
    config::{
        Config, DisplayConfig, GestureRule, Modifier, RecognizerConfig, TriggerKey, WindowInfo,
    },
    direction::Direction,
    recognizer::{Point, Recognizer},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        io::AsRawFd,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_FRAME: usize = 512 * 1024;
const HANDSHAKE: Duration = Duration::from_secs(2);
const IDLE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recorded {
    pub trigger: TriggerKey,
    pub stroke: Vec<Direction>,
    pub keyboard: Vec<Modifier>,
    pub mouse: Option<Modifier>,
    pub modifiers: Vec<Modifier>,
    pub frozen: bool,
    pub mouse_cleared: bool,
    pub ignored_after_freeze: bool,
}
impl Recorded {
    pub fn is_usable(&self) -> bool {
        !self.stroke.is_empty() || !self.modifiers.is_empty()
    }
    pub fn apply_to(&self, rule: &mut GestureRule) {
        rule.trigger = self.trigger;
        rule.stroke = self.stroke.clone();
        rule.modifiers = self.modifiers.clone();
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Discarded {
    Empty {
        initial_move_px: f64,
        min_segment_px: f64,
    },
    Dragged {
        initial_stay_timeout_ms: u64,
    },
    StayTimeout {
        stay_timeout_ms: u64,
    },
}
impl Discarded {
    pub fn describe(&self) -> String {
        match self {
            Self::Empty {
                initial_move_px,
                min_segment_px,
            } => format!(
                "没有录到方向或组合键（起手 {initial_move_px} 像素，分段 {min_segment_px} 像素）"
            ),
            Self::Dragged {
                initial_stay_timeout_ms,
            } => format!("起手前停留超过 {initial_stay_timeout_ms} 毫秒，已忽略拖拽"),
            Self::StayTimeout { stay_timeout_ms } => {
                format!("手势中途停留超过 {stay_timeout_ms} 毫秒")
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub recorded: Option<Recorded>,
    pub discarded: Option<Discarded>,
    pub note: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    config: Config,
    immediate: bool,
    // WindowInfo 是平台类型，没有 serde 实现。
    trial: Option<[Option<String>; 4]>,
}
impl Request {
    pub fn recording(
        recognizer: &RecognizerConfig,
        display: &DisplayConfig,
        immediate: bool,
    ) -> Self {
        Self {
            config: Config {
                recognizer: recognizer.clone(),
                display: display.clone(),
                general: Default::default(),
                scenes: vec![],
                gestures: vec![],
                hot_corners: Default::default(),
                rub_edges: Default::default(),
            },
            immediate,
            trial: None,
        }
    }
    pub fn trial(
        rules: &Config,
        window: &WindowInfo,
        display: &DisplayConfig,
        immediate: bool,
    ) -> Self {
        let mut request = Self::recording(&rules.recognizer, display, immediate);
        request
            .config
            .general
            .disabled_apps
            .clone_from(&rules.general.disabled_apps);
        request.config.scenes.clone_from(&rules.scenes);
        request.config.gestures.clone_from(&rules.gestures);
        // 查表不需要真实动作，避免把命令、脚本等草稿内容交给后台。
        for rule in &mut request.config.gestures {
            rule.action = Action::Keys {
                sequence: KeySequence::Chord(vec![]),
            };
        }
        request.trial = Some([
            window.path.clone(),
            window.process.clone(),
            window.app_id.clone(),
            window.title.clone(),
        ]);
        request
    }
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
    Ok(dir.join("strokeflow-capture.sock"))
}

fn send(mut socket: &UnixStream, value: &impl Serialize) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::other("录制消息过大"));
    }
    socket.write_all(&bytes)
}

pub struct Client {
    reader: BufReader<UnixStream>,
    trial: bool,
}
impl Client {
    pub fn connect(request: Request) -> io::Result<Self> {
        let path = socket_path()?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.file_type().is_socket()
            || meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o077 != 0
        {
            return Err(io::Error::other("录制套接字权限异常"));
        }
        Self::handshake(UnixStream::connect(path)?, request)
    }
    fn handshake(mut socket: UnixStream, request: Request) -> io::Result<Self> {
        socket.set_write_timeout(Some(HANDSHAKE))?;
        socket.set_read_timeout(Some(HANDSHAKE))?;
        send(&socket, &request)?;
        let mut ack = [0];
        socket.read_exact(&mut ack)?;
        if ack != [1] {
            return Err(io::Error::other("正在录制、拖拽或处理其他手势"));
        }
        socket.set_read_timeout(Some(IDLE + HANDSHAKE))?;
        Ok(Self {
            reader: BufReader::new(socket),
            trial: request.trial.is_some(),
        })
    }
    pub fn cancellation(&self) -> io::Result<UnixStream> {
        self.reader.get_ref().try_clone()
    }
    pub fn receive(&mut self, callback: impl Fn(Stroke)) -> io::Result<()> {
        loop {
            let mut data = Vec::new();
            self.reader
                .by_ref()
                .take(MAX_FRAME as u64)
                .read_until(b'\n', &mut data)?;
            if data.last() != Some(&b'\n') {
                return Err(io::Error::other("会话超时或后台已断开"));
            }
            callback(serde_json::from_slice(&data)?);
            if self.trial {
                return Ok(());
            }
        }
    }
}

struct Peer {
    socket: UnixStream,
    data: Vec<u8>,
    deadline: Instant,
}

pub(crate) struct Server {
    listener: UnixListener,
    path: PathBuf,
    inode: u64,
    peer: Option<Peer>,
    active: Option<Options>,
}

pub(crate) struct Options {
    pub config: Arc<Config>,
    pub window: Option<WindowInfo>,
    pub immediate: bool,
}

impl Server {
    pub fn open() -> io::Result<Self> {
        Self::bind(socket_path()?)
    }
    fn bind(path: PathBuf) -> io::Result<Self> {
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_socket()
                || meta.uid() != unsafe { libc::geteuid() }
                || UnixStream::connect(&path).err().map(|e| e.kind())
                    != Some(io::ErrorKind::ConnectionRefused)
            {
                return Err(io::Error::other("录制地址已占用"));
            }
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let inode = fs::symlink_metadata(&path)?.ino();
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            path,
            inode,
            peer: None,
            active: None,
        })
    }
    pub fn options(&self) -> Option<&Options> {
        self.active.as_ref()
    }
    pub fn poll_fds(&self, fds: &mut Vec<libc::pollfd>) {
        fds.push(libc::pollfd {
            fd: self.listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        if let Some(peer) = &self.peer {
            fds.push(libc::pollfd {
                fd: peer.socket.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
    }
    pub fn expired(&self) -> bool {
        self.peer
            .as_ref()
            .is_some_and(|peer| Instant::now() >= peer.deadline)
    }
    pub fn close(&mut self) {
        self.active = None;
        self.peer = None;
    }
    // 引擎线程只做非阻塞读写，慢客户端不会卡住物理鼠标转发。
    pub fn tick(&mut self, busy: bool) {
        if self.peer.is_some() && self.read_peer(busy).is_err() {
            self.close();
            return;
        }
        if let Ok((mut socket, _)) = self.listener.accept() {
            if socket.set_nonblocking(true).is_err() {
                return;
            }
            if busy || self.peer.is_some() {
                let _ = socket.write_all(&[0]);
                return;
            }
            self.peer = Some(Peer {
                socket,
                data: vec![],
                deadline: Instant::now() + HANDSHAKE,
            });
            if self.read_peer(busy).is_err() {
                self.close();
            }
        }
    }
    fn read_peer(&mut self, busy: bool) -> io::Result<()> {
        let peer = self.peer.as_mut().unwrap();
        if Instant::now() >= peer.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut buf = [0; 8192];
        let n = match peer.socket.read(&mut buf) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            result => result?,
        };
        if n == 0 || self.active.is_some() || busy || peer.data.len() + n > MAX_FRAME {
            return Err(io::ErrorKind::InvalidData.into());
        }
        peer.data.extend_from_slice(&buf[..n]);
        if peer.data.last() != Some(&b'\n') {
            return Ok(());
        }
        let request: Request = serde_json::from_slice(&peer.data)?;
        peer.data = Vec::new();
        let window = request
            .trial
            .map(|[path, process, app_id, title]| WindowInfo {
                path,
                process,
                app_id,
                title,
            });
        peer.socket.write_all(&[1])?;
        peer.deadline = Instant::now() + IDLE;
        self.active = Some(Options {
            config: Arc::new(request.config),
            window,
            immediate: request.immediate,
        });
        Ok(())
    }
    pub fn deliver(&mut self, stroke: Stroke) {
        if let (Some(peer), Some(options)) = (&mut self.peer, &self.active) {
            if send(&peer.socket, &stroke).is_err() || options.window.is_some() {
                self.close();
            } else {
                peer.deadline = Instant::now() + IDLE;
            }
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.ino() == self.inode) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// 独立于可执行动作的 Session；只产生方向、修饰键和作废原因。
pub(crate) struct Pen {
    recognizer: Recognizer,
    config: RecognizerConfig,
    start: Point,
    last: Instant,
    initial_timeout: bool,
    moved: bool,
    immediate: bool,
    discarded: Option<Discarded>,
    result: Recorded,
}
impl Pen {
    pub fn new(
        config: &RecognizerConfig,
        immediate: bool,
        trigger: TriggerKey,
        start: Point,
        width: f64,
        keyboard: Vec<Modifier>,
    ) -> Self {
        let mut recognizer =
            Recognizer::new(config.effective_move(Some(width)), config.allow_diagonal);
        recognizer.push(start);
        Self {
            recognizer,
            config: config.clone(),
            start,
            last: Instant::now(),
            initial_timeout: false,
            moved: false,
            immediate,
            discarded: None,
            result: Recorded {
                trigger,
                stroke: vec![],
                modifiers: keyboard.clone(),
                keyboard,
                mouse: None,
                frozen: false,
                mouse_cleared: false,
                ignored_after_freeze: false,
            },
        }
    }
    pub fn keyboard(&mut self, keys: Vec<Modifier>) {
        if !self.result.frozen {
            self.result.keyboard = keys;
            self.sync_modifiers();
        }
    }
    fn sync_modifiers(&mut self) {
        self.result.modifiers.clone_from(&self.result.keyboard);
        self.result.modifiers.extend(self.result.mouse);
    }
    fn started(&self) -> bool {
        self.moved || self.result.mouse.is_some()
    }
    fn touch(&mut self, now: Instant) -> bool {
        let stay_timeout_ms = self.config.stay_timeout_ms;
        if self.started()
            && stay_timeout_ms > 0
            && now.duration_since(self.last) > Duration::from_millis(stay_timeout_ms)
        {
            self.discarded = Some(Discarded::StayTimeout { stay_timeout_ms });
        }
        self.last = now;
        self.discarded.is_none()
    }
    pub fn modifier(&mut self, modifier: Modifier, now: Instant) {
        if self.result.frozen {
            self.result.ignored_after_freeze = true;
            return;
        }
        if self.discarded.is_none() && self.touch(now) {
            self.result.mouse = Some(modifier);
            self.result.frozen = self.immediate;
            self.sync_modifiers();
        }
    }
    pub fn push(&mut self, point: Point, now: Instant) {
        if self.result.frozen || self.discarded.is_some() {
            return;
        }
        let beyond =
            (point.x - self.start.x).hypot(point.y - self.start.y) > self.config.initial_move_px;
        if !self.started() {
            let initial_stay_timeout_ms = self.config.initial_stay_timeout_ms;
            self.initial_timeout |= initial_stay_timeout_ms > 0
                && now.duration_since(self.last) >= Duration::from_millis(initial_stay_timeout_ms);
            self.last = now;
            if !beyond {
                return;
            }
            if self.initial_timeout {
                self.discarded = Some(Discarded::Dragged {
                    initial_stay_timeout_ms,
                });
                return;
            }
        }
        if !self.touch(now) {
            return;
        }
        self.moved |= beyond;
        if self.recognizer.push(point) && self.result.mouse.take().is_some() {
            self.result.mouse_cleared = true;
            self.sync_modifiers();
        }
    }
    pub fn lookup<'a>(&self, config: &'a Config, target: &WindowInfo) -> Option<&'a GestureRule> {
        if self.discarded.is_some() {
            return None;
        }
        config.lookup(
            self.recognizer.directions(),
            &self.result.modifiers,
            self.result.trigger,
            target,
        )
    }
    pub fn finish(mut self, point: Point, now: Instant) -> Stroke {
        if self.started() {
            self.push(point, now);
        }
        self.result.stroke = self.recognizer.directions().to_vec();
        if !self.result.is_usable() {
            self.discarded.get_or_insert(Discarded::Empty {
                initial_move_px: self.config.initial_move_px,
                min_segment_px: self.config.min_segment_px,
            });
        }
        Stroke {
            recorded: self.discarded.is_none().then_some(self.result),
            note: self.discarded.as_ref().map(Discarded::describe),
            discarded: self.discarded,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const START: Point = Point { x: 0., y: 0. };
    const END: Point = Point { x: 100., y: 0. };

    fn pen(immediate: bool) -> Pen {
        Pen::new(
            &RecognizerConfig::default(),
            immediate,
            TriggerKey::X2,
            START,
            1000.,
            vec![],
        )
    }

    #[test]
    fn effective_motion_clears_mouse_but_freeze_keeps_the_first_chord() {
        for immediate in [false, true] {
            let mut p = pen(immediate);
            let now = Instant::now();
            p.keyboard(vec![Modifier::Ctrl]);
            p.modifier(Modifier::WheelForward, now);
            p.keyboard(vec![Modifier::Shift]);
            p.modifier(Modifier::LeftButtonDown, now);
            p.push(END, now);
            let r = p.finish(END, now).recorded.unwrap();
            assert_eq!(r.trigger, TriggerKey::X2);
            if immediate {
                assert!(r.frozen && r.ignored_after_freeze && r.stroke.is_empty());
                assert_eq!(r.modifiers, [Modifier::Ctrl, Modifier::WheelForward]);
            } else {
                assert!(r.mouse_cleared && r.mouse.is_none());
                assert_eq!(r.stroke, [Direction::E]);
                assert_eq!(r.modifiers, [Modifier::Shift]);
            }
        }
    }

    #[test]
    fn discards_empty_drag_and_stalled_strokes() {
        assert!(matches!(
            pen(false).finish(START, Instant::now()).discarded,
            Some(Discarded::Empty { .. })
        ));
        let mut p = pen(false);
        p.config.initial_stay_timeout_ms = 10;
        let later = p.last + Duration::from_millis(11);
        p.push(END, later);
        assert!(matches!(
            p.finish(END, later).discarded,
            Some(Discarded::Dragged { .. })
        ));
        let mut p = pen(false);
        p.config.stay_timeout_ms = 10;
        p.push(END, p.last);
        let later = p.last + Duration::from_millis(11);
        assert!(matches!(
            p.finish(END, later).discarded,
            Some(Discarded::StayTimeout { .. })
        ));
    }

    fn server(name: &str) -> Server {
        let path = std::env::temp_dir().join(format!(
            "strokeflow-test-{}-{name}.sock",
            std::process::id()
        ));
        Server::bind(path).unwrap()
    }

    #[test]
    fn preview_owns_connection_until_cancel_and_rejects_competitors() {
        let mut server = server("preview");
        assert_eq!(fs::metadata(&server.path).unwrap().mode() & 0o777, 0o600);
        let mut stream = UnixStream::connect(&server.path).unwrap();
        stream.set_read_timeout(Some(HANDSHAKE)).unwrap();
        send(
            &stream,
            &Request::recording(&Default::default(), &Default::default(), false),
        )
        .unwrap();
        server.tick(false);
        let mut ack = [0];
        stream.read_exact(&mut ack).unwrap();
        assert_eq!(ack, [1]);
        let mut other = UnixStream::connect(&server.path).unwrap();
        other.set_read_timeout(Some(HANDSHAKE)).unwrap();
        server.tick(false);
        other.read_exact(&mut ack).unwrap();
        assert_eq!(ack, [0]);
        let mut reader = BufReader::new(stream);
        for _ in 0..2 {
            let stroke = pen(false).finish(START, Instant::now());
            server.deliver(stroke.clone());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(serde_json::from_str::<Stroke>(&line).unwrap(), stroke);
            assert!(server.options().is_some());
        }
        drop(reader);
        server.tick(false);
        assert!(server.options().is_none());
    }

    #[test]
    fn trial_round_trip_matches_without_sending_real_actions() {
        let mut server = server("trial");
        let rules = Config::from_toml(
            r#"[[gestures]]
            trigger = "x2"
            stroke = ["E"]
            action = {type="keys", sequence=["secret"]}"#,
        )
        .unwrap();
        let window = WindowInfo {
            app_id: Some("test".into()),
            ..Default::default()
        };
        let req = Request::trial(&rules, &window, &rules.display, false);
        assert!(!serde_json::to_string(&req).unwrap().contains("secret"));
        let stream = UnixStream::connect(&server.path).unwrap();
        let client = std::thread::spawn(move || {
            let mut client = Client::handshake(stream, req).unwrap();
            let received = std::cell::Cell::new(false);
            client
                .receive(|stroke| {
                    assert_eq!(stroke.recorded.unwrap().stroke, [Direction::E]);
                    received.set(true);
                })
                .unwrap();
            assert!(received.get());
        });
        let deadline = Instant::now() + HANDSHAKE;
        while server.options().is_none() {
            assert!(Instant::now() < deadline);
            let mut fds = vec![];
            server.poll_fds(&mut fds);
            assert!(unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, 2000) } > 0);
            server.tick(false);
        }
        let options = server.options().unwrap();
        assert_eq!(options.window.as_ref(), Some(&window));
        let mut p = pen(false);
        p.push(END, Instant::now());
        assert!(p.lookup(&options.config, &window).is_some());
        server.deliver(p.finish(END, Instant::now()));
        assert!(server.options().is_none());
        client.join().unwrap();
    }

    #[test]
    fn malformed_requests_and_timeouts_release_the_slot() {
        let mut server = server("timeout");
        let mut stream = UnixStream::connect(&server.path).unwrap();
        stream.write_all(b"garbage\n").unwrap();
        server.tick(false);
        assert!(server.peer.is_none());
        let stream = UnixStream::connect(&server.path).unwrap();
        send(
            &stream,
            &Request::recording(&Default::default(), &Default::default(), false),
        )
        .unwrap();
        server.tick(false);
        assert!(server.options().is_some());
        server.peer.as_mut().unwrap().deadline = Instant::now();
        server.tick(false);
        assert!(server.options().is_none());
        assert!(server.peer.is_none());
    }
}
