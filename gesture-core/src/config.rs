//! 配置模型：TOML 解析、修饰键扩展、按应用匹配、手势查找与 JSON Schema 导出。

use crate::action::Action;
use crate::direction::Direction;
use crate::recognizer::diff;
use crate::screen_edges::{ScreenCorner, ScreenEdge, ScreenSlot};

/// 一次连续滚动只算一个修饰键事件：两次滚轮事件间隔小于它就只认第一下（WGestures 用 100 毫秒）。
/// 常驻进程的钩子与设置界面的录制器共用这个值，录出来的规则才和实际识别的一致。
pub const WHEEL_MODIFIER_INTERVAL_MS: u64 = 100;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Config {
    #[serde(default)]
    pub recognizer: RecognizerConfig,
    #[serde(default)]
    pub display: DisplayConfig,
    #[serde(default)]
    pub general: GeneralConfig,
    #[serde(default)]
    pub scenes: Vec<Scene>,
    #[serde(default, skip_serializing_if = "ScreenCorners::is_empty")]
    pub hot_corners: ScreenCorners,
    #[serde(default, skip_serializing_if = "ScreenEdges::is_empty")]
    pub rub_edges: ScreenEdges,
    #[serde(default)]
    pub gestures: Vec<GestureRule>,
}

/// 触发角/摩擦边槽位上的动作，字段与手势规则的动作一致，另带一个可选的显示名。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenAction {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub action: Action,
}

/// 四个触发角各自的动作；缺省项表示什么也不做。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ScreenCorners {
    pub left_bottom: Option<ScreenAction>,
    pub left_top: Option<ScreenAction>,
    pub right_top: Option<ScreenAction>,
    pub right_bottom: Option<ScreenAction>,
}

/// 四条摩擦边各自的动作；缺省项表示什么也不做。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ScreenEdges {
    pub left: Option<ScreenAction>,
    pub top: Option<ScreenAction>,
    pub right: Option<ScreenAction>,
    pub bottom: Option<ScreenAction>,
}

impl ScreenCorners {
    pub fn is_empty(&self) -> bool {
        self.left_bottom.is_none()
            && self.left_top.is_none()
            && self.right_top.is_none()
            && self.right_bottom.is_none()
    }

    pub fn get(&self, corner: ScreenCorner) -> Option<&ScreenAction> {
        match corner {
            ScreenCorner::LeftBottom => self.left_bottom.as_ref(),
            ScreenCorner::LeftTop => self.left_top.as_ref(),
            ScreenCorner::RightTop => self.right_top.as_ref(),
            ScreenCorner::RightBottom => self.right_bottom.as_ref(),
        }
    }

    pub fn set(&mut self, corner: ScreenCorner, action: Option<ScreenAction>) {
        match corner {
            ScreenCorner::LeftBottom => self.left_bottom = action,
            ScreenCorner::LeftTop => self.left_top = action,
            ScreenCorner::RightTop => self.right_top = action,
            ScreenCorner::RightBottom => self.right_bottom = action,
        }
    }
}

impl ScreenEdges {
    pub fn is_empty(&self) -> bool {
        self.left.is_none() && self.top.is_none() && self.right.is_none() && self.bottom.is_none()
    }

    pub fn get(&self, edge: ScreenEdge) -> Option<&ScreenAction> {
        match edge {
            ScreenEdge::Left => self.left.as_ref(),
            ScreenEdge::Top => self.top.as_ref(),
            ScreenEdge::Right => self.right.as_ref(),
            ScreenEdge::Bottom => self.bottom.as_ref(),
        }
    }

    pub fn set(&mut self, edge: ScreenEdge, action: Option<ScreenAction>) {
        match edge {
            ScreenEdge::Left => self.left = action,
            ScreenEdge::Top => self.top = action,
            ScreenEdge::Right => self.right = action,
            ScreenEdge::Bottom => self.bottom = action,
        }
    }
}

impl Config {
    /// 某个触发角/摩擦边槽位上的动作（不受全局启用开关影响；开关在调用处判断）。
    pub fn screen_action(&self, slot: ScreenSlot) -> Option<&ScreenAction> {
        match slot {
            ScreenSlot::Corner(corner) => self.hot_corners.get(corner),
            ScreenSlot::Edge(edge) => self.rub_edges.get(edge),
        }
    }

    pub fn set_screen_action(&mut self, slot: ScreenSlot, action: Option<ScreenAction>) {
        match slot {
            ScreenSlot::Corner(corner) => self.hot_corners.set(corner, action),
            ScreenSlot::Edge(edge) => self.rub_edges.set(edge, action),
        }
    }

    /// 当前窗口/上下文下该触发角应执行的动作；总开关关闭或槽位为空时返回 None。
    pub fn hot_corner_action(&self, corner: ScreenCorner) -> Option<&ScreenAction> {
        if !self.recognizer.enable_hot_corners {
            return None;
        }
        self.hot_corners.get(corner)
    }

    /// 当前窗口/上下文下该摩擦边应执行的动作；总开关关闭或槽位为空时返回 None。
    pub fn rub_edge_action(&self, edge: ScreenEdge) -> Option<&ScreenAction> {
        if !self.recognizer.enable_rub_edges {
            return None;
        }
        self.rub_edges.get(edge)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RecognizerConfig {
    /// 一段方向至少要移动的像素数
    pub min_segment_px: f64,
    /// 模糊匹配允许的方向差异数；0 表示必须完全一致（WGestures 是精确匹配）
    pub fuzz: usize,
    /// 触发键按下后静止这么久再移动，就还原成普通拖拽（毫秒）；0 表示关闭。
    /// WGestures 的对应选项默认 150，这里默认关闭以免改变已有手势的行为。
    #[serde(skip_serializing_if = "is_zero")]
    pub initial_stay_timeout_ms: u64,
    /// 手势中途静止这么久就取消这次手势（毫秒）；0 表示关闭。
    /// 对应 WGestures 的 PathTrackerStayTimeout（默认 500）。
    #[serde(skip_serializing_if = "is_zero")]
    pub stay_timeout_ms: u64,
    /// 起始移动距离（像素）：指针离开起点超过它才算起手。
    /// 对应 WGestures 的 PathTrackerInitialValidMove（应用层默认 4）。
    pub initial_move_px: f64,
    /// 允许使用斜线手势；关掉后只判 4 方向。
    /// 对应 WGestures 的 GestureParserEnable8DirGesture。
    pub allow_diagonal: bool,
    /// 全屏时自动禁用手势。对应 WGestures 的 PathTrackerDisableInFullScreen。
    pub disable_in_fullscreen: bool,
    /// 启用 Windows 键触发（等价于右键）。对应 WGestures 的 EnableWindowsKeyGesturing。
    pub enable_windows_key: bool,
    /// 启用触发角（屏幕四角）。对应 WGestures 的 GestureParserEnableHotCorners，默认开。
    pub enable_hot_corners: bool,
    /// 启用摩擦边（屏幕四边来回摩擦）。对应 WGestures 的 GestureParserEnableRubEdges，默认开。
    pub enable_rub_edges: bool,
}

impl Default for RecognizerConfig {
    fn default() -> Self {
        Self {
            min_segment_px: 24.0,
            fuzz: 1,
            initial_stay_timeout_ms: 0,
            stay_timeout_ms: 0,
            initial_move_px: 4.0,
            allow_diagonal: true,
            disable_in_fullscreen: false,
            enable_windows_key: false,
            enable_hot_corners: true,
            enable_rub_edges: true,
        }
    }
}

impl RecognizerConfig {
    /// 一段方向至少要移动的像素数：WGestures 的 EffectiveMove 是起手屏幕宽度的 2.5%，
    /// 这里取它与配置值的较大者；平台给不出屏幕宽度时用配置值。
    pub fn effective_move(&self, screen_width: Option<f64>) -> f64 {
        screen_width.map_or(self.min_segment_px, |width| (width * 0.025).max(self.min_segment_px))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GestureRule {
    /// 方向序列；空序列表示「不移动，只按修饰键」
    pub stroke: Vec<Direction>,
    /// 触发时必须成立的修饰键；空表示不按修饰键
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
    /// 用哪个鼠标键起手；缺省是右键
    #[serde(default)]
    pub trigger: TriggerKey,
    /// 命中后不等松手，修饰键事件一到就执行，并且之后不再跟踪移动（WGestures 的 ExecuteOnModifier）
    #[serde(default)]
    pub execute_on_modifier: bool,
    /// 关掉的规则不参与匹配、也不占用起手键；写回配置时只有关掉的才落盘
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub enabled: bool,
    /// 手势名，识别出来时显示在屏幕上
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 只在这些窗口里生效；缺省表示全局
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppRule>,
    /// 所属场景的 id；缺省表示全局。场景被关掉或不存在时这条规则不参与匹配
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    pub action: Action,
}

/// 场景：一个名字下挂多条按应用匹配，命中任意一条就算命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Scene {
    /// 规则的引用名，创建后不再变；改名字不影响它
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// 关掉的场景不参与匹配，底下所有规则一并失效
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub enabled: bool,
    #[serde(rename = "match")]
    pub matches: Vec<AppRule>,
}

fn enabled() -> bool {
    true
}

fn is_enabled(enabled: &bool) -> bool {
    *enabled
}

/// 超时为 0 表示关闭：等于默认值就不写进配置文件，保存时不会凭空多出这一段。
fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// 起手用的鼠标键，与 WGestures 的 GestureTriggerButton 对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKey {
    Right,
    Middle,
    X1,
    X2,
}

impl Default for TriggerKey {
    fn default() -> Self {
        TriggerKey::Right
    }
}

/// 修饰键。键盘类是起手时按住的键；鼠标类是手势过程中发生的事件，
/// 每次有效移动会把鼠标类清空，与 WGestures 的 GestureModifier 语义一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Meta,
    WheelForward,
    WheelBackward,
    MiddleButtonDown,
    LeftButtonDown,
    RightButtonDown,
    X1,
    X2,
}

impl Modifier {
    /// 位掩码里的位，平台用它判断要不要放行某个修饰键。
    pub fn bit(self) -> u16 {
        1 << match self {
            Modifier::Ctrl => 0,
            Modifier::Alt => 1,
            Modifier::Shift => 2,
            Modifier::Meta => 3,
            Modifier::WheelForward => 4,
            Modifier::WheelBackward => 5,
            Modifier::MiddleButtonDown => 6,
            Modifier::LeftButtonDown => 7,
            Modifier::RightButtonDown => 8,
            Modifier::X1 => 9,
            Modifier::X2 => 10,
        }
    }

    /// 鼠标类修饰键：手势过程中发生的事件，不是起手时按住的键。
    pub fn is_mouse(self) -> bool {
        !matches!(self, Modifier::Ctrl | Modifier::Alt | Modifier::Shift | Modifier::Meta)
    }
}

/// 修饰键集合的位掩码，顺序与重复无关。
pub fn modifier_mask(modifiers: &[Modifier]) -> u16 {
    modifiers.iter().fold(0, |mask, m| mask | m.bit())
}

/// 轨迹颜色，RGBA 四个分量各 0..=255。
pub type Rgba = [u8; 4];

/// 手势名显示在屏幕的什么位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NamePosition {
    /// 屏幕底部居中
    BottomCenter,
    /// 屏幕顶部居中
    TopCenter,
    /// 屏幕正中
    Center,
    /// 跟随光标
    Cursor,
}

/// 显示相关：轨迹开关与颜色、手势名、执行后淡出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct DisplayConfig {
    /// 右键起手时是否画轨迹
    pub show_path_right: bool,
    /// 中键起手时是否画轨迹
    pub show_path_middle: bool,
    /// X1 起手时是否画轨迹
    pub show_path_x1: bool,
    /// X2 起手时是否画轨迹
    pub show_path_x2: bool,
    /// 还没识别出规则时是否继续画轨迹
    pub show_path_unrecognized: bool,
    /// 右键轨迹颜色
    pub path_color_right: Rgba,
    /// 中键轨迹颜色
    pub path_color_middle: Rgba,
    /// X1/X2 轨迹颜色
    pub path_color_x: Rgba,
    /// 未识别时的轨迹颜色
    pub path_color_unrecognized: Rgba,
    /// 是否显示手势名
    pub show_gesture_name: bool,
    /// 手势名显示位置
    pub gesture_name_position: NamePosition,
    /// 手势名整体不透明度，0.0..=1.0
    pub gesture_name_opacity: f64,
    /// 命中执行后轨迹与手势名淡出，而不是立刻消失
    pub fade_out: bool,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            show_path_right: false,
            show_path_middle: false,
            show_path_x1: false,
            show_path_x2: false,
            // WGestures 没识别出规则时也画（用备选颜色），plist 里没有对应开关
            show_path_unrecognized: true,
            path_color_right: [39, 217, 248, 255],
            path_color_middle: [45, 221, 0, 255],
            path_color_x: [255, 128, 64, 255],
            path_color_unrecognized: [102, 121, 153, 255],
            show_gesture_name: true,
            gesture_name_position: NamePosition::BottomCenter,
            gesture_name_opacity: 0.85,
            fade_out: true,
        }
    }
}

impl DisplayConfig {
    /// 某个起手键在当前识别状态下的轨迹颜色；None 表示不画。
    pub fn trail(&self, trigger: TriggerKey, recognized: bool) -> Option<Rgba> {
        let enabled = match trigger {
            TriggerKey::Right => self.show_path_right,
            TriggerKey::Middle => self.show_path_middle,
            TriggerKey::X1 => self.show_path_x1,
            TriggerKey::X2 => self.show_path_x2,
        };
        if !enabled || (!recognized && !self.show_path_unrecognized) {
            return None;
        }
        Some(if recognized {
            match trigger {
                TriggerKey::Right => self.path_color_right,
                TriggerKey::Middle => self.path_color_middle,
                TriggerKey::X1 | TriggerKey::X2 => self.path_color_x,
            }
        } else {
            self.path_color_unrecognized
        })
    }
}

/// 关闭的开关不写进配置文件：旧配置读进来是关，保存时也不多一行。
fn is_false(value: &bool) -> bool {
    !*value
}

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// 设置界面外观。只影响设置窗口，不改变常驻进程的手势行为。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiTheme {
    /// 跟随 Windows 的应用主题。
    #[default]
    System,
    Light,
    Dark,
}

impl UiTheme {
    /// 默认值不写入配置，保证旧配置和默认配置的文本输出保持不变。
    pub fn is_system(&self) -> bool {
        *self == Self::System
    }
}

/// 通用选项：暂停/继续快捷键、开机自动运行与设置界面外观。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GeneralConfig {
    /// 暂停/继续快捷键，按下顺序即组合键；空表示不设。
    pub pause_resume_hotkey: Vec<String>,
    /// 开机自动运行
    pub auto_start: bool,
    /// 开机自启时以管理员身份运行（改用计划任务，登录时不弹 UAC）；只在开机自动运行打开时有意义。
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_start_elevated: bool,
    /// 整体禁用手势的应用：可执行文件名，忽略大小写；空表示不启用。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_apps: Vec<String>,
    /// 启动时自动检查 GitHub 正式 Release（默认开启；关闭后不写这一行，旧配置读作开启）
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub check_updates: bool,
    /// 设置界面外观；默认跟随系统，不写入 TOML。
    #[serde(default, skip_serializing_if = "UiTheme::is_system")]
    pub ui_theme: UiTheme,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            pause_resume_hotkey: vec!["ctrl".into(), "shift".into(), "alt".into(), "w".into()],
            auto_start: false,
            auto_start_elevated: false,
            disabled_apps: Vec::new(),
            check_updates: true,
            ui_theme: UiTheme::System,
        }
    }
}

/// 按应用匹配：写了的字段都要满足（AND），没写的字段不限；全空等同于全局。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AppRule {
    /// 可执行文件完整路径，忽略大小写精确匹配；写了它就只认这一个文件，同名不同目录的程序分得开
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// 进程名（Windows 取可执行文件名），忽略大小写精确匹配
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Wayland app_id 或桌面文件 ID，忽略大小写精确匹配
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    /// 窗口标题，忽略大小写子串匹配
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// 平台提供的当前窗口信息；哪个字段有值由平台决定（Windows 填 process，Wayland 填 app_id）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub path: Option<String>,
    pub process: Option<String>,
    pub app_id: Option<String>,
    pub title: Option<String>,
}

impl AppRule {
    pub fn matches(&self, window: &WindowInfo) -> bool {
        fn exact(rule: &Option<String>, value: &Option<String>) -> bool {
            match (rule, value) {
                (None, _) => true,
                (Some(r), Some(v)) => r.eq_ignore_ascii_case(v),
                (Some(_), None) => false,
            }
        }
        fn contains(rule: &Option<String>, value: &Option<String>) -> bool {
            match (rule, value) {
                (None, _) => true,
                (Some(r), Some(v)) => v.to_lowercase().contains(&r.to_lowercase()),
                (Some(_), None) => false,
            }
        }
        exact(&self.path, &window.path)
            && exact(&self.process, &window.process)
            && exact(&self.app_id, &window.app_id)
            && contains(&self.title, &window.title)
    }
}

/// 整体禁用手势的名单里有没有这个进程名；按可执行文件名忽略大小写比较。
///
/// 名单里的应用不匹配任何规则（包括只对这个应用生效的规则）；拿不到进程名时不算命中。
pub fn app_disabled(disabled_apps: &[String], process: Option<&str>) -> bool {
    process.is_some_and(|name| disabled_apps.iter().any(|app| app.eq_ignore_ascii_case(name)))
}

/// 按窗口整体判断是否禁用：进程名、Wayland app_id、可执行文件 basename 任一命中即禁用。
/// Windows 上 app_id 通常为 None，行为与只查 process 一致；Wayland 下用户填 app_id 或程序名都能命中。
pub fn window_app_disabled(disabled_apps: &[String], window: &WindowInfo) -> bool {
    if app_disabled(disabled_apps, window.process.as_deref())
        || app_disabled(disabled_apps, window.app_id.as_deref())
    {
        return true;
    }
    let file_name = window
        .path
        .as_deref()
        .and_then(|path| std::path::Path::new(path).file_name())
        .and_then(|name| name.to_str());
    app_disabled(disabled_apps, file_name)
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Config, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("配置一定可序列化")
    }

    /// 把旧的按应用规则搬进场景。
    ///
    /// 只有「已启用且只挂这一条相同匹配」的场景才能直接复用：复用多匹配场景会把
    /// 单应用限制悄悄扩成整组程序，复用的场景若已停用会把原本生效的规则变成不触发。
    /// 其余情况新建一个只含该匹配的场景，行为与旧配置一致，且重复迁移结果不变。
    pub fn migrate_legacy_apps(&mut self) {
        let mut gestures = std::mem::take(&mut self.gestures);
        let mut scenes = std::mem::take(&mut self.scenes);
        for rule in &mut gestures {
            // 场景和按应用匹配同时写了：不替用户做决定，留给保存时的校验报错
            if rule.scene.is_some() {
                continue;
            }
            let Some(app) = rule.app.take() else { continue };
            let id = match scenes.iter().find(|scene| {
                scene.enabled && scene.matches.len() == 1 && same_matcher(&scene.matches[0], &app)
            }) {
                Some(scene) => scene.id.clone(),
                None => {
                    let id = free_scene_id(&scenes, &app);
                    scenes.push(Scene { id: id.clone(), name: scene_label(&app), enabled: true, matches: vec![app] });
                    id
                }
            };
            rule.scene = Some(id);
        }
        self.gestures = gestures;
        self.scenes = scenes;
    }

    /// 规则的作用范围对当前窗口是否命中；命中时返回分档（完整路径 2、其余按应用 1、全局 0）。
    fn scope_rank(&self, rule: &GestureRule, window: &WindowInfo) -> Option<u8> {
        if let Some(id) = &rule.scene {
            let scene = self.scenes.iter().find(|scene| &scene.id == id)?;
            if !scene.enabled {
                return None;
            }
            return scene
                .matches
                .iter()
                .filter(|app| app.matches(window))
                .map(|app| if app.path.is_some() { 2 } else { 1 })
                .max();
        }
        match &rule.app {
            Some(app) => app.matches(window).then(|| if app.path.is_some() { 2 } else { 1 }),
            None => Some(0),
        }
    }

    /// 配置里用到的起手键，去重后按固定顺序返回；平台据此决定要捕获哪些鼠标键。
    pub fn triggers(&self) -> Vec<TriggerKey> {
        let mut found = Vec::new();
        for rule in &self.gestures {
            if !rule.enabled {
                continue;
            }
            // 场景不存在或已关掉：规则不会触发，也不占起手键
            if rule
                .scene
                .as_ref()
                .is_some_and(|id| !self.scenes.iter().any(|scene| &scene.id == id && scene.enabled))
            {
                continue;
            }
            if !found.contains(&rule.trigger) {
                found.push(rule.trigger);
            }
        }
        found
    }

    /// 找出该触发的手势：起手键与修饰键集合必须相同、窗口要匹配、按应用规则优先、方向差异最少；
    /// 仍然并列时视为歧义，返回 `None`（宁可不动也不错触）。
    pub fn lookup(
        &self,
        stroke: &[Direction],
        modifiers: &[Modifier],
        trigger: TriggerKey,
        window: &WindowInfo,
    ) -> Option<&GestureRule> {
        if window_app_disabled(&self.general.disabled_apps, window) {
            return None;
        }
        let mask = modifier_mask(modifiers);
        let mut best: Option<((u8, usize), &GestureRule)> = None;
        let mut ambiguous = false;
        for rule in &self.gestures {
            if !rule.enabled || rule.trigger != trigger || modifier_mask(&rule.modifiers) != mask {
                continue;
            }
            let Some(rank) = self.scope_rank(rule, window) else {
                continue;
            };
            let Some(d) = diff(stroke, &rule.stroke) else {
                continue;
            };
            if d > self.recognizer.fuzz {
                continue;
            }
            // 按命中的那条匹配里写没写完整路径分三档：路径规则先于进程名规则，进程名规则先于全局
            let key = (rank, d);
            match best {
                None => best = Some((key, rule)),
                Some((k, _)) if better(key, k) => {
                    best = Some((key, rule));
                    ambiguous = false;
                }
                Some((k, _)) if k == key => ambiguous = true,
                Some(_) => {}
            }
        }
        if ambiguous {
            None
        } else {
            best.map(|(_, rule)| rule)
        }
    }
}

/// 两条匹配会不会命中同一个窗口：路径、进程名、应用 ID 三个精确字段里两边都写了就必须相等；
/// 标题是包含匹配，只有两段标题有一方包含另一方时才可能出现在同一个窗口标题里。
/// 互不相干的标题放行：真撞上了运行时仍然并列不触发，这里不提前拦。
pub fn matchers_overlap(a: &AppRule, b: &AppRule) -> bool {
    fn clash(x: &Option<String>, y: &Option<String>) -> bool {
        matches!((x, y), (Some(x), Some(y)) if !x.eq_ignore_ascii_case(y))
    }
    fn titles_can_coexist(x: &Option<String>, y: &Option<String>) -> bool {
        match (x, y) {
            (Some(x), Some(y)) => {
                let (x, y) = (x.to_lowercase(), y.to_lowercase());
                x.contains(&y) || y.contains(&x)
            }
            _ => true,
        }
    }
    !clash(&a.path, &b.path)
        && !clash(&a.process, &b.process)
        && !clash(&a.app_id, &b.app_id)
        && titles_can_coexist(&a.title, &b.title)
}

/// 两条匹配是不是同一条：匹配本身忽略大小写，大小写不同的写法不该拆成两个场景。
pub fn same_matcher(a: &AppRule, b: &AppRule) -> bool {
    fn same(x: &Option<String>, y: &Option<String>) -> bool {
        match (x, y) {
            (None, None) => true,
            (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
            _ => false,
        }
    }
    same(&a.path, &b.path) && same(&a.process, &b.process) && same(&a.app_id, &b.app_id) && same(&a.title, &b.title)
}

/// 场景的显示名：进程名、路径里的文件名、应用 ID、标题，写了哪个用哪个。
fn scene_label(app: &AppRule) -> String {
    app.process
        .clone()
        .or_else(|| app.path.as_deref().map(file_name))
        .or_else(|| app.app_id.clone())
        .or_else(|| app.title.clone())
        .unwrap_or_default()
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// 新场景的 id：显示名去掉扩展名后只留小写字母数字与连字符，撞名就加序号。
fn free_scene_id(scenes: &[Scene], app: &AppRule) -> String {
    let label = scene_label(app);
    let stem = label.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(&label);
    let mut base: String = stem
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while base.contains("--") {
        base = base.replace("--", "-");
    }
    let base = base.trim_matches('-');
    let base = if base.is_empty() { "scene" } else { base };
    let mut id = base.to_string();
    let mut serial = 1;
    while scenes.iter().any(|scene| scene.id == id) {
        serial += 1;
        id = format!("{base}-{serial}");
    }
    id
}

/// 候选 a 是否严格优于 b：按应用规则的分档优先，其次方向差异更少。
fn better(a: (u8, usize), b: (u8, usize)) -> bool {
    a.0 > b.0 || (a.0 == b.0 && a.1 < b.1)
}

/// 配置的 JSON Schema，供编辑器校验与设置界面使用。
pub fn json_schema() -> String {
    serde_json::to_string_pretty(&schemars::schema_for!(Config)).expect("JSON Schema 一定可序列化")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::WindowOp;
    use Direction::*;

    const CONFIG: &str = r#"
[recognizer]
min_segment_px = 24.0
fuzz = 1

[[gestures]]
stroke = ["E", "S"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E", "S"]
modifiers = ["ctrl"]
action = { type = "keys", sequence = ["ctrl", "w"] }

[[gestures]]
stroke = ["W"]
app = { process = "Chrome.exe" }
action = { type = "shell", command = "echo hi" }
"#;

    fn config() -> Config {
        Config::from_toml(CONFIG).unwrap()
    }

    #[test]
    fn toml_round_trip() {
        let parsed = config();
        assert_eq!(parsed.recognizer.min_segment_px, 24.0);
        assert_eq!(parsed.gestures.len(), 3);
        let again = Config::from_toml(&parsed.to_toml()).unwrap();
        assert_eq!(parsed, again);
    }

    #[test]
    fn missing_sections_use_defaults() {
        let cfg = Config::from_toml("").unwrap();
        assert_eq!(
            cfg,
            Config {
                scenes: vec![],
                hot_corners: ScreenCorners::default(),
                rub_edges: ScreenEdges::default(),
                recognizer: RecognizerConfig::default(),
                display: DisplayConfig::default(),
                general: GeneralConfig::default(),
                gestures: vec![],
            }
        );
        // 默认不启用起始停留超时，已有配置的行为不变
        assert_eq!(cfg.recognizer.initial_stay_timeout_ms, 0);
    }

    #[test]
    fn a_disabled_app_matches_no_rule() {
        let mut cfg = config();
        cfg.general.disabled_apps = vec!["Game.EXE".into()];
        let game = WindowInfo { process: Some("game.exe".into()), ..Default::default() };
        assert!(cfg.lookup(&[E, S], &[], TriggerKey::Right, &game).is_none());
        // 只对这个应用生效的规则同样不触发
        cfg.general.disabled_apps = vec!["chrome.exe".into()];
        let chrome = WindowInfo { process: Some("Chrome.EXE".into()), ..Default::default() };
        assert!(cfg.lookup(&[W], &[], TriggerKey::Right, &chrome).is_none());
    }

    #[test]
    fn apps_outside_the_list_still_match() {
        let mut cfg = config();
        cfg.general.disabled_apps = vec!["game.exe".into()];
        let chrome = WindowInfo { process: Some("chrome.exe".into()), ..Default::default() };
        assert!(cfg.lookup(&[E, S], &[], TriggerKey::Right, &chrome).is_some());
        // 拿不到进程名时照常匹配，不因为查不到就整体禁掉
        assert!(cfg.lookup(&[E, S], &[], TriggerKey::Right, &WindowInfo::default()).is_some());
    }

    #[test]
    fn an_empty_list_behaves_exactly_as_before() {
        // 旧配置里没有这个字段：解析出来是空名单，往返也不多写一段
        let parsed = config();
        assert!(parsed.general.disabled_apps.is_empty());
        assert!(!parsed.to_toml().contains("disabled_apps"));
        assert_eq!(Config::from_toml(&parsed.to_toml()).unwrap(), parsed);
        let chrome = WindowInfo { process: Some("chrome.exe".into()), ..Default::default() };
        assert!(parsed.lookup(&[W], &[], TriggerKey::Right, &chrome).is_some());
    }

    #[test]
    fn modifiers_select_a_different_gesture() {
        let cfg = config();
        let window = WindowInfo::default();
        let plain = cfg.lookup(&[E, S], &[], TriggerKey::Right, &window).unwrap();
        assert_eq!(plain.action, Action::Window { op: WindowOp::Close });
        let with_ctrl = cfg
            .lookup(&[E, S], &[Modifier::Ctrl], TriggerKey::Right, &window)
            .unwrap();
        assert_eq!(
            with_ctrl.action,
            Action::Keys {
                sequence: crate::action::KeySequence::Chord(vec!["ctrl".into(), "w".into()])
            }
        );
        // 集合顺序无关；多按一个键不会落到只有 Ctrl 的规则上
        assert!(cfg
            .lookup(
                &[E, S],
                &[Modifier::Shift, Modifier::Ctrl],
                TriggerKey::Right,
                &window
            )
            .is_none());
    }

    #[test]
    fn fuzzy_match_tolerates_a_few_direction_differences() {
        let cfg = config();
        let window = WindowInfo::default();
        // [E, W] 与 [E, S] 差 1 个方向，fuzz = 1 时命中
        let hit = cfg.lookup(&[E, W], &[], TriggerKey::Right, &window).unwrap();
        assert_eq!(hit.action, Action::Window { op: WindowOp::Close });
        // 差 2 个方向不命中
        assert!(cfg.lookup(&[N, W], &[], TriggerKey::Right, &window).is_none());
        // 长度不同不命中
        assert!(cfg.lookup(&[E], &[], TriggerKey::Right, &window).is_none());
    }

    #[test]
    fn app_rules_match_process_app_id_and_title() {
        let rule = AppRule {
            process: Some("Chrome.exe".into()),
            app_id: None,
            title: Some("文档".into()),
            path: None,
        };
        let window = WindowInfo {
            process: Some("chrome.EXE".into()),
            app_id: None,
            title: Some("我的文档 - Chrome".into()),
            path: None,
        };
        assert!(rule.matches(&window));
        // 标题不含关键字
        let other = WindowInfo {
            title: Some("首页".into()),
            ..window.clone()
        };
        assert!(!rule.matches(&other));
        // 规则要的字段窗口没提供，不算匹配
        let no_process = WindowInfo {
            process: None,
            ..window.clone()
        };
        assert!(!rule.matches(&no_process));
        // 全空规则等同全局
        assert!(AppRule::default().matches(&WindowInfo::default()));
    }

    #[test]
    fn app_scoped_rule_beats_global_rule() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E", "S"]
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E", "S"]
app = { app_id = "firefox" }
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let firefox = WindowInfo {
            app_id: Some("firefox".into()),
            ..Default::default()
        };
        let other = WindowInfo {
            app_id: Some("nautilus".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.lookup(&[E, S], &[], TriggerKey::Right, &firefox)
                .unwrap()
                .action,
            Action::Window { op: WindowOp::Close }
        );
        assert_eq!(
            cfg.lookup(&[E, S], &[], TriggerKey::Right, &other)
                .unwrap()
                .action,
            Action::Window { op: WindowOp::Minimize }
        );
    }

    #[test]
    fn a_path_rule_only_matches_that_exact_file() {
        let rule = AppRule { path: Some(r"C:\Program Files\App\thing.exe".into()), ..Default::default() };
        let same = WindowInfo {
            path: Some(r"c:\program files\app\THING.EXE".into()),
            process: Some("thing.exe".into()),
            ..Default::default()
        };
        assert!(rule.matches(&same));
        // 同名不同目录：路径对不上就不匹配
        let elsewhere = WindowInfo {
            path: Some(r"D:\Other\thing.exe".into()),
            process: Some("thing.exe".into()),
            ..Default::default()
        };
        assert!(!rule.matches(&elsewhere));
        // 规则要路径、窗口给不出路径：不算匹配
        assert!(!rule.matches(&WindowInfo { process: Some("thing.exe".into()), ..Default::default() }));
    }

    #[test]
    fn a_path_rule_wins_and_the_process_name_rule_stays_as_fallback() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
app = { process = "thing.exe" }
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E"]
app = { path = 'D:\Other\thing.exe' }
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        // 两个目录下的同名程序：路径规则只管它自己那个
        let other = WindowInfo {
            path: Some(r"D:\Other\thing.exe".into()),
            process: Some("thing.exe".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &other).unwrap().action,
            Action::Window { op: WindowOp::Close }
        );
        // 路径对不上就回退到进程名规则，老配置照常生效
        let here = WindowInfo {
            path: Some(r"C:\Program Files\App\thing.exe".into()),
            process: Some("thing.exe".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &here).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
        // 窗口给不出路径时也只有进程名规则命中
        let bare = WindowInfo { process: Some("thing.exe".into()), ..Default::default() };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &bare).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
    }

    const SCENES: &str = r#"
[[scenes]]
id = "browsers"
name = "浏览器"
match = [{ process = "chrome.exe" }, { process = "msedge.exe" }]

[[gestures]]
scene = "browsers"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E"]
action = { type = "window", op = "minimize" }
"#;

    #[test]
    fn any_matcher_in_a_scene_hits() {
        let cfg = Config::from_toml(SCENES).unwrap();
        for process in ["chrome.exe", "MSEDGE.EXE"] {
            let window = WindowInfo { process: Some(process.into()), ..Default::default() };
            assert_eq!(
                cfg.lookup(&[E], &[], TriggerKey::Right, &window).unwrap().action,
                Action::Window { op: WindowOp::Close },
                "{process}"
            );
        }
        // 两条匹配都不沾边：回落到全局规则
        let other = WindowInfo { process: Some("notepad.exe".into()), ..Default::default() };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &other).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
    }

    #[test]
    fn a_path_matcher_outranks_a_process_matcher() {
        let cfg = Config::from_toml(
            r#"
[[scenes]]
id = "any"
match = [{ process = "thing.exe" }]

[[scenes]]
id = "exact"
match = [{ path = 'D:\Other\thing.exe' }]

[[gestures]]
scene = "any"
stroke = ["E"]
action = { type = "window", op = "minimize" }

[[gestures]]
scene = "exact"
stroke = ["E"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let other = WindowInfo {
            path: Some(r"D:\Other\thing.exe".into()),
            process: Some("thing.exe".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &other).unwrap().action,
            Action::Window { op: WindowOp::Close }
        );
        // 路径对不上就只有进程名那条命中
        let here = WindowInfo {
            path: Some(r"C:\Program Files\App\thing.exe".into()),
            process: Some("thing.exe".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &here).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
    }

    #[test]
    fn a_disabled_scene_falls_back_to_the_global_rule() {
        let mut cfg = Config::from_toml(SCENES).unwrap();
        cfg.scenes[0].enabled = false;
        let chrome = WindowInfo { process: Some("chrome.exe".into()), ..Default::default() };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &chrome).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
        // 关掉的场景不占起手键：把它改成中键起手，配置里仍然只有右键
        cfg.gestures[0].trigger = TriggerKey::Middle;
        assert_eq!(cfg.triggers(), vec![TriggerKey::Right]);
    }

    #[test]
    fn two_scenes_hitting_the_same_process_do_not_fire() {
        let cfg = Config::from_toml(
            r#"
[[scenes]]
id = "one"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "two"
match = [{ process = "CHROME.EXE" }]

[[gestures]]
scene = "one"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
scene = "two"
stroke = ["E"]
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        let chrome = WindowInfo { process: Some("chrome.exe".into()), ..Default::default() };
        assert!(cfg.lookup(&[E], &[], TriggerKey::Right, &chrome).is_none());
    }

    #[test]
    fn legacy_app_rules_and_scenes_coexist() {
        let cfg = Config::from_toml(
            r#"
[[scenes]]
id = "exact"
match = [{ path = 'D:\Other\thing.exe' }]

[[gestures]]
stroke = ["E"]
app = { process = "thing.exe" }
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E"]
scene = "exact"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let other = WindowInfo {
            path: Some(r"D:\Other\thing.exe".into()),
            process: Some("thing.exe".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &other).unwrap().action,
            Action::Window { op: WindowOp::Close }
        );
        // 没有场景的旧规则照常按进程名命中
        let bare = WindowInfo { process: Some("thing.exe".into()), ..Default::default() };
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &bare).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
    }

    #[test]
    fn migration_moves_app_rules_into_scenes() {
        let mut cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
app = { process = "Chrome.exe" }
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["W"]
app = { process = "chrome.EXE" }
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["N"]
app = { path = 'C:\Windows\explorer.exe' }
action = { type = "window", op = "maximize" }

[[gestures]]
stroke = ["S"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let before = cfg.clone();
        cfg.migrate_legacy_apps();
        // 同一条匹配（忽略大小写不同写法也算同一条）共用一个场景
        assert_eq!(cfg.scenes.len(), 2);
        assert_eq!(cfg.scenes[0].id, "chrome");
        assert_eq!(cfg.scenes[0].name, "Chrome.exe");
        assert_eq!(cfg.scenes[1].id, "explorer");
        assert_eq!(cfg.gestures[0].scene.as_deref(), Some("chrome"));
        assert_eq!(cfg.gestures[1].scene.as_deref(), Some("chrome"));
        assert_eq!(cfg.gestures[2].scene.as_deref(), Some("explorer"));
        assert_eq!(cfg.gestures[3].scene, None);
        assert!(cfg.gestures.iter().all(|rule| rule.app.is_none()));
        // 迁移不改变行为
        for process in ["chrome.exe", "explorer.exe", "notepad.exe"] {
            let window = WindowInfo { process: Some(process.into()), ..Default::default() };
            for stroke in [[E], [W], [N], [S]] {
                assert_eq!(
                    before.lookup(&stroke, &[], TriggerKey::Right, &window).map(|rule| rule.action.clone()),
                    cfg.lookup(&stroke, &[], TriggerKey::Right, &window).map(|rule| rule.action.clone()),
                    "{process} {stroke:?}"
                );
            }
        }
        // 迁移后写盘不再带 app 字段，旧文件还能读回来
        let text = cfg.to_toml();
        assert!(!text.contains("app = "), "{text}");
        assert_eq!(Config::from_toml(&text).unwrap(), cfg);
    }

    #[test]
    fn migration_never_widens_single_app_scope_and_is_idempotent() {
        // 场景已经挂了 one.exe 和 two.exe；旧规则只限 one.exe：迁移不能把它并进多匹配场景而扩权
        let mut cfg = Config::from_toml(
            r#"
[[scenes]]
id = "one"
name = "one.exe"
match = [{ process = "one.exe" }, { process = "two.exe" }]

[[gestures]]
stroke = ["E"]
app = { process = "one.exe" }
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        cfg.migrate_legacy_apps();
        assert_eq!(cfg.gestures.len(), 1);
        assert!(cfg.gestures[0].app.is_none());
        assert_ne!(cfg.gestures[0].scene.as_deref(), Some("one"));
        let new_scene = cfg.scenes.iter().find(|scene| scene.id == cfg.gestures[0].scene.clone().unwrap()).unwrap();
        assert_eq!(new_scene.matches.len(), 1);
        assert_eq!(new_scene.matches[0].process.as_deref(), Some("one.exe"));
        let one = WindowInfo { process: Some("one.exe".into()), ..Default::default() };
        let two = WindowInfo { process: Some("two.exe".into()), ..Default::default() };
        assert!(cfg.lookup(&[E], &[], TriggerKey::Right, &one).is_some());
        assert!(cfg.lookup(&[E], &[], TriggerKey::Right, &two).is_none(), "迁移后 two.exe 不应被扩权命中");
        let once = cfg.clone();
        cfg.migrate_legacy_apps();
        assert_eq!(cfg, once, "重复迁移必须幂等");
        let text = cfg.to_toml();
        let mut reloaded = Config::from_toml(&text).unwrap();
        reloaded.migrate_legacy_apps();
        assert_eq!(reloaded, cfg, "保存再读并再次迁移后配置不变");
        assert!(reloaded.lookup(&[E], &[], TriggerKey::Right, &two).is_none());

        // 已启用且恰好只有这一条匹配的场景可以直接复用
        let mut exact = Config::from_toml(
            r#"
[[scenes]]
id = "chrome"
name = "Chrome.exe"
match = [{ process = "chrome.exe" }]

[[gestures]]
stroke = ["E"]
app = { process = "CHROME.EXE" }
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        exact.migrate_legacy_apps();
        assert_eq!(exact.scenes.len(), 1);
        assert_eq!(exact.gestures[0].scene.as_deref(), Some("chrome"));

        // 同匹配但已停用的场景不能吞掉原本启用的旧规则
        let mut disabled = Config::from_toml(
            r#"
[[scenes]]
id = "off"
enabled = false
match = [{ process = "one.exe" }]

[[gestures]]
stroke = ["E"]
app = { process = "one.exe" }
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        disabled.migrate_legacy_apps();
        assert_eq!(disabled.scenes.len(), 2);
        assert_ne!(disabled.gestures[0].scene.as_deref(), Some("off"));
        assert!(disabled.lookup(&[E], &[], TriggerKey::Right, &one).is_some());
    }

    #[test]
    fn matchers_overlap_when_a_window_can_satisfy_both() {
        let process = |name: &str| AppRule { process: Some(name.into()), ..Default::default() };
        let title = |text: &str| AppRule { title: Some(text.into()), ..Default::default() };
        let path = |value: &str| AppRule { path: Some(value.into()), ..Default::default() };
        assert!(matchers_overlap(&process("chrome.exe"), &process("CHROME.EXE")));
        // 进程名与标题：一个窗口可以同时满足
        assert!(matchers_overlap(&process("chrome.exe"), &title("文档")));
        // 路径与进程名：那个文件就可以叫这个名字
        assert!(matchers_overlap(&path(r"C:\a\thing.exe"), &process("thing.exe")));
        // 标题互不相干：不会同时出现在一个窗口标题里
        assert!(!matchers_overlap(&title("Excel"), &title("Chrome")));
        // 一方包含另一方（忽略大小写）：可能同时命中
        assert!(matchers_overlap(&title("文档"), &title("我的文档")));
        assert!(matchers_overlap(&title("Excel"), &title("excel 表格")));
        // 只有一方写了标题：窗口标题随它
        assert!(matchers_overlap(&title("文档"), &process("chrome.exe")));
        // 两个字段都写了又对不上：不可能同时命中
        assert!(!matchers_overlap(&process("chrome.exe"), &process("msedge.exe")));
        assert!(!matchers_overlap(&path(r"C:\a\x.exe"), &path(r"D:\b\x.exe")));
    }

    #[test]
    fn a_rule_with_both_scene_and_app_is_left_for_validation() {
        let mut cfg = Config::from_toml(
            r#"
[[scenes]]
id = "exact"
match = [{ process = "thing.exe" }]

[[gestures]]
scene = "exact"
app = { process = "other.exe" }
stroke = ["E"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        cfg.migrate_legacy_apps();
        // 两边都写了：迁移不替用户做决定，也不悄悄丢掉 app
        assert_eq!(cfg.scenes.len(), 1);
        assert_eq!(cfg.gestures[0].scene.as_deref(), Some("exact"));
        assert_eq!(
            cfg.gestures[0].app.as_ref().and_then(|app| app.process.clone()).as_deref(),
            Some("other.exe")
        );
    }

    #[test]
    fn ambiguous_matches_do_not_fire() {
        let cfg = Config::from_toml(
            r#"
[recognizer]
fuzz = 1

[[gestures]]
stroke = ["E", "S"]
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E", "N"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        // [E, W] 与两条规则都差 1 个方向，分不出该触发哪条
        assert!(cfg
            .lookup(&[E, W], &[], TriggerKey::Right, &WindowInfo::default())
            .is_none());
    }

    #[test]
    fn rules_default_to_the_right_button_and_can_use_other_triggers() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E"]
trigger = "x1"
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E"]
trigger = "middle"
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "音量"
action = { type = "keys", sequence = ["volume_up"] }
"#,
        )
        .unwrap();
        let window = WindowInfo::default();
        // 不写 trigger 的旧规则仍然按右键起手
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &window).unwrap().action,
            Action::Window { op: WindowOp::Close }
        );
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::X1, &window).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
        // 右键起手不会命中侧键规则
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &window).unwrap().name,
            None
        );
        let wheel = cfg
            .lookup(&[E], &[Modifier::WheelForward], TriggerKey::Middle, &window)
            .unwrap();
        assert!(wheel.execute_on_modifier);
        assert_eq!(wheel.name.as_deref(), Some("音量"));
        // 没发生滚轮事件就不命中
        assert!(cfg
            .lookup(&[E], &[], TriggerKey::Middle, &window)
            .is_none());
    }

    #[test]
    fn a_disabled_rule_never_fires_and_does_not_claim_its_trigger() {
        let cfg = Config::from_toml(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["E"]
enabled = false
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["W"]
trigger = "x1"
enabled = false
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["N"]
action = { type = "window", op = "maximize" }
"#,
        )
        .unwrap();
        let window = WindowInfo::default();
        // 关掉的规则不命中，也不再让钩子捕获它的起手键
        assert!(cfg.lookup(&[E], &[], TriggerKey::Right, &window).is_none());
        assert!(cfg.lookup(&[W], &[], TriggerKey::X1, &window).is_none());
        assert_eq!(cfg.triggers(), vec![TriggerKey::Right]);
        // 没写 enabled 的规则照常生效
        assert_eq!(
            cfg.lookup(&[N], &[], TriggerKey::Right, &window).unwrap().action,
            Action::Window { op: WindowOp::Maximize }
        );
    }

    #[test]
    fn rules_are_enabled_by_default_and_only_disabled_ones_are_written() {
        let on = Config::from_toml(
            "[[gestures]]\nstroke = [\"N\"]\naction = { type = \"window\", op = \"close\" }",
        )
        .unwrap();
        assert!(on.gestures[0].enabled);
        assert!(!on.to_toml().contains("enabled"));

        let off = Config::from_toml(
            "[[gestures]]\nstroke = [\"N\"]\nenabled = false\naction = { type = \"window\", op = \"close\" }",
        )
        .unwrap();
        assert!(!off.gestures[0].enabled);
        let text = off.to_toml();
        assert!(text.contains("enabled = false"), "{text}");
        assert_eq!(Config::from_toml(&text).unwrap(), off);
    }

    #[test]
    fn an_empty_stroke_matches_a_modifier_only_gesture() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = []
modifiers = ["left_button_down"]
action = { type = "keys", sequence = ["ctrl", "t"] }
"#,
        )
        .unwrap();
        let window = WindowInfo::default();
        assert!(cfg
            .lookup(&[], &[Modifier::LeftButtonDown], TriggerKey::Right, &window)
            .is_some());
        // 没有修饰键事件时不命中，鼠标点击照常放行
        assert!(cfg.lookup(&[], &[], TriggerKey::Right, &window).is_none());
    }

    #[test]
    fn the_effective_move_follows_the_screen_width() {
        let config = RecognizerConfig { min_segment_px: 24.0, ..Default::default() };
        // 不知道屏幕宽度就用配置值
        assert_eq!(config.effective_move(None), 24.0);
        // 2560 宽的屏幕：2.5% = 64，比配置值大
        assert_eq!(config.effective_move(Some(2560.0)), 64.0);
        // 窄屏幕：配置值是下限
        assert_eq!(config.effective_move(Some(800.0)), 24.0);
    }

    #[test]
    fn the_initial_move_matches_wgestures_default() {
        assert_eq!(RecognizerConfig::default().initial_move_px, 4.0);
    }

    #[test]
    fn display_defaults_follow_the_user_plist_and_decisions() {
        let display = DisplayConfig::default();
        // plist 里 GestureViewShowPath = false
        assert!(!display.show_path_right);
        assert!(!display.show_path_middle);
        assert!(!display.show_path_x1);
        assert!(!display.show_path_x2);
        // WGestures 没识别出规则时照画不误，用的是备选颜色
        assert!(display.show_path_unrecognized);
        // plist 里 GestureViewShowCommandName = true、手势名固定在底部居中并半透明
        assert!(display.show_gesture_name);
        assert_eq!(display.gesture_name_position, NamePosition::BottomCenter);
        assert!(display.gesture_name_opacity > 0.0 && display.gesture_name_opacity < 1.0);
        // plist 里 GestureViewFadeOut = true
        assert!(display.fade_out);
    }

    #[test]
    fn each_trigger_key_picks_its_own_trail_colour() {
        let display = DisplayConfig {
            show_path_right: true,
            show_path_middle: true,
            show_path_x1: true,
            show_path_x2: true,
            show_path_unrecognized: true,
            path_color_right: [1, 2, 3, 255],
            path_color_middle: [4, 5, 6, 255],
            path_color_x: [7, 8, 9, 255],
            path_color_unrecognized: [10, 11, 12, 255],
            ..Default::default()
        };
        assert_eq!(display.trail(TriggerKey::Right, true), Some([1, 2, 3, 255]));
        assert_eq!(display.trail(TriggerKey::Middle, true), Some([4, 5, 6, 255]));
        // X1 与 X2 共用一个颜色
        assert_eq!(display.trail(TriggerKey::X1, true), Some([7, 8, 9, 255]));
        assert_eq!(display.trail(TriggerKey::X2, true), Some([7, 8, 9, 255]));
        // 没识别出规则时用「未识别」颜色
        assert_eq!(display.trail(TriggerKey::Right, false), Some([10, 11, 12, 255]));
    }

    #[test]
    fn a_switched_off_trigger_key_draws_nothing() {
        let display = DisplayConfig { show_path_middle: false, show_path_unrecognized: true, ..Default::default() };
        assert_eq!(display.trail(TriggerKey::Middle, true), None);
        assert_eq!(display.trail(TriggerKey::Middle, false), None);
        // 未识别开关关掉时，没识别出规则就不画
        let display = DisplayConfig {
            show_path_right: true,
            show_path_unrecognized: false,
            ..Default::default()
        };
        assert!(display.trail(TriggerKey::Right, true).is_some());
        assert_eq!(display.trail(TriggerKey::Right, false), None);
    }

    #[test]
    fn the_general_defaults_do_not_enable_autostart() {
        let general = GeneralConfig::default();
        assert!(!general.auto_start);
        assert_eq!(general.pause_resume_hotkey, vec!["ctrl", "shift", "alt", "w"]);
        assert!(general.check_updates, "默认开启启动时检查更新");
    }

    #[test]
    fn update_check_switch_defaults_on_and_only_serializes_when_disabled() {
        let old = Config::from_toml("[general]\nauto_start = true\n").unwrap();
        assert!(old.general.check_updates, "旧配置读作开启");
        assert!(!old.to_toml().contains("check_updates"), "默认开启不额外写一行");
        let mut off = old.clone();
        off.general.check_updates = false;
        let text = off.to_toml();
        assert!(text.contains("check_updates = false"), "{text}");
        assert_eq!(Config::from_toml(&text).unwrap(), off);
    }

    #[test]
    fn ui_theme_defaults_to_system_and_round_trips_without_old_config_churn() {
        assert_eq!(GeneralConfig::default().ui_theme, UiTheme::System);
        let old = Config::from_toml("[general]\nauto_start = true\n").unwrap();
        assert_eq!(old.general.ui_theme, UiTheme::System);
        assert!(!old.to_toml().contains("ui_theme"), "跟随系统不写入配置");
        for (theme, text) in [(UiTheme::Light, "ui_theme = \"light\""), (UiTheme::Dark, "ui_theme = \"dark\"")] {
            let mut changed = old.clone();
            changed.general.ui_theme = theme;
            let toml = changed.to_toml();
            assert!(toml.contains(text), "{toml}");
            assert_eq!(Config::from_toml(&toml).unwrap(), changed);
        }
    }

    #[test]
    fn the_elevated_autostart_defaults_to_off_and_old_configs_keep_working() {
        assert!(!GeneralConfig::default().auto_start_elevated);
        // 旧配置里没有这个字段：照常读成关闭，往返也不多写一行
        let old = Config::from_toml("[general]\nauto_start = true\n").unwrap();
        assert!(!old.general.auto_start_elevated);
        assert!(!old.to_toml().contains("auto_start_elevated"), "{}", old.to_toml());
        // 打开后写得出来、读得回去
        let mut on = old.clone();
        on.general.auto_start_elevated = true;
        let text = on.to_toml();
        assert!(text.contains("auto_start_elevated = true"), "{text}");
        assert_eq!(Config::from_toml(&text).unwrap(), on);
    }

    #[test]
    fn a_config_without_the_new_sections_still_parses() {
        // 现有 219 条配置不带新字段：必须能解析，缺的用默认值补
        let config = Config::from_toml("[[gestures]]\nstroke = [\"N\"]\naction = { type = \"window\", op = \"maximize\" }").unwrap();
        assert_eq!(config.recognizer.initial_move_px, 4.0);
        assert!(config.recognizer.allow_diagonal);
        assert!(!config.recognizer.disable_in_fullscreen);
        assert!(!config.recognizer.enable_windows_key);
        assert_eq!(config.display, DisplayConfig::default());
        assert_eq!(config.general, GeneralConfig::default());
    }

    #[test]
    fn the_new_options_parse_from_toml() {
        let config = Config::from_toml(
            r#"
[recognizer]
initial_move_px = 6.0
allow_diagonal = false
disable_in_fullscreen = true
enable_windows_key = true

[display]
show_path_right = true
path_color_right = [255, 150, 64, 128]
gesture_name_position = "cursor"
gesture_name_opacity = 0.5
fade_out = false

[general]
pause_resume_hotkey = ["ctrl", "alt", "p"]
auto_start = true
"#,
        )
        .unwrap();
        assert_eq!(config.recognizer.initial_move_px, 6.0);
        assert!(!config.recognizer.allow_diagonal);
        assert!(config.recognizer.disable_in_fullscreen);
        assert!(config.recognizer.enable_windows_key);
        assert!(config.display.show_path_right);
        assert_eq!(config.display.path_color_right, [255, 150, 64, 128]);
        assert_eq!(config.display.gesture_name_position, NamePosition::Cursor);
        assert_eq!(config.display.gesture_name_opacity, 0.5);
        assert!(!config.display.fade_out);
        assert_eq!(config.general.pause_resume_hotkey, vec!["ctrl", "alt", "p"]);
        assert!(config.general.auto_start);
    }

    #[test]
    fn mouse_modifiers_are_flagged_and_keyboard_ones_are_not() {
        for mouse in [
            Modifier::WheelForward,
            Modifier::WheelBackward,
            Modifier::MiddleButtonDown,
            Modifier::LeftButtonDown,
            Modifier::RightButtonDown,
            Modifier::X1,
            Modifier::X2,
        ] {
            assert!(mouse.is_mouse(), "{mouse:?}");
        }
        for keyboard in [Modifier::Ctrl, Modifier::Alt, Modifier::Shift, Modifier::Meta] {
            assert!(!keyboard.is_mouse(), "{keyboard:?}");
        }
    }

    #[test]
    fn triggers_list_the_buttons_the_config_uses() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["W"]
trigger = "x2"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["N"]
trigger = "x2"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        assert_eq!(cfg.triggers(), vec![TriggerKey::Right, TriggerKey::X2]);
    }

    #[test]
    fn json_schema_is_valid_and_covers_the_model() {
        let schema = json_schema();
        let value: serde_json::Value = serde_json::from_str(&schema).unwrap();
        assert!(value["properties"]["recognizer"].is_object());
        assert!(value["properties"]["gestures"].is_object());
        assert!(value["properties"]["scenes"].is_object());
        for key in [
            "min_segment_px",
            "fuzz",
            "initial_stay_timeout_ms",
            "stay_timeout_ms",
            "initial_move_px",
            "allow_diagonal",
            "disable_in_fullscreen",
            "enable_windows_key",
            "show_path_right",
            "show_path_middle",
            "show_path_x1",
            "show_path_x2",
            "show_path_unrecognized",
            "path_color_right",
            "path_color_middle",
            "path_color_x",
            "path_color_unrecognized",
            "show_gesture_name",
            "gesture_name_position",
            "gesture_name_opacity",
            "fade_out",
            "pause_resume_hotkey",
            "auto_start",
            "auto_start_elevated",
            "check_updates",
            "ui_theme",
            "stroke",
            "modifiers",
            "trigger",
            "execute_on_modifier",
            "enabled",
            "name",
            "app",
            "scene",
            "scenes",
            "match",
            "action",
            "path",
            "process",
            "app_id",
            "title",
        ] {
            assert!(schema.contains(key), "schema 缺少 {key}");
        }
    }

    #[test]
    fn window_app_disabled_matches_app_id_and_exe_basename() {
        let disabled = vec!["firefox".to_string(), "Steam".to_string()];
        let by_app_id = WindowInfo {
            path: Some("/usr/bin/firefox".into()),
            process: Some("firefox-bin".into()),
            app_id: Some("Firefox".into()),
            title: None,
        };
        assert!(window_app_disabled(&disabled, &by_app_id));

        let by_exe_name = WindowInfo {
            path: Some("/opt/steam/Steam".into()),
            process: None,
            app_id: Some("steamwebhelper".into()),
            title: None,
        };
        assert!(window_app_disabled(&disabled, &by_exe_name));

        let allowed = WindowInfo {
            path: Some("/usr/bin/ghostty".into()),
            process: Some("ghostty".into()),
            app_id: Some("com.mitchellh.ghostty".into()),
            title: None,
        };
        assert!(!window_app_disabled(&disabled, &allowed));
    }
}
