'use strict';

const { invoke } = window.__TAURI__.core;

// ── 词表 ──────────────────────────────────────────────────────────
const ARROW = { N: '↑', NE: '↗', E: '→', SE: '↘', S: '↓', SW: '↙', W: '←', NW: '↖' };
const VEC = {
  N: [0, -1], NE: [0.7071, -0.7071], E: [1, 0], SE: [0.7071, 0.7071],
  S: [0, 1], SW: [-0.7071, 0.7071], W: [-1, 0], NW: [-0.7071, -0.7071],
};
const TRIGGERS = [['right', '右键'], ['middle', '中键'], ['x1', 'X1'], ['x2', 'X2']];
const KEY_MODS = [['ctrl', 'Ctrl'], ['alt', 'Alt'], ['shift', 'Shift'], ['meta', 'Win']];
const MOUSE_MODS = [
  ['wheel_forward', '滚轮前滚'], ['wheel_backward', '滚轮后滚'], ['left_button_down', '左键按下'],
  ['middle_button_down', '中键按下'], ['right_button_down', '右键按下'], ['x1', 'X1 按下'], ['x2', 'X2 按下'],
];
const MOD_SHORT = {
  ctrl: 'Ctrl', alt: 'Alt', shift: 'Shift', meta: 'Win', wheel_forward: '滚轮↑', wheel_backward: '滚轮↓',
  left_button_down: '左键', middle_button_down: '中键', right_button_down: '右键', x1: 'X1', x2: 'X2',
};
const WINDOW_OPS = [
  ['maximize', '最大化 / 还原'], ['minimize', '最小化'], ['close', '关闭'],
  ['top_most', '置顶 / 取消置顶'], ['show_desktop', '显示桌面'],
];
const ACTION_TYPES = [
  ['keys', '按键序列'], ['send_text', '发送文本'], ['window', '窗口操作'], ['shell', '命令行'], ['launch', '启动应用'],
  ['web_search', '网页搜索'], ['volume', '音量'], ['task_switcher', '任务切换'],
];
const POSITIONS = [['bottom_center', '底部居中'], ['top_center', '顶部居中'], ['center', '屏幕正中'], ['cursor', '跟随光标']];
const TRAIL_SWITCHES = [
  ['show_path_right', '右键'], ['show_path_middle', '中键'], ['show_path_x1', 'X1'], ['show_path_x2', 'X2'], ['show_path_unrecognized', '未识别'],
];
const TRAIL_COLORS = [
  ['path_color_right', '右键'], ['path_color_middle', '中键'], ['path_color_x', 'X 键'], ['path_color_unrecognized', '未识别'],
];
const PAGES = {
  options: { title: '选项', sub: '通用、参数与显示。改动保存后立即生效。' },
  apps: { title: '禁用应用', sub: '名单里的应用里所有手势都不触发，鼠标照常使用。' },
  gestures: { title: '手势', sub: '' },
  quickstart: { title: '快速入门', sub: '怎么划、怎么暂停、怎么改。' },
  about: { title: '关于', sub: '名称、版本、许可与配置位置。' },
};
const ICONS = {
  options: '<path d="M4 6h8M16 6h4M4 12h2M10 12h10M4 18h10M18 18h2"/><circle cx="14" cy="6" r="2"/><circle cx="8" cy="12" r="2"/><circle cx="16" cy="18" r="2"/>',
  gestures: '<path d="M4 17c4 0 4-10 8-10s4 6 8 6"/><circle cx="4" cy="17" r="1.6"/>',
  about: '<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.5v.5"/>',
  quickstart: '<path d="M4 5a2 2 0 0 1 2-2h12v16H6a2 2 0 0 0-2 2z"/><path d="M8 7h6M8 11h6"/>',
  apps: '<rect x="4" y="4" width="16" height="16" rx="3"/><path d="M9 9l6 6M15 9l-6 6"/>',
  pick: '<circle cx="12" cy="12" r="7"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4"/>',
  general: '<circle cx="12" cy="12" r="3"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1"/>',
  tune: '<path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>',
  display: '<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8M12 17v4"/>',
  search: '<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  trash: '<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13"/>',
  close: '<path d="M6 6l12 12M18 6L6 18"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V5a2 2 0 0 1 2-2h8"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  chevron: '<path d="M6 9l6 6 6-6"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.5v.5"/>',
};

// 选项页：每行对应配置里的一个字段
const OPTION_GROUPS = [
  {
    title: '通用', icon: 'general', desc: '开机启动，以及暂停手势的快捷键。',
    rows: [
      { path: 'general.auto_start', type: 'switch', title: '开机自动运行', desc: '登录 Windows 后自动启动 strokeflow。' },
      { path: 'general.auto_start_elevated', type: 'switch', title: '开机自启时以管理员身份运行', desc: () => (S.config.general.auto_start ? '登录 Windows 后以管理员身份启动 strokeflow，不弹 UAC；手动启动仍是普通权限。保存时需要一次管理员授权。' : '先打开上面的「开机自动运行」才有意义。'), disabled: () => !S.config.general.auto_start },
      { type: 'hotkey', title: '暂停/继续快捷键', desc: '按下后暂停或继续识别手势；不设就清空。' },
      { type: 'restore', title: '恢复默认手势', desc: '用出厂默认手势库覆盖当前全部手势；选项、参数与显示设置不动。' },
      { type: 'elevate', title: () => (S.elevation.state === 'elevated' ? '已以管理员身份运行' : '以管理员身份运行'), desc: () => elevateDesc() },
    ],
  },
  {
    title: '参数', icon: 'tune', desc: '什么算一次手势、什么时候放弃。',
    rows: [
      { path: 'recognizer.initial_move_px', type: 'number', step: 'any', min: 1, title: '起始移动距离（像素）', desc: '指针离开起点超过这个距离才算起手。' },
      { path: 'recognizer.initial_stay_timeout_ms', type: 'number', step: 1, min: 0, title: '起手超时（毫秒）', desc: '按下后静止这么久再移动，就还原成普通拖拽；0 表示关闭。' },
      { path: 'recognizer.stay_timeout_ms', type: 'number', step: 1, min: 0, title: '停留超时（毫秒）', desc: '手势中途静止这么久就取消这次手势；0 表示关闭。' },
      { path: 'recognizer.disable_in_fullscreen', type: 'switch', title: '全屏时自动禁用手势', desc: '全屏窗口里右键照常弹出菜单。' },
      { path: 'recognizer.allow_diagonal', type: 'switch', title: '允许使用斜线手势', desc: '关掉后只识别上下左右四个方向。' },
      { path: 'recognizer.enable_windows_key', type: 'switch', title: '启用 Windows 键触发', desc: '按住 Windows 键划动，等价于右键起手。' },
      { path: 'recognizer.min_segment_px', type: 'number', step: 'any', min: 1, title: '最小分段距离（像素）', desc: '一段方向至少要移动的像素数；实际取它与起手屏幕宽度 2.5% 的较大者。' },
      { path: 'recognizer.fuzz', type: 'number', step: 1, min: 0, title: '模糊匹配差异数', desc: '允许划出来的方向与规则不同的个数；0 表示必须完全一致。' },
    ],
  },
  {
    title: '显示', icon: 'display', desc: '轨迹与手势名称怎么画。',
    rows: [
      { type: 'trail-switches', title: '轨迹', desc: '每个起手键单独开关；未识别指还没匹配到规则时。' },
      { type: 'trail-colors', title: '轨迹颜色', desc: '点色块改颜色，滑块调不透明度；X1 与 X2 共用一个颜色。' },
      { path: 'display.show_gesture_name', type: 'switch', title: '手势名称', desc: '识别出规则时在屏幕上显示它的名称。' },
      { path: 'display.gesture_name_position', type: 'seg', options: POSITIONS, title: '手势名称位置', desc: '固定位置，或跟着光标走。' },
      { path: 'display.gesture_name_opacity', type: 'percent', title: '手势名称透明度', desc: '0% 完全透明，100% 不透明。' },
      { path: 'display.fade_out', type: 'switch', title: '执行后淡出', desc: '命中后轨迹与名称淡出，而不是立刻消失。' },
    ],
  },
];

const S = {
  config: null, saved: '', keys: [], info: null, labels: {}, elevation: { state: 'unavailable', detail: '' }, elevating: false,
  page: 'options', selected: -1, search: '', trigger: 'all',
  recording: false, recordingGesture: false, picking: false, status: '', statusKind: '', justSaved: false, issue: null, modalOk: null,
  // 录制会话：正在录的规则、录制前的样子、已经画了几笔、上一笔自动生成的助记符
  recordDraft: null, recordConflict: '',
  // 以下都是会话内的视图状态，不落盘、不进配置
  collapsed: null, sort: 'config', visible: [], renaming: -1,
  base: new Map(), touchedAt: new Map(), clock: 0,
};

// ── 小工具 ────────────────────────────────────────────────────────
const $ = (selector, root = document) => root.querySelector(selector);
const esc = (text) => String(text ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const icon = (name, size = 16) => `<svg class="icon" viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;
const read = (path) => path.split('.').reduce((value, key) => value?.[key], S.config);
const write = (path, value) => {
  const keys = path.split('.');
  const last = keys.pop();
  keys.reduce((object, key) => object[key], S.config)[last] = value;
};
const isDirty = () => JSON.stringify(S.config) !== S.saved;
const current = () => S.config.gestures[S.selected];
const prettyKey = (name) => ({ ctrl: 'Ctrl', alt: 'Alt', shift: 'Shift', win: 'Win' }[name] ?? (name.length === 1 ? name.toUpperCase() : name));
const hex = (n) => n.toString(16).padStart(2, '0');
const strokeText = (stroke) => (stroke.length ? stroke.map((dir) => ARROW[dir]).join(' ') : '不移动');
// 旧配置里直接写在规则上的按应用匹配（后端读入时已搬进场景，这里只兜底）
const appKey = (rule) => (rule.app ? rule.app.path || rule.app.process || rule.app.app_id || rule.app.title : '');
const sceneOf = (rule) => (rule && rule.scene ? S.config.scenes.find((scene) => scene.id === rule.scene) : null);
const groupKey = (rule) => rule.scene || appKey(rule);
const groupLabel = (rule) => {
  const scene = sceneOf(rule);
  return (scene && (scene.name || scene.id)) || appKey(rule) || '全局';
};
const matcherText = (app) => app.path || app.process || app.app_id || app.title || '空匹配';
const sceneSummary = (scene) => scene.match.map(matcherText).join(' · ');
// 路径 → 可读的应用名；后端读版本信息，读不到就用文件名
async function loadLabels(config) {
  const paths = [...new Set([
    ...config.gestures.map((rule) => rule.app && rule.app.path),
    ...config.scenes.flatMap((scene) => scene.match.map((app) => app.path)),
  ].filter(Boolean))];
  const entries = await Promise.all(paths.map(async (path) => [path, await invoke('app_label', { path })]));
  return Object.fromEntries(entries);
}
const chordsOf = (sequence) => (Array.isArray(sequence[0]) ? sequence : [sequence]);
const parseChord = (text) => text.split(/[s+,]+/).map((part) => part.trim().toLowerCase()).filter(Boolean);
const setChords = (rule, chords) => { rule.action.sequence = chords.length === 1 ? chords[0] : chords; };
// 名单输入：逗号或换行分隔；没带路径的条目再按空白拆开；一律只取可执行文件名，匹配按文件名比
const parseList = (text) => text
  .split(/[,，\n]+/)
  .flatMap((part) => (part.trim().match(/[\\/]/) ? [part.trim()] : part.trim().split(/\s+/)))
  .map((part) => part.split(/[\\/]/).pop())
  .filter(Boolean);

// ── 手势页：找、改、局部更新 ────────────────────────────────────
const SORTS = [['config', '配置顺序'], ['name', '名称'], ['dir', '方向'], ['recent', '最近修改']];
const DIR_WORDS = { N: '上', NE: '右上', E: '右', SE: '右下', S: '下', SW: '左下', W: '左', NW: '左上' };
const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

// 搜索串：名称、方向（箭头与中文词）、起手键、修饰键、动作、应用名；搜的时候只做 includes
function searchText(rule) {
  return [
    rule.name || '', strokeText(rule.stroke), rule.stroke.map((dir) => `${dir} ${DIR_WORDS[dir]}`).join(' '),
    TRIGGERS.find(([value]) => value === rule.trigger)?.[1] ?? '',
    rule.modifiers.map((modifier) => MOD_SHORT[modifier] ?? modifier).join(' '),
    rule.execute_on_modifier ? '即执' : '',
    groupLabel(rule), sceneOf(rule) ? sceneSummary(sceneOf(rule)) : appKey(rule), actionText(rule),
  ].join(' ').toLowerCase();
}

// 命中的子串包 <mark>；先按原文切段再转义，免得把转义实体切开
function mark(text, query) {
  const value = String(text ?? '');
  if (!query) return esc(value);
  const lower = value.toLowerCase();
  let html = '';
  let at = 0;
  for (let hit = lower.indexOf(query); hit !== -1; hit = lower.indexOf(query, at)) {
    html += esc(value.slice(at, hit)) + '<mark>' + esc(value.slice(hit, hit + query.length)) + '</mark>';
    at = hit + query.length;
  }
  return html + esc(value.slice(at));
}

// 触发一次入场过渡：先落到起点，再交给 transition；anim 只在动画期间挂 will-change
function enter(el, cls = 'swap') {
  if (!el || reducedMotion()) return;
  el.classList.add(cls, 'anim');
  void el.offsetWidth;
  el.classList.remove(cls);
  clearTimeout(el.animTimer);
  el.animTimer = setTimeout(() => el.classList.remove('anim'), 400);
}

const touch = (rule) => { if (rule) S.touchedAt.set(rule, ++S.clock); };
const isTouched = (rule) => S.base.get(rule) !== JSON.stringify(rule);
function snapshot() {
  S.base = new Map(S.config.gestures.map((rule) => [rule, JSON.stringify(rule)]));
}

// 分组内的行顺序；配置顺序就是数组顺序
function sortIndexes(indexes) {
  if (S.sort === 'config') return indexes;
  const rules = S.config.gestures;
  const compare = {
    name: (a, b) => (rules[a].name || '未命名').localeCompare(rules[b].name || '未命名', 'zh-Hans-CN'),
    dir: (a, b) => strokeText(rules[a].stroke).localeCompare(strokeText(rules[b].stroke), 'zh-Hans-CN'),
    recent: (a, b) => (S.touchedAt.get(rules[b]) ?? 0) - (S.touchedAt.get(rules[a]) ?? 0),
  }[S.sort];
  return [...indexes].sort((a, b) => compare(a, b) || a - b);
}

// 整表重绘合并到每帧一次；fade 只给搜索、筛选、换排序方式用
let listFrame = 0;
let listFade = false;
function scheduleList(fade = false) {
  listFade = listFade || fade;
  if (listFrame) return;
  listFrame = requestAnimationFrame(() => {
    listFrame = 0;
    const once = listFade;
    listFade = false;
    renderList(once);
  });
}

// 只重画这一行
function patchRow(index) {
  const row = $(`.g-row[data-index="${index}"]`);
  if (row) row.outerHTML = ruleRow(index, S.search.trim().toLowerCase());
}

// 单行改动后刷新这一行；只有「最近修改」排序下顺序会变，才整表重绘
function refreshRow(index) {
  if (S.sort === 'recent') scheduleList();
  else patchRow(index);
}

function refreshDirty() {
  for (const row of document.querySelectorAll('#g-rows .g-row')) {
    row.classList.toggle('dirty', isTouched(S.config.gestures[Number(row.dataset.index)]));
  }
}

function select(index, smooth = false) {
  const box = $('#g-rows');
  if (!box || index === S.selected) return;
  if (S.recordingGesture) {
    setStatus('正在录制手势：先保存或取消，再换规则', 'warn');
    return;
  }
  box.querySelector('.g-row.sel')?.classList.remove('sel');
  S.selected = index;
  S.issue = null;
  const row = box.querySelector(`.g-row[data-index="${index}"]`);
  if (row) {
    row.classList.add('sel');
    row.scrollIntoView({ block: 'nearest', behavior: smooth ? 'smooth' : 'auto' });
  }
  renderEditor(true);
}

function startRename(index) {
  if (index < 0 || S.renaming === index) return;
  S.renaming = index;
  patchRow(index);
  const input = $(`.g-row[data-index="${index}"] .g-rename`);
  input?.focus();
  input?.select();
}

function endRename(commit) {
  const index = S.renaming;
  if (index < 0) return;
  S.renaming = -1;
  const rule = S.config.gestures[index];
  const input = $(`.g-row[data-index="${index}"] .g-rename`);
  const name = input ? input.value.trim() : rule?.name;
  if (!rule) return;
  if (commit && (name || null) !== rule.name) {
    rule.name = name || null;
    touch(rule);
    changed();
    if (index === S.selected) {
      const field = $('#ed-name');
      if (field) field.value = rule.name || '';
      const title = $('.ed-name');
      if (title) title.textContent = rule.name || '未命名';
    }
  }
  // 开着搜索或非配置顺序时，改名会改结果与顺序
  if (S.search.trim() || S.sort !== 'config') {
    renderList();
  } else {
    patchRow(index);
    $(`.g-row[data-index="${index}"] .g-name`)?.classList.add('fresh');
  }
}

// 复制一条：深拷贝后插到原条目下面，名称加「副本」，选中新行
function copyRule(index) {
  const copy = JSON.parse(JSON.stringify(S.config.gestures[index]));
  if (copy.name && !copy.name.includes('副本')) copy.name += '副本';
  S.config.gestures.splice(index + 1, 0, copy);
  S.renaming = -1;
  S.selected = index + 1;
  touch(copy);
  changed();
  renderList();
  renderEditor();
  const row = $(`.g-row[data-index="${S.selected}"]`);
  row?.classList.add('new');
  row?.scrollIntoView({ block: 'center', behavior: 'smooth' });
}

function glyph(stroke, size = 26) {
  if (!stroke.length) {
    return `<svg class="glyph" viewBox="0 0 26 26" width="${size}" height="${size}"><circle cx="13" cy="13" r="2.4" fill="currentColor"/></svg>`;
  }
  const points = [[0, 0]];
  for (const dir of stroke) {
    const [vx, vy] = VEC[dir];
    const [x, y] = points[points.length - 1];
    points.push([x + vx, y + vy]);
  }
  const xs = points.map((p) => p[0]);
  const ys = points.map((p) => p[1]);
  const minX = Math.min(...xs), maxX = Math.max(...xs), minY = Math.min(...ys), maxY = Math.max(...ys);
  const inner = 18;
  const scale = inner / Math.max(maxX - minX, maxY - minY, 0.0001);
  const left = 4 + (inner - (maxX - minX) * scale) / 2 - minX * scale;
  const top = 4 + (inner - (maxY - minY) * scale) / 2 - minY * scale;
  const at = ([x, y]) => `${(left + x * scale).toFixed(1)},${(top + y * scale).toFixed(1)}`;
  const [startX, startY] = at(points[0]).split(',');
  return `<svg class="glyph" viewBox="0 0 26 26" width="${size}" height="${size}"><polyline points="${points.map(at).join(' ')}" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="${startX}" cy="${startY}" r="2.4" fill="currentColor"/></svg>`;
}

function actionText(rule) {
  const a = rule.action;
  switch (a.type) {
    case 'keys': return '按键 ' + chordsOf(a.sequence).map((chord) => chord.map(prettyKey).join(' + ')).join('，再 ');
    case 'send_text': return '文本 ' + a.text;
    case 'window': return '窗口 · ' + (WINDOW_OPS.find(([value]) => value === a.op)?.[1] ?? a.op);
    case 'shell': return '命令行 ' + a.command + (a.show_window ? '（显示窗口）' : '');
    case 'launch': return '启动 ' + a.command;
    case 'web_search': return '搜索 ' + a.template;
    case 'volume': return '音量';
    default: return '任务切换';
  }
}

function defaultAction(type) {
  switch (type) {
    case 'keys': return { type, sequence: ['ctrl', 'c'] };
    case 'send_text': return { type, text: '' };
    case 'window': return { type, op: 'close' };
    case 'shell': return { type, command: '', show_window: false, auto_set_working_dir: false };
    case 'launch': return { type, command: '' };
    case 'web_search': return { type, template: 'https://www.bing.com/search?q={query}' };
    case 'volume': return { type, delta: 1 };
    default: return { type: 'task_switcher' };
  }
}

function keyName(event) {
  const code = event.code;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3).toLowerCase();
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-2])$/.test(code)) return code.toLowerCase();
  return {
    ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down', Enter: 'enter', Tab: 'tab', Space: 'space',
    Backspace: 'backspace', Delete: 'delete', Home: 'home', End: 'end', PageUp: 'pageup', PageDown: 'pagedown',
    Numpad0: 'numpad0', Equal: 'oem_plus', Minus: 'oem_minus', Period: 'oem_period', BracketLeft: 'oem_4',
    Backslash: 'oem_5', BracketRight: 'oem_6', Quote: 'oem_7', MediaNextTrack: 'media_next_track',
    MediaPreviousTrack: 'media_prev_track', MediaPlayPause: 'media_play_pause',
  }[code] ?? null;
}

// ── 骨架 ──────────────────────────────────────────────────────────
function renderAll() {
  renderNav();
  renderHead();
  renderPage();
  renderBar();
}

function renderNav() {
  $('#nav').innerHTML = [['options', '选项'], ['apps', '禁用应用'], ['gestures', '手势'], ['quickstart', '快速入门'], ['about', '关于']]
    .map(([id, label]) => `<button class="nav ${S.page === id ? 'on' : ''}" data-page="${id}">${icon(id)}${label}</button>`).join('');
  $('#version').textContent = S.info ? `strokeflow ${S.info.version}` : '';
}

function renderHead() {
  $('#title').textContent = PAGES[S.page].title;
  const total = S.config.gestures.length;
  const scoped = S.config.gestures.filter((rule) => rule.scene || rule.app).length;
  $('#subtitle').textContent = S.page === 'gestures'
    ? `共 ${total} 条：全局 ${total - scoped} 条，${S.config.scenes.length} 个场景共 ${scoped} 条。选中一条在右侧编辑。`
    : PAGES[S.page].sub;
}

function renderPage() {
  const page = $('#page');
  page.className = S.page === 'gestures' ? 'fixed' : 'scroll';
  if (S.page === 'options') renderOptions(page);
  else if (S.page === 'apps') renderApps(page);
  else if (S.page === 'gestures') renderGestures(page);
  else if (S.page === 'quickstart') renderQuickStart(page);
  else renderAbout(page);
}

function renderBar() {
  const dirty = isDirty();
  const status = $('#status');
  status.textContent = S.status || (dirty ? '有未保存的更改' : '没有未保存的更改');
  status.className = S.statusKind || (dirty ? 'warn' : '');
  $('#revert').disabled = !dirty;
  $('#save').classList.toggle('primary', dirty);
  $('#restart').classList.toggle('primary', !dirty && S.justSaved);
}

function changed() {
  S.status = '';
  S.statusKind = '';
  S.justSaved = false;
  renderBar();
}

function setStatus(text, kind = '') {
  S.status = text;
  S.statusKind = kind;
  renderBar();
  const status = $('#status');
  status.classList.remove('flash');
  void status.offsetWidth;
  status.classList.add('flash');
}

let modalTimer = 0;

function openModal(title, text, ok, okLabel = '删除') {
  S.modalOk = ok;
  $('#modal-title').textContent = title;
  $('#modal-text').textContent = text;
  $('#modal-ok').textContent = okLabel;
  const modal = $('#modal');
  clearTimeout(modalTimer);
  modal.classList.remove('closing');
  modal.hidden = false;
  void modal.offsetWidth;
  modal.classList.add('open');
}

function closeModal() {
  S.modalOk = null;
  const modal = $('#modal');
  if (modal.hidden) return;
  if (reducedMotion()) {
    modal.hidden = true;
    modal.classList.remove('open');
    return;
  }
  // 动画结束后再设 hidden
  modal.classList.remove('open');
  modal.classList.add('closing');
  clearTimeout(modalTimer);
  modalTimer = setTimeout(() => {
    modal.hidden = true;
    modal.classList.remove('closing');
  }, 200);
}

// ── 选项页 ────────────────────────────────────────────────────────
function renderOptions(page) {
  page.innerHTML = OPTION_GROUPS.map((group) => `
    <section class="sec">
      <div class="sec-info">
        <div class="tile">${icon(group.icon, 17)}</div>
        <div class="sec-title">${group.title}</div>
        <div class="sec-desc">${group.desc}</div>
      </div>
      <div class="col"><div class="card">${group.rows.map(optionRow).join('')}</div></div>
    </section>`).join('');
}

function optionRow(row) {
  const title = typeof row.title === 'function' ? row.title() : row.title;
  const desc = typeof row.desc === 'function' ? row.desc() : row.desc;
  return `<div class="row${row.type === 'trail-colors' ? ' wide' : ''}"><div class="row-main"><div class="row-title">${title}</div><div class="row-desc">${desc}</div></div><div class="row-ctl">${optionControl(row)}</div></div>`;
}

function optionControl(row) {
  const value = row.path ? read(row.path) : null;
  switch (row.type) {
    case 'switch':
      return `<button class="switch ${value ? 'on' : ''}" role="switch" aria-checked="${!!value}" aria-label="${row.title}" data-act="switch" data-path="${row.path}" ${row.disabled?.() ? 'disabled' : ''}></button>`;
    case 'number':
      return `<input class="num" type="number" step="${row.step}" min="${row.min}" required value="${value}" data-path="${row.path}" data-kind="number" aria-label="${row.title}">`;
    case 'seg':
      return `<div class="seg">${row.options.map(([v, label]) => `<button class="${v === value ? 'on' : ''}" data-act="seg" data-path="${row.path}" data-value="${v}">${label}</button>`).join('')}</div>`;
    case 'percent': {
      const percent = Math.round(value * 100);
      return `<input class="range" type="range" min="0" max="100" step="1" value="${percent}" data-path="${row.path}" data-kind="percent" aria-label="${row.title}"><span class="readout" data-for="${row.path}">${percent}%</span>`;
    }
    case 'trail-switches':
      return `<div class="checks">${TRAIL_SWITCHES.map(([key, label]) => `<label class="check"><input type="checkbox" ${S.config.display[key] ? 'checked' : ''} data-path="display.${key}" data-kind="bool"><span>${label}</span></label>`).join('')}</div>`;
    case 'trail-colors':
      return `<div class="colors">${TRAIL_COLORS.map(([key, label]) => {
        const [r, g, b, a] = S.config.display[key];
        return `<div class="color"><span class="color-name">${label}</span>
          <label class="swatch" style="--c: rgba(${r},${g},${b},${(a / 255).toFixed(3)})"><input type="color" value="#${hex(r)}${hex(g)}${hex(b)}" data-path="display.${key}" data-kind="color" aria-label="${label}轨迹颜色"></label>
          <input class="range slim" type="range" min="0" max="255" step="1" value="${a}" data-path="display.${key}" data-kind="alpha" aria-label="${label}轨迹不透明度">
          <span class="readout">${a}</span></div>`;
      }).join('')}</div>`;
    case 'restore':
      return `<button class="btn danger sm" data-act="restore">恢复默认…</button>`;
    case 'elevate':
      // 等待 UAC 期间不能重复点；已提权或读不到常驻进程的状态时也不可点
      if (S.elevating) return `<button class="btn sm" data-act="elevate" disabled>正在等待 UAC 授权…</button>`;
      return `<button class="btn sm" data-act="elevate" ${S.elevation.state === 'normal' ? '' : 'disabled'}>${S.elevation.state === 'elevated' ? '已提权' : '以管理员身份运行'}</button>`;
    case 'hotkey': {
      const keys = S.config.general.pause_resume_hotkey;
      const text = S.recording ? '按下要用的组合键，Esc 取消' : keys.length ? keys.map(prettyKey).join(' + ') : '未设置';
      return `<span class="hotkey-text ${S.recording ? 'rec' : ''}">${esc(text)}</span>
        <button class="btn sm" data-act="hotkey">${S.recording ? '取消' : '录入快捷键'}</button>
        <button class="btn sm" data-act="hotkey-clear" ${keys.length ? '' : 'disabled'}>清除</button>`;
    }
  }
  return '';
}

function optionsClick(el) {
  const act = el.dataset.act;
  const path = el.dataset.path;
  if (act === 'switch') {
    write(path, !read(path));
  } else if (act === 'seg') {
    write(path, el.dataset.value);
  } else if (act === 'hotkey') {
    S.recording = !S.recording;
  } else if (act === 'restore') {
    confirmRestore();
    return;
  } else if (act === 'elevate') {
    elevate();
    return;
  } else if (act === 'hotkey-clear') {
    S.config.general.pause_resume_hotkey = [];
  } else {
    return;
  }
  changed();
  renderPage();
}

function optionsInput(target) {
  const path = target.dataset.path;
  if (!path) return;
  const kind = target.dataset.kind;
  if (kind === 'bool') {
    write(path, target.checked);
  } else if (kind === 'number') {
    write(path, target.value === '' ? NaN : Number(target.value));
  } else if (kind === 'percent') {
    write(path, Number(target.value) / 100);
    $(`[data-for="${path}"]`).textContent = target.value + '%';
  } else if (kind === 'color' || kind === 'alpha') {
    const color = read(path).slice();
    if (kind === 'color') {
      [1, 3, 5].forEach((at, index) => { color[index] = parseInt(target.value.slice(at, at + 2), 16); });
    } else {
      color[3] = Number(target.value);
    }
    write(path, color);
    const box = target.closest('.color');
    box.querySelector('.swatch').style.setProperty('--c', `rgba(${color[0]},${color[1]},${color[2]},${(color[3] / 255).toFixed(3)})`);
    box.querySelector('.readout').textContent = color[3];
  }
  changed();
}

function recordHotkey(event) {
  event.preventDefault();
  if (event.code === 'Escape') {
    S.recording = false;
    renderPage();
    return;
  }
  const modifiers = [];
  if (event.ctrlKey) modifiers.push('ctrl');
  if (event.shiftKey) modifiers.push('shift');
  if (event.altKey) modifiers.push('alt');
  if (event.metaKey) modifiers.push('win');
  const main = keyName(event);
  if (!main || modifiers.includes(main)) return;
  S.config.general.pause_resume_hotkey = [...modifiers, main];
  S.recording = false;
  changed();
  renderPage();
}

// ── 禁用应用页 ────────────────────────────────────────────────────
function renderApps(page) {
  const list = S.config.general.disabled_apps;
  page.innerHTML = `
    <section class="sec">
      <div class="sec-info">
        <div class="tile">${icon('apps', 17)}</div>
        <div class="sec-title">禁用应用</div>
        <div class="sec-desc">按可执行文件名匹配，忽略大小写。</div>
      </div>
      <div class="col"><div class="card">
        <div class="row">
          <div class="row-main"><div class="row-title">拾取窗口</div><div class="row-desc">按住右边的准星拖到目标窗口上松开，就把那个窗口所属的程序加进名单。</div></div>
          <div class="row-ctl"><button class="pick${S.picking ? ' on' : ''}" data-act="pick" aria-label="按住拖到目标窗口上松开" ${S.picking ? 'disabled' : ''}>${icon('pick', 18)}</button></div>
        </div>
        <div class="row wide">
          <div class="row-main"><div class="row-title">名单</div><div class="row-desc">${list.length ? `共 ${list.length} 个；保存后生效。` : '还没有禁用任何应用。'}</div></div>
          <div class="row-ctl"><div class="apps">${list.map((app, index) => `<span class="app-chip">${esc(app)}<button class="icon-btn danger" data-act="app-remove" data-index="${index}" aria-label="从名单里删掉 ${esc(app)}">${icon('close', 13)}</button></span>`).join('')}</div></div>
        </div>
        <div class="row">
          <div class="row-main"><div class="row-title">手动添加</div><div class="row-desc">填可执行文件名，多个用逗号隔开。</div></div>
          <div class="row-ctl"><input class="text mono" id="app-add" type="text" placeholder="chrome.exe" aria-label="可执行文件名"><button class="btn sm" data-act="app-add">添加</button></div>
        </div>
      </div></div>
    </section>`;
}

// 把进程名加进名单；已经有了就不重复加。
function addDisabledApp(name) {
  const list = S.config.general.disabled_apps;
  if (!list.some((app) => app.toLowerCase() === name.toLowerCase())) list.push(name);
}

function appsClick(el) {
  const act = el.dataset.act;
  if (act === 'app-remove') {
    S.config.general.disabled_apps.splice(Number(el.dataset.index), 1);
  } else if (act === 'app-add') {
    const names = parseList($('#app-add').value);
    if (!names.length) return;
    names.forEach(addDisabledApp);
  } else {
    return;
  }
  changed();
  renderPage();
}

// 拾取器：按下准星就开始，等后端在松手时读出光标下的窗口所属进程。
async function pickWindow(event) {
  event.preventDefault();
  S.picking = true;
  renderPage();
  try {
    const picked = await invoke('pick_window');
    if (picked.reason === 'process') {
      addDisabledApp(picked.name);
      changed();
      setStatus(`已把 ${picked.name} 加进名单，保存后生效`, 'ok');
    } else if (picked.reason === 'timeout') {
      setStatus('按住超过 15 秒没有松手，这次拾取已取消', 'warn');
    } else if (picked.reason === 'own_window') {
      setStatus('松手的位置是设置窗口自己，没有加进名单', 'warn');
    } else {
      setStatus('松手的位置没有窗口，没有加进名单', 'warn');
    }
  } catch (error) {
    setStatus(String(error), 'err');
  } finally {
    S.picking = false;
    renderPage();
  }
}

// ── 手势页 ────────────────────────────────────────────────────────
function renderGestures(page) {
  // 默认只展开「全局」；折叠状态只在内存里，不落盘
  if (!S.collapsed) S.collapsed = new Set(S.config.gestures.map(groupKey).filter(Boolean));
  page.innerHTML = `
    <div class="g-wrap">
      <div class="g-list">
        <div class="g-toolbar">
          <div class="search">${icon('search', 14)}<input id="g-search" type="search" placeholder="搜索名称、方向、起手键、修饰键、动作或应用" value="${esc(S.search)}" spellcheck="false" aria-label="搜索手势"><span class="search-count" id="g-count"></span></div>
          <button class="btn primary sm" data-act="add">${icon('plus', 13)}新增手势</button>
          <div class="g-filters">
            <div class="seg" id="g-trigger">${[['all', '全部'], ...TRIGGERS].map(([value, label]) => `<button class="${S.trigger === value ? 'on' : ''}" data-act="filter" data-value="${value}">${label}</button>`).join('')}</div>
            <div class="seg" id="g-sort">${SORTS.map(([value, label]) => `<button class="${S.sort === value ? 'on' : ''}" data-act="sort" data-value="${value}">${label}</button>`).join('')}</div>
          </div>
        </div>
        <div class="g-rows" id="g-rows" tabindex="0" aria-label="手势列表"></div>
      </div>
      <div class="g-editor" id="g-editor"></div>
    </div>`;
  renderHead();
  renderList();
  renderEditor();
}

function renderList(fade = false) {
  const box = $('#g-rows');
  if (!box) return;
  const top = box.scrollTop;
  const query = S.search.trim().toLowerCase();
  const groups = new Map();
  for (const [index, rule] of S.config.gestures.entries()) {
    if (S.trigger !== 'all' && rule.trigger !== S.trigger) continue;
    if (query && !searchText(rule).includes(query)) continue;
    const key = groupKey(rule);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(index);
  }
  const order = [...groups.keys()].sort((a, b) => (a === '' ? -1 : b === '' ? 1 : a.localeCompare(b)));
  let html = '';
  let shown = 0;
  S.visible = [];
  for (const key of order) {
    const indexes = sortIndexes(groups.get(key));
    const first = S.config.gestures[indexes[0]];
    // 搜索时命中的分组一律展开，否则搜到了也看不见
    const open = !!query || !S.collapsed?.has(key);
    shown += indexes.length;
    html += groupHeader(key, first, indexes.length, open);
    if (!open) continue;
    for (const index of indexes) {
      S.visible.push(index);
      html += ruleRow(index, query);
    }
  }
  box.innerHTML = html || '<div class="g-empty">没有匹配的手势<button class="btn sm" data-act="clear-search">清空搜索</button></div>';
  box.scrollTop = top;
  const count = $('#g-count');
  if (count) count.textContent = query || S.trigger !== 'all' ? `${shown} / ${S.config.gestures.length}` : '';
  if (fade && !reducedMotion()) {
    box.classList.remove('refresh');
    void box.offsetWidth;
    box.classList.add('refresh');
  }
}

// 分组头：场景带开关、打开所在文件夹与复制，全局分组只有标题
function groupHeader(key, rule, count, open) {
  const scene = sceneOf(rule);
  const title = groupLabel(rule);
  const summary = scene ? sceneSummary(scene) : '';
  const tools = scene ? `
      <button class="switch sm${scene.enabled ? ' on' : ''}" role="switch" aria-checked="${scene.enabled}" aria-label="启用场景 ${esc(title)}" data-act="scene-enable" data-scene="${esc(scene.id)}"></button>
      <button class="icon-btn" data-act="scene-folder" data-scene="${esc(scene.id)}" title="打开程序所在的文件夹" aria-label="打开程序所在的文件夹">${icon('folder', 15)}</button>
      <button class="icon-btn" data-act="scene-copy" data-scene="${esc(scene.id)}" title="复制这个场景的配置" aria-label="复制这个场景的配置">${icon('copy', 15)}</button>` : '';
  return `<div class="g-group${open ? '' : ' closed'}${scene && !scene.enabled ? ' off' : ''}" data-act="group" data-key="${esc(key)}">${icon('chevron', 12)}<b title="${esc(title)}">${esc(title)}</b>${summary ? `<span class="g-matches" title="${esc(summary)}">${esc(summary)}</span>` : ''}<span class="count">${count} 条</span>${tools}</div>`;
}

function ruleRow(index, query = '') {
  const rule = S.config.gestures[index];
  const badges = [];
  if (rule.trigger !== 'right') badges.push(`<span class="badge">${TRIGGERS.find(([value]) => value === rule.trigger)[1]}</span>`);
  for (const modifier of rule.modifiers) badges.push(`<span class="badge">+${MOD_SHORT[modifier] ?? modifier}</span>`);
  if (rule.execute_on_modifier) badges.push('<span class="badge">即执</span>');
  const title = S.renaming === index
    ? `<input class="text g-rename" type="text" value="${esc(rule.name || '')}" aria-label="手势名称" spellcheck="false">`
    : `<div class="g-name" title="双击改名">${mark(rule.name || '未命名', query)}</div>`;
  const scene = sceneOf(rule);
  const on = rule.enabled && (!scene || scene.enabled);
  return `<div class="g-row${index === S.selected ? ' sel' : ''}${on ? '' : ' off'}${isTouched(rule) ? ' dirty' : ''}" data-index="${index}">
    <button class="switch sm${rule.enabled ? ' on' : ''}" role="switch" aria-checked="${rule.enabled}" aria-label="启用这条手势" data-act="enable" data-index="${index}"></button>
    ${rule.stroke.length ? glyph(rule.stroke) : '<span class="g-nomove">不移动</span>'}
    <div class="g-title">${title}${badges.join('')}</div>
    <div class="g-action">${mark(actionText(rule), query)}</div>
    <button class="icon-btn" data-act="copy" data-index="${index}" title="复制一条" aria-label="复制一条">${icon('copy', 15)}</button>
    <button class="icon-btn danger" data-act="delete" data-index="${index}" title="删除" aria-label="删除">${icon('trash', 15)}</button>
  </div>`;
}

function renderEditor(animate = false) {
  const box = $('#g-editor');
  if (!box) return;
  const rule = current();
  if (!rule) {
    box.innerHTML = '<div class="ed-empty">在左侧选一条手势来编辑，<br>或点「新增手势」。</div>';
    return;
  }
  const scoped = !!rule.scene;
  box.innerHTML = `
    <div class="ed-head">
      ${glyph(rule.stroke, 38)}
      <div class="ed-title"><div class="ed-name">${esc(rule.name || '未命名')}</div><div class="ed-sub">${esc(strokeText(rule.stroke))} · ${esc(groupLabel(rule))}</div></div>
      <button class="switch ${rule.enabled ? 'on' : ''}" role="switch" aria-checked="${rule.enabled}" aria-label="启用这条手势" data-act="enable" data-index="${S.selected}"></button>
    </div>
    ${S.issue && S.issue.rule === S.selected ? `<div class="ed-error">${esc(S.issue.message)}</div>` : ''}
    ${S.recordConflict ? `<div class="ed-error">${esc(S.recordConflict)}</div>` : ''}
    <div class="ed-block">
      <div class="ed-label">方向序列</div>
      <div class="pad-wrap"><canvas id="pad"></canvas><div class="pad-result" id="pad-result">${glyph(rule.stroke, 44)}<span>${esc(strokeText(rule.stroke))}</span></div></div>
      <div class="ed-hint">${S.recordingGesture
        ? '录制中：按住要用的鼠标键（右键、中键或侧键）划出方向；按住的 Ctrl / Alt / Shift / Win，以及过程中的滚轮和其它鼠标键会一并录下。松开后可以再画，以最后一笔为准；点「保存」结束，Esc 或「取消录制」作废。'
        : rule.stroke.length
          ? '在虚线框里按住鼠标左键划动，松手后用划出来的方向替换当前序列；也可以点「录制手势」用真实的鼠标键画一遍。'
          : '还没有方向：在虚线框里按住鼠标左键划动录入，或点「录制手势」用真实的鼠标键画一遍。空方向又没有修饰键的规则会在原地点击时就触发，保存时会被拦下。'}</div>
      <div class="ed-actions">
        <button class="btn sm" data-act="record" ${S.recordingGesture ? 'disabled' : ''}>${S.recordingGesture ? '录制中…' : '录制手势'}</button>
        ${S.recordingGesture ? '<button class="btn sm" data-act="record-cancel">取消录制</button>' : ''}
        <button class="btn sm" data-act="stroke-pop" ${rule.stroke.length ? '' : 'disabled'}>删掉最后一段</button>
        <button class="btn sm" data-act="stroke-clear" ${rule.stroke.length ? '' : 'disabled'}>清空</button>
      </div>
    </div>
    <div class="ed-block">
      <label class="ed-label" for="ed-name">名称</label>
      <input class="text" id="ed-name" type="text" data-field="name" value="${esc(rule.name || '')}" placeholder="识别出来时显示在屏幕上；可不填">
    </div>
    <div class="ed-block">
      <div class="ed-label">起手键</div>
      <div class="seg">${TRIGGERS.map(([value, label]) => `<button class="${rule.trigger === value ? 'on' : ''}" data-act="trigger" data-value="${value}">${label}</button>`).join('')}</div>
    </div>
    <div class="ed-block">
      <div class="ed-label">键盘修饰键 <small>起手时按住</small></div>
      <div class="checks">${KEY_MODS.map(([value, label]) => `<label class="check"><input type="checkbox" ${rule.modifiers.includes(value) ? 'checked' : ''} data-act="mod" data-value="${value}"><span>${label}</span></label>`).join('')}</div>
      <div class="ed-label">鼠标修饰键 <small>手势过程中发生，一移动就清空</small></div>
      <div class="checks">${MOUSE_MODS.map(([value, label]) => `<label class="check"><input type="checkbox" ${rule.modifiers.includes(value) ? 'checked' : ''} data-act="mod" data-value="${value}"><span>${label}</span></label>`).join('')}</div>
      <div class="ed-inline"><span>在修饰键上执行</span><button class="switch ${rule.execute_on_modifier ? 'on' : ''}" role="switch" aria-checked="${rule.execute_on_modifier}" data-act="eom"></button></div>
      <div class="ed-hint">修饰键一到就执行，之后不再跟踪移动，松手也不会再执行一次。</div>
    </div>
    <div class="ed-block">
      <div class="ed-label">作用范围</div>
      <div class="seg"><button class="${scoped ? '' : 'on'}" data-act="scope" data-value="global">全局</button><button class="${scoped ? 'on' : ''}" data-act="scope" data-value="scene">场景</button></div>
      ${scoped ? sceneFields(rule) : '<div class="ed-hint">在所有窗口里都生效。</div>'}
    </div>
    <div class="ed-block">
      <div class="ed-label">动作</div>
      <div class="chips">${ACTION_TYPES.map(([value, label]) => `<button class="chip ${rule.action.type === value ? 'on' : ''}" data-act="atype" data-value="${value}">${label}</button>`).join('')}</div>
      ${actionFields(rule)}
    </div>
    <div class="ed-block">
      <button class="btn danger sm" data-act="delete" data-index="${S.selected}">${icon('trash', 14)}删除这条手势</button>
    </div>`;
  if (animate) enter(box, 'fade');
  drawPad();
  bindPad();
}

// 作用范围：选一个场景，再给场景加匹配；命中任意一条匹配就生效
function sceneFields(rule) {
  const scene = sceneOf(rule);
  if (!scene) {
    return '<div class="ed-hint">这条规则引用的场景已经不在了，保存会被拦下；改成全局或另选一个场景。</div>';
  }
  return `
    <label class="field"><span>场景</span><span class="path-row"><select class="text" data-field="scene">${S.config.scenes.map((item) => `<option value="${esc(item.id)}"${item.id === scene.id ? ' selected' : ''}>${esc(item.name || item.id)}</option>`).join('')}</select><button class="btn sm" data-act="scene-new">新建场景</button></span></label>
    <label class="field"><span>场景名</span><input class="text" type="text" data-field="scene-name" value="${esc(scene.name)}" placeholder="显示在分组标题上"></label>
    <div class="ed-label">匹配 <small>命中任意一条就生效</small></div>
    ${scene.match.map((app, i) => matcherRow(app, i, scene.match.length)).join('')}
    <div class="ed-actions"><button class="btn sm" data-act="match-add">添加匹配</button><button class="btn sm" data-act="match-pick">从窗口拾取</button></div>
    <div class="ed-hint">写了的字段都要满足；完整路径、进程名与应用 ID 忽略大小写精确匹配，标题是包含匹配。</div>`;
}

function matcherRow(app, i, total) {
  const label = app.path ? S.labels[app.path] || app.path : '';
  return `<div class="match" data-mi="${i}">
    <label class="field"><span>完整路径</span><span class="path-row"><input class="text mono" type="text" data-field="path" data-mi="${i}" value="${esc(app.path || '')}" placeholder="可执行文件的完整路径" spellcheck="false"><button class="btn sm" data-act="browse" data-mi="${i}">浏览…</button></span></label>
    ${app.path ? `<div class="ed-hint">应用名：${esc(label)}</div>` : ''}
    <label class="field"><span>进程名</span><input class="text" type="text" data-field="process" data-mi="${i}" value="${esc(app.process || '')}" placeholder="Windows 取可执行文件名，如 chrome.exe"></label>
    <label class="field"><span>应用 ID</span><input class="text" type="text" data-field="app_id" data-mi="${i}" value="${esc(app.app_id || '')}" placeholder="Wayland 的 app_id 或桌面文件 ID"></label>
    <label class="field"><span>窗口标题</span><input class="text" type="text" data-field="title" data-mi="${i}" value="${esc(app.title || '')}" placeholder="标题里包含这段文字的窗口"></label>
    ${total > 1 ? `<button class="icon-btn danger" data-act="match-del" data-mi="${i}" aria-label="删掉这条匹配">${icon('trash', 14)}</button>` : ''}
  </div>`;
}

function actionFields(rule) {
  const a = rule.action;
  switch (a.type) {
    case 'keys': {
      const chords = chordsOf(a.sequence);
      return `<div class="chords">${chords.map((chord, i) => `
        <div class="chord"><span class="index">${i + 1}</span>
          <input class="text mono" type="text" list="keynames" data-field="chord" data-i="${i}" value="${esc(chord.map(prettyKey).join(' + '))}" placeholder="如 ctrl + shift + t" spellcheck="false">
          ${chords.length > 1 ? `<button class="icon-btn danger" data-act="chord-del" data-i="${i}" aria-label="删掉这一段">${icon('close', 14)}</button>` : ''}
        </div>`).join('')}</div>
        <div class="ed-actions"><button class="btn sm" data-act="chord-add">添加一段</button></div>
        <div class="ed-hint">一段就是一个组合键，键名用加号或空格隔开；多段按顺序依次发送。输入时会有可用键名提示，认不出的键保存时会被拦下。</div>`;
    }
    case 'send_text':
      return `<textarea class="textarea" rows="3" required data-field="text" placeholder="要打出的文字；{sleep 毫秒} 是延时" spellcheck="false">${esc(a.text)}</textarea>
        <div class="ed-hint">原样打出一段文字，换行会发回车；{sleep 毫秒} 会在那里停一下，例如「你好{sleep 200}世界」。</div>`;
    case 'window':
      return `<div class="chips">${WINDOW_OPS.map(([value, label]) => `<button class="chip ${a.op === value ? 'on' : ''}" data-act="op" data-value="${value}">${label}</button>`).join('')}</div>`;
    case 'shell':
      return `<input class="text mono" type="text" required data-field="command" value="${esc(a.command)}" placeholder="交给 cmd.exe 执行的命令行" spellcheck="false">
        <div class="ed-inline"><span>执行完保留窗口</span><button class="switch ${a.show_window ? 'on' : ''}" role="switch" aria-checked="${a.show_window}" data-act="flag" data-value="show_window"></button></div>
        <div class="ed-inline"><span>工作目录设成目标程序所在目录</span><button class="switch ${a.auto_set_working_dir ? 'on' : ''}" role="switch" aria-checked="${a.auto_set_working_dir}" data-act="flag" data-value="auto_set_working_dir"></button></div>
        <div class="ed-hint">手势的起止点与目标窗口会通过环境变量 WG_STARTPOINT_X 等交给命令行。</div>`;
    case 'launch':
      return `<input class="text mono" type="text" required data-field="command" value="${esc(a.command)}" placeholder="可执行文件、文档或网址" spellcheck="false">
        <div class="ed-hint">用系统默认方式打开。</div>`;
    case 'web_search':
      return `<input class="text mono" type="text" required data-field="template" value="${esc(a.template)}" placeholder="https://example.com/search?q={query}" spellcheck="false">
        <div class="ed-hint">用默认浏览器打开；{query} 会换成选中的文字，选中的本身是网址就直接打开。</div>`;
    case 'volume':
      return `<label class="field"><span>每次</span><input class="num" type="number" min="1" step="1" required data-field="delta" value="${a.delta}"></label>
        <div class="ed-hint">命中时静音一次并接管滚轮：前滚加音量，后滚减音量，中键静音；滚轮每次按上面的格数调整。</div>`;
    default:
      return '<div class="ed-hint">命中后按住 Alt 并按一下 Tab，手势结束时才松开 Alt。</div>';
  }
}

function drawPad(points = []) {
  const canvas = $('#pad');
  if (!canvas) return;
  const ratio = window.devicePixelRatio || 1;
  const width = canvas.clientWidth;
  const height = canvas.clientHeight;
  if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) {
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
  }
  const ctx = canvas.getContext('2d');
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = 'rgba(255,255,255,0.07)';
  for (let x = 16; x < width; x += 16) {
    for (let y = 16; y < height; y += 16) ctx.fillRect(x, y, 1, 1);
  }
  if (points.length < 2) return;
  ctx.strokeStyle = '#909bd7';
  ctx.lineWidth = 3;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.beginPath();
  ctx.moveTo(points[0][0], points[0][1]);
  for (let i = 1; i < points.length; i++) ctx.lineTo(points[i][0], points[i][1]);
  ctx.stroke();
  ctx.fillStyle = '#ffffff';
  ctx.beginPath();
  ctx.arc(points[0][0], points[0][1], 3.5, 0, Math.PI * 2);
  ctx.fill();
}

function bindPad() {
  const canvas = $('#pad');
  if (!canvas) return;
  let points = [];
  let drawing = false;
  let lastAsk = 0;
  let busy = false;
  let again = null;
  const ask = async (commit) => {
    if (!points.length) return;
    if (busy) {
      again = commit;
      return;
    }
    busy = true;
    try {
      // 面板比屏幕小得多，分段距离按配置值封顶到 24 像素，划得动
      const segment = Math.min(Math.max(S.config.recognizer.min_segment_px || 24, 4), 24);
      const dirs = await invoke('recognize_stroke', { points, minSegmentPx: segment, allowDiagonal: S.config.recognizer.allow_diagonal });
      const result = $('#pad-result');
      if (commit && !drawing) {
        if (dirs.length) {
          const rule = current();
          rule.stroke = dirs;
          touch(rule);
          changed();
          refreshRow(S.selected);
          renderEditor();
          return;
        }
        if (result) result.innerHTML = '<span class="warn">没划出方向，保持原样</span>';
      } else if (result) {
        result.innerHTML = dirs.length ? `${glyph(dirs, 44)}<span>${esc(strokeText(dirs))}</span>` : '<span class="dim">继续划…</span>';
      }
    } catch (error) {
      setStatus(String(error), 'err');
    } finally {
      busy = false;
      if (again !== null) {
        const pending = again;
        again = null;
        ask(pending);
      }
    }
  };
  canvas.addEventListener('pointerdown', (event) => {
    if (event.button !== 0) return;
    drawing = true;
    points = [[event.offsetX, event.offsetY]];
    canvas.setPointerCapture(event.pointerId);
    drawPad(points);
  });
  canvas.addEventListener('pointermove', (event) => {
    if (!drawing) return;
    points.push([event.offsetX, event.offsetY]);
    drawPad(points);
    const now = performance.now();
    if (now - lastAsk > 90) {
      lastAsk = now;
      ask(false);
    }
  });
  canvas.addEventListener('pointerup', () => {
    if (!drawing) return;
    drawing = false;
    ask(true);
  });
  canvas.addEventListener('pointercancel', () => { drawing = false; });
  canvas.addEventListener('contextmenu', (event) => event.preventDefault());
}

function addRule() {
  S.config.gestures.push({
    stroke: [], modifiers: [], trigger: 'right', execute_on_modifier: false, enabled: true,
    name: null, app: null, scene: null, action: { type: 'keys', sequence: ['ctrl', 'c'] },
  });
  S.selected = S.config.gestures.length - 1;
  S.search = '';
  S.trigger = 'all';
  S.issue = null;
  S.renaming = -1;
  changed();
  renderGestures($('#page'));
  const row = $(`.g-row[data-index="${S.selected}"]`);
  row?.classList.add('new');
  row?.scrollIntoView({ block: 'center', behavior: 'smooth' });
  // 新增即录制：按住要用的鼠标键画一遍，录完再选动作
  startRecord({ created: true });
}

// 录制：后端装钩子收真实的鼠标键、滚轮与修饰键；会话一直开着，每画完一笔回填一次
function startRecord({ created = false } = {}) {
  const rule = current();
  if (!rule || S.recordingGesture) return;
  S.recordDraft = { rule, created, snapshot: JSON.stringify(rule), mnemonic: '', strokes: 0 };
  S.recordConflict = '';
  S.recordingGesture = true;
  renderEditor();
  setStatus('录制中：按住要用的鼠标键划出方向，可以反复画，以最后一笔为准；点「保存」结束，Esc 取消', 'warn');
  invoke('start_record', { recognizer: S.config.recognizer, display: S.config.display }).catch((error) => {
    endRecord(false, '无法开始录制：' + String(error));
  });
}

// 录到的一笔：回填起手键、方向与修饰键；名称为空或还是上一笔自动生成的助记符时跟着更新
function onStroke(payload) {
  const draft = S.recordDraft;
  if (!S.recordingGesture || !draft || current() !== draft.rule) return;
  if (!payload?.recorded) {
    if (payload?.note) setStatus(payload.note + '。可以继续画', 'warn');
    return;
  }
  const recorded = payload.recorded;
  const rule = draft.rule;
  const mnemonic = mnemonicOf(recorded);
  if (!rule.name || rule.name === draft.mnemonic) rule.name = mnemonic;
  draft.mnemonic = mnemonic;
  draft.strokes += 1;
  rule.trigger = recorded.trigger;
  rule.stroke = recorded.stroke;
  rule.modifiers = recorded.modifiers;
  // 录到鼠标类修饰键就让它在修饰键上执行，否则要松手才执行，和画的时候不一样
  rule.execute_on_modifier = recorded.modifiers.some((name) => MOUSE_MODS.some(([value]) => value === name));
  touch(rule);
  changed();
  refreshRow(S.selected);
  S.recordConflict = conflictOf(rule);
  renderEditor();
  setStatus('已录入「' + mnemonic + '」，可以继续画；点「保存」结束，Esc 取消', 'ok');
}

// 一笔的助记符：方向、修饰键与起手键
const mnemonicOf = (recorded) => {
  const parts = [recorded.stroke.length ? recorded.stroke.map((dir) => ARROW[dir]).join(' ') : '不移动'];
  const mods = recorded.modifiers.map((name) => MOD_SHORT[name] ?? name);
  if (mods.length) parts.push(mods.join(' + '));
  parts.push(TRIGGERS.find(([value]) => value === recorded.trigger)?.[1] ?? recorded.trigger);
  return parts.join(' ');
};

// 与已有规则完全相同（起手键、修饰键、方向、作用范围）：提前提示，保存时后端照样拦下
function conflictOf(rule) {
  const key = (other) => [other.trigger, [...other.modifiers].sort().join(','), other.stroke.join(','), groupKey(other)].join('|');
  const mine = key(rule);
  const index = S.config.gestures.findIndex((other) => other !== rule && other.enabled && key(other) === mine);
  return index < 0 ? '' : `与第 ${index + 1} 条规则完全相同（起手键、修饰键、方向、作用范围都一致），保存时会被拦下：先改掉其中一条`;
}

// 结束录制：accept 为真时保留最后一笔（点保存），否则回到录制前的样子
async function endRecord(accept, message) {
  if (!S.recordingGesture) return;
  S.recordingGesture = false;
  const draft = S.recordDraft;
  S.recordDraft = null;
  S.recordConflict = '';
  try {
    await invoke('stop_record');
  } catch (error) {
    // 后端那边已经结束了，不用再管
  }
  if (!accept && draft) {
    const index = S.config.gestures.indexOf(draft.rule);
    if (draft.created) {
      // 新增手势带出来的规则：录制前它不存在，删掉
      if (index >= 0) S.config.gestures.splice(index, 1);
      S.selected = -1;
    } else if (index >= 0) {
      // 已有规则：恢复成录制前的样子
      const before = JSON.parse(draft.snapshot);
      for (const key of Object.keys(draft.rule)) if (!(key in before)) delete draft.rule[key];
      Object.assign(draft.rule, before);
    }
    S.issue = null;
    changed();
    renderAll();
  } else {
    renderEditor();
  }
  setStatus(message ?? (accept ? '录制已结束' : '已取消录制'), accept ? 'ok' : '');
}

function cancelRecord() {
  endRecord(false);
}

function confirmDelete(index) {
  const rule = S.config.gestures[index];
  openModal(`删除手势「${rule.name || '未命名'}」？`, '删除后要点保存才会写入配置；保存前的备份里还留着它。', () => {
    const drop = () => {
      S.config.gestures.splice(index, 1);
      if (S.selected === index) S.selected = -1;
      else if (S.selected > index) S.selected -= 1;
      S.issue = null;
      S.renaming = -1;
      changed();
      renderList();
      renderEditor();
    };
    const row = $(`.g-row[data-index="${index}"]`);
    if (!row || reducedMotion()) return drop();
    // 淡出结束后再重排；transitionend 没来就用超时兜底
    let done = false;
    const once = () => { if (!done) { done = true; drop(); } };
    row.classList.add('out');
    row.addEventListener('transitionend', once, { once: true });
    setTimeout(once, 200);
  });
}

const emptyMatcher = () => ({ path: null, process: null, app_id: null, title: null });
// 新场景的 id：撞名就加序号
function freeSceneId(base = 'scene') {
  let id = base;
  for (let serial = 2; S.config.scenes.some((scene) => scene.id === id); serial += 1) id = `${base}-${serial}`;
  return id;
}
// 规则要挂场景：配置里还没有场景就先建一个空的
function firstSceneId() {
  if (!S.config.scenes.length) {
    S.config.scenes.push({ id: freeSceneId(), name: '新场景', enabled: true, match: [emptyMatcher()] });
  }
  return S.config.scenes[0].id;
}
// 场景变了：编辑器重建，分组头的摘要与开关跟着刷新
const sceneChanged = () => { changed(); renderEditor(); scheduleList(); };

// 复制一个场景：匹配原样复制，底下的手势深拷贝后改指新场景
function copyScene(at) {
  const source = S.config.scenes[at];
  const id = freeSceneId(`${source.id}-copy`);
  const copy = { id, name: `${source.name || source.id} 副本`, enabled: source.enabled, match: JSON.parse(JSON.stringify(source.match)) };
  S.config.scenes.splice(at + 1, 0, copy);
  const clones = S.config.gestures
    .filter((rule) => rule.scene === source.id)
    .map((rule) => ({ ...JSON.parse(JSON.stringify(rule)), scene: id }));
  const first = S.config.gestures.length;
  S.config.gestures.push(...clones);
  S.collapsed?.delete(id);
  // 复制出来的东西和原场景一模一样，保存会被拦下：直接选中新场景的第一条，提示用户改
  S.selected = clones.length ? first : -1;
  changed();
  renderHead();
  renderList();
  renderEditor();
  setStatus(`已复制为新场景「${copy.name}」，改掉它的匹配或手势后才能保存`, 'warn');
  const row = $('.g-row[data-index="' + S.selected + '"]');
  row?.classList.add('new');
  row?.scrollIntoView({ block: 'center', behavior: 'smooth' });
}

// 打开场景里程序所在的文件夹；只有进程名且程序没在运行时后端会说明原因
async function openSceneFolder(scene) {
  try {
    setStatus(await invoke('open_app_folder', { matchers: scene.match }), 'ok');
  } catch (error) {
    setStatus(String(error), 'warn');
  }
}

// 拾取：按住拖到目标窗口上松开，把那个窗口所属进程加进当前场景的匹配
async function pickSceneMatch(event) {
  event.preventDefault();
  const scene = sceneOf(current());
  if (!scene) return;
  try {
    const picked = await invoke('pick_window');
    if (picked.reason !== 'process') {
      setStatus(picked.reason === 'timeout' ? '按住超过 15 秒没有松手，这次拾取已取消' : '没有认出窗口所属的程序，没有添加匹配', 'warn');
      return;
    }
    scene.match.push({ path: null, process: picked.name, app_id: null, title: null });
    sceneChanged();
    setStatus(`已给场景加上 ${picked.name}，保存后生效`, 'ok');
  } catch (error) {
    setStatus(String(error), 'err');
  }
}

// 分组头与场景编辑器里的按钮：开关、复制、打开文件夹、新建场景、增删匹配
function sceneClick(act, el) {
  const at = S.config.scenes.findIndex((scene) => scene.id === el.dataset.scene);
  const scene = S.config.scenes[at];
  const rule = current();
  if (act === 'scene-enable' && scene) {
    scene.enabled = !scene.enabled;
    changed();
    renderList();
    renderEditor();
  } else if (act === 'scene-copy' && scene) {
    copyScene(at);
  } else if (act === 'scene-folder' && scene) {
    openSceneFolder(scene);
  } else if (act === 'scene-new' && rule) {
    const created = { id: freeSceneId(), name: '新场景', enabled: true, match: [emptyMatcher()] };
    S.config.scenes.push(created);
    rule.scene = created.id;
    sceneChanged();
  } else if (act === 'match-add' && rule && sceneOf(rule)) {
    sceneOf(rule).match.push(emptyMatcher());
    sceneChanged();
  } else if (act === 'match-del' && rule && sceneOf(rule)) {
    sceneOf(rule).match.splice(Number(el.dataset.mi), 1);
    sceneChanged();
  }
}

function gesturesClick(el) {
  const act = el.dataset.act;
  // 录制期间不换规则、不增删：先保存或取消
  if (S.recordingGesture && ['add', 'copy', 'delete'].includes(act)) {
    setStatus('正在录制手势：先保存或取消，再改列表', 'warn');
    return;
  }
  if (act.startsWith('scene-') || act.startsWith('match-')) {
    sceneClick(act, el);
    return;
  }
  const index = el.dataset.index !== undefined ? Number(el.dataset.index) : S.selected;
  const rule = act === 'enable' || act === 'delete' || act === 'copy' ? S.config.gestures[index] : current();
  // 编辑器里的改动：只重画这一行，右侧编辑器整块重建
  const rerender = (editor = true) => {
    touch(rule);
    changed();
    refreshRow(S.selected);
    if (editor) renderEditor();
  };
  switch (act) {
    case 'filter':
      S.trigger = el.dataset.value;
      document.querySelectorAll('#g-trigger button').forEach((button) => button.classList.toggle('on', button.dataset.value === S.trigger));
      renderList(true);
      break;
    case 'sort':
      S.sort = el.dataset.value;
      document.querySelectorAll('#g-sort button').forEach((button) => button.classList.toggle('on', button.dataset.value === S.sort));
      renderList(true);
      break;
    case 'group': {
      const key = el.dataset.key;
      if (S.collapsed.has(key)) S.collapsed.delete(key);
      else S.collapsed.add(key);
      renderList();
      break;
    }
    case 'clear-search':
      S.search = '';
      S.trigger = 'all';
      $('#g-search').value = '';
      document.querySelectorAll('#g-trigger button').forEach((button) => button.classList.toggle('on', button.dataset.value === 'all'));
      renderList(true);
      break;
    case 'add':
      addRule();
      break;
    case 'copy':
      copyRule(index);
      break;
    case 'enable': {
      rule.enabled = !rule.enabled;
      touch(rule);
      changed();
      refreshRow(index);
      if (index === S.selected) {
        const head = $('#g-editor .ed-head .switch');
        head.classList.toggle('on', rule.enabled);
        head.setAttribute('aria-checked', rule.enabled);
      }
      break;
    }
    case 'delete':
      confirmDelete(index);
      break;
    case 'record':
      startRecord();
      break;
    case 'record-cancel':
      cancelRecord();
      break;
    case 'stroke-pop':
      rule.stroke.pop();
      rerender();
      break;
    case 'stroke-clear':
      rule.stroke = [];
      rerender();
      break;
    case 'trigger':
      rule.trigger = el.dataset.value;
      rerender();
      break;
    case 'mod':
      if (el.checked) {
        if (!rule.modifiers.includes(el.dataset.value)) rule.modifiers.push(el.dataset.value);
      } else {
        rule.modifiers = rule.modifiers.filter((modifier) => modifier !== el.dataset.value);
      }
      rerender(false);
      break;
    case 'eom':
      rule.execute_on_modifier = !rule.execute_on_modifier;
      rerender();
      break;
    case 'scope':
      // 选了哪种作用范围，另一种就清掉；两边都写的规则保存时会被拦下
      rule.app = null;
      rule.scene = el.dataset.value === 'scene' ? rule.scene || firstSceneId() : null;
      rerender();
      break;
    case 'atype':
      rule.action = defaultAction(el.dataset.value);
      rerender();
      break;
    case 'op':
      rule.action.op = el.dataset.value;
      rerender();
      break;
    case 'flag':
      rule.action[el.dataset.value] = !rule.action[el.dataset.value];
      rerender();
      break;
    case 'chord-add': {
      const chords = chordsOf(rule.action.sequence).map((chord) => [...chord]);
      chords.push([]);
      setChords(rule, chords);
      rerender();
      const inputs = document.querySelectorAll('[data-field="chord"]');
      inputs[inputs.length - 1]?.focus();
      break;
    }
    case 'chord-del': {
      const chords = chordsOf(rule.action.sequence).map((chord) => [...chord]);
      chords.splice(Number(el.dataset.i), 1);
      setChords(rule, chords);
      rerender();
      break;
    }
  }
}

function gesturesInput(target) {
  if (target.id === 'g-search') {
    S.search = target.value;
    scheduleList(true);
    return;
  }
  const field = target.dataset.field;
  const rule = current();
  if (!field || !rule) return;
  switch (field) {
    case 'name':
      rule.name = target.value || null;
      $('.ed-name').textContent = rule.name || '未命名';
      break;
    case 'chord': {
      const chords = chordsOf(rule.action.sequence).map((chord) => [...chord]);
      chords[Number(target.dataset.i)] = parseChord(target.value);
      setChords(rule, chords);
      break;
    }
    case 'command':
      rule.action.command = target.value;
      break;
    case 'template':
      rule.action.template = target.value;
      break;
    case 'delta':
      rule.action.delta = target.value === '' ? 0 : Number(target.value);
      break;
    case 'text':
      rule.action.text = target.value;
      break;
    case 'scene':
      rule.scene = target.value;
      break;
    case 'scene-name': {
      const scene = sceneOf(rule);
      if (scene) scene.name = target.value;
      break;
    }
    case 'path':
    case 'process':
    case 'app_id':
    case 'title': {
      const scene = sceneOf(rule);
      if (scene) scene.match[Number(target.dataset.mi)][field] = target.value || null;
      else if (rule.app) rule.app[field] = target.value || null;
      break;
    }
  }
  touch(rule);
  changed();
  // 改场景会换分组；非配置顺序下改名与改方向会换顺序
  if (field === 'scene') {
    renderEditor();
    scheduleList();
  } else if (['path', 'process', 'app_id', 'title', 'scene-name'].includes(field) || S.sort !== 'config') scheduleList();
  else patchRow(S.selected);
}

// ── 快速入门 ──────────────────────────────────────────────────────
function renderQuickStart(page) {
  const hotkey = S.config.general.pause_resume_hotkey;
  const tip = (title, desc) => `<div class="row"><div class="row-main"><div class="row-title">${title}</div><div class="row-desc">${desc}</div></div></div>`;
  page.innerHTML = `
    <section class="sec">
      <div class="sec-info">
        <div class="tile">${icon('quickstart', 17)}</div>
        <div class="sec-title">上手</div>
        <div class="sec-desc">怎么划、怎么暂停、怎么改。</div>
      </div>
      <div class="col"><div class="card">
        ${tip('划手势', '按住手势指定的起手键（多数是鼠标右键）移动，划完松开就执行；识别出的手势名会显示在屏幕上。')}
        ${tip('中途加修饰键', '手势进行中可以按键盘修饰键、滚动滚轮或按下其他鼠标键，它们算这条手势的修饰键。')}
        ${tip('暂停与继续', `托盘图标右键菜单里切换${hotkey.length ? '，或按 ' + hotkey.map(prettyKey).join(' + ') : ''}；暂停后托盘悬停提示会写着「已暂停」。`)}
        ${tip('改手势', '在「手势」页新增、编辑、删除或关掉某条手势，改完点保存。')}
        ${tip('整体禁用的应用', '在「禁用应用」页把准星拖到目标窗口上松开，或手动填可执行文件名；这些应用里所有手势都不触发，鼠标照常使用。')}
        ${tip('改动何时生效', '保存后立即生效，不用重启；保存前的原文件会留一份备份。')}
      </div></div>
    </section>`;
}

// ── 关于页 ────────────────────────────────────────────────────────
function renderAbout(page) {
  const info = S.info;
  const row = (title, value, mono) => (mono
    ? `<div class="row wide"><div class="row-main"><div class="row-title">${title}</div></div><div class="row-ctl"><span class="path">${esc(value)}</span></div></div>`
    : `<div class="row"><div class="row-main"><div class="row-title">${title}</div></div><div class="row-ctl"><span>${esc(value)}</span></div></div>`);
  page.innerHTML = `
    <section class="sec">
      <div class="sec-info">
        <div class="tile">${icon('info', 17)}</div>
        <div class="sec-title">关于与诊断</div>
        <div class="sec-desc">名称、版本、许可与配置位置。</div>
      </div>
      <div class="col">
        <div class="card">
          ${row('名称', info.name)}
          ${row('版本', info.version)}
          ${row('许可', info.license)}
          ${row('手势', S.config.gestures.length + ' 条')}
          ${row('配置文件', info.config_path, true)}
          ${row('保存前的备份', info.backup_path, true)}
        </div>
        <div class="note">改动保存后立即生效，不用重启 strokeflow。设置界面不含自动更新。保存会按当前内容重写配置文件，原文件里的注释会丢失；上一份原文件留在备份里。</div>
      </div>
    </section>`;
}

// ── 保存、重启、放弃 ──────────────────────────────────────────────
async function save() {
  if (!S.config) return;
  if (S.recordingGesture) {
    if (!S.recordDraft || S.recordDraft.strokes === 0) {
      setStatus('还没有录到手势：先画一笔，或按 Esc 取消录制', 'warn');
      return;
    }
    // 点保存就是结束录制：最后一笔已经回填在规则里
    await endRecord(true);
  }
  if ($('#page :invalid')) {
    setStatus('有没填完或填错的项，先改好再保存', 'err');
    return;
  }
  try {
    const saved = await invoke('save_config', { config: S.config });
    // 后端可能把开机自启那一项改回了原样：以它写进文件的为准
    S.config = normalize(saved.config);
    S.saved = JSON.stringify(S.config);
    snapshot();
    S.issue = null;
    S.justSaved = true;
    setStatus(saved.note || '已保存，配置已生效', saved.note ? 'warn' : 'ok');
    if (S.page === 'gestures') {
      refreshDirty();
      renderEditor();
    } else if (saved.note) {
      renderPage();
    }
  } catch (error) {
    const issue = typeof error === 'string' ? { message: error, rule: null } : error;
    S.issue = issue;
    setStatus('保存失败：' + issue.message, 'err');
    if (issue.rule != null && S.page === 'gestures') {
      S.selected = issue.rule;
      renderList();
      renderEditor();
      $(`.g-row[data-index="${issue.rule}"]`)?.scrollIntoView({ block: 'center' });
    }
  }
}

function revert() {
  if (S.recordingGesture) {
    setStatus('正在录制手势：先保存或取消，再放弃更改', 'warn');
    return;
  }
  S.config = JSON.parse(S.saved);
  snapshot();
  S.touchedAt = new Map();
  S.renaming = -1;
  S.selected = -1;
  S.issue = null;
  S.justSaved = false;
  S.recording = false;
  setStatus('已放弃未保存的更改');
  renderAll();
}

// 提权：UAC 由常驻进程自己弹，这里只负责通知。点完立刻进入等待状态，轮询到已提权或等超时才给结论。
const ELEVATE_TIMEOUT_MS = 60000;
const ELEVATE_POLL_MS = 1000;

function elevateDesc() {
  const { state, detail } = S.elevation;
  const now = state === 'elevated' ? '当前：已以管理员身份运行。'
    : state === 'normal' ? '当前：普通权限。'
    : `当前：读不到 strokeflow 的权限状态（${detail || '原因未知'}）。`;
  return `${now}让 strokeflow 以管理员权限重启，之后在以管理员权限运行的程序里手势也能用。`;
}

async function readElevation() {
  try {
    return await invoke('elevation_state');
  } catch (error) {
    return { state: 'unavailable', detail: String(error) };
  }
}

// 窗口重新获得焦点时刷新一次：不重开设置窗口也能看到权限变化
async function refreshElevation() {
  if (S.elevating) return;
  const next = await readElevation();
  if (next.state === S.elevation.state && next.detail === S.elevation.detail) return;
  S.elevation = next;
  renderPage();
}

async function elevate() {
  if (S.elevating) return;
  S.elevating = true;
  renderPage();
  setStatus('正在等待 UAC 授权：请在弹出的窗口里选「是」；选「否」的话 strokeflow 保持普通权限');
  try {
    await invoke('elevate_strokeflow');
  } catch (error) {
    S.elevating = false;
    S.elevation = await readElevation();
    renderPage();
    setStatus('提权没有开始：' + String(error), 'err');
    return;
  }
  const deadline = Date.now() + ELEVATE_TIMEOUT_MS;
  let last = S.elevation;
  while (S.elevating && Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, ELEVATE_POLL_MS));
    last = await readElevation();
    if (last.state === 'elevated') break;
  }
  S.elevating = false;
  S.elevation = last;
  renderPage();
  if (last.state === 'elevated') setStatus('已提权：strokeflow 已以管理员身份重启', 'ok');
  else setStatus('未提权：可能取消了 UAC，strokeflow 仍在以普通权限运行；需要的话再点一次', 'warn');
}

async function restart() {
  setStatus('正在重启 strokeflow…');
  try {
    setStatus((await invoke('restart_strokeflow')) + '。新配置已生效', 'ok');
  } catch (error) {
    setStatus(String(error), 'err');
  }
}

// ── 事件接线 ──────────────────────────────────────────────────────
// 「浏览…」：选一个可执行文件填进完整路径，并取回它的应用名
async function browsePath(button) {
  const rule = current();
  const scene = sceneOf(rule);
  const app = scene ? scene.match[Number(button?.dataset.mi ?? 0)] : rule && rule.app;
  if (!app) return;
  try {
    const path = await invoke('browse_exe');
    if (!path) return;
    app.path = path;
    S.labels[path] = await invoke('app_label', { path });
    sceneChanged();
  } catch (error) {
    setStatus(String(error), 'err');
  }
}

// 恢复默认：二次确认后把当前手势换成出厂默认库，保存后才写盘（保存时照常留一份备份）
function confirmRestore() {
  const total = S.config.gestures.length;
  openModal(
    '恢复默认手势？',
    `当前 ${total} 条手势会被出厂默认手势库全部覆盖；选项、参数与显示设置保持不变。点保存后才会写入配置，保存时原文件会留一份备份。`,
    async () => {
      try {
        const factory = await invoke('default_config');
      S.config.gestures = factory.gestures;
      S.config.scenes = factory.scenes;
      S.collapsed = null;
        S.selected = -1;
        S.search = '';
        S.trigger = 'all';
        S.issue = null;
        S.labels = await loadLabels(S.config);
        changed();
        renderAll();
        setStatus('已恢复默认，保存后生效', 'warn');
      } catch (error) {
        setStatus(String(error), 'err');
      }
    },
    '恢复默认'
  );
}

function onPageClick(event) {
  const el = event.target.closest('[data-act]');
  if (el && el.dataset.act === 'browse') {
    browsePath(el);
    return;
  }
  if (!el) {
    // 行内改名输入框里的点击不换选中
    if (event.target.closest('.g-rename')) return;
    const row = event.target.closest('.g-row');
    if (row) {
      $('#g-rows')?.focus({ preventScroll: true });
      select(Number(row.dataset.index));
    }
    return;
  }
  if (S.page === 'options') optionsClick(el);
  else if (S.page === 'apps') appsClick(el);
  else if (S.page === 'gestures') gesturesClick(el);
}

function onPageInput(event) {
  if (S.page === 'options') optionsInput(event.target);
  else if (S.page === 'gestures') gesturesInput(event.target);
}

function onKey(event) {
  if (event.key === 'Escape' && !$('#modal').hidden) {
    closeModal();
  } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
    event.preventDefault();
    save();
  } else if (S.recording) {
    recordHotkey(event);
  } else if (S.recordingGesture && event.key === 'Escape') {
    cancelRecord();
  } else if (S.page === 'gestures' && event.ctrlKey && event.key.toLowerCase() === 'f') {
    event.preventDefault();
    const input = $('#g-search');
    input?.focus();
    input?.select();
  } else if (S.page === 'gestures' && event.key === '/' && !event.target.closest?.('input, textarea')) {
    event.preventDefault();
    $('#g-search')?.focus();
  } else if (S.page === 'gestures' && event.key === 'Escape' && event.target.id === 'g-search') {
    event.target.value = '';
    S.search = '';
    renderList(true);
  }
}

// 换页：整页重建后做一次入场过渡，不做退场动画
function showPage(page) {
  if (S.recordingGesture) {
    setStatus('正在录制手势：先保存或取消，再换页', 'warn');
    return;
  }
  S.page = page;
  S.recording = false;
  renderAll();
  enter($('#head'));
  enter($('#page'));
}

// 列表键盘导航：↑ ↓ Home End 移动选中并滚进视口，F2 改名
function onListKey(event) {
  if (event.target.id !== 'g-rows') return;
  if (event.key === 'F2') {
    event.preventDefault();
    startRename(S.selected);
    return;
  }
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  const list = S.visible;
  if (!list.length) return;
  const at = list.indexOf(S.selected);
  const down = event.key === 'ArrowDown';
  const pos = event.key === 'Home' ? 0
    : event.key === 'End' ? list.length - 1
    : at === -1 ? (down ? 0 : list.length - 1)
    : Math.min(Math.max(at + (down ? 1 : -1), 0), list.length - 1);
  select(list[pos]);
}

function normalize(config) {
  // 名单为空时后端不会序列化这个字段，界面上要当成空数组用
  config.general.disabled_apps ??= [];
  config.general.auto_start_elevated ??= false;
  config.scenes ??= [];
  // 场景开着的时候后端不写 enabled 这一项，界面上要当成开着
  for (const scene of config.scenes) {
    scene.enabled ??= true;
  }
  for (const rule of config.gestures) {
    rule.modifiers ??= [];
    rule.trigger ??= 'right';
    rule.execute_on_modifier ??= false;
    rule.enabled ??= true;
    rule.name ??= null;
    rule.app ??= null;
    rule.scene ??= null;
  }
  return config;
}

async function boot() {
  try {
    const [loaded, keys, info, page, elevation] = await Promise.all([
      invoke('load_config'), invoke('key_names'), invoke('app_info'), invoke('initial_page'), invoke('elevation_state'),
    ]);
    S.config = normalize(loaded.config);
    S.labels = await loadLabels(S.config);
    S.page = PAGES[page] ? page : 'options';
    S.saved = JSON.stringify(S.config);
    snapshot();
    S.keys = keys;
    S.info = info;
    S.elevation = elevation?.state ? elevation : { state: 'unavailable', detail: String(elevation) };
    $('#keynames').innerHTML = keys.map((name) => `<option value="${esc(name)}"></option>`).join('');
    // 录制会话常开：每画完一笔，后端发一条事件过来回填
    await window.__TAURI__.event.listen('record-stroke', (event) => onStroke(event.payload));
    renderAll();
  } catch (error) {
    document.body.innerHTML = `<div class="fatal">${icon('info', 22)}<div><b>读不到配置</b><p>${esc(String(error))}</p></div></div>`;
  }
}

$('#page').addEventListener('click', onPageClick);
window.addEventListener('focus', refreshElevation);
$('#page').addEventListener('input', onPageInput);
// 准星要在按下时就开始，松开时由后端读光标下的窗口
$('#page').addEventListener('pointerdown', (event) => {
  if (S.page === 'apps' && event.target.closest('[data-act="pick"]')) pickWindow(event);
  else if (S.page === 'gestures' && event.target.closest('[data-act="match-pick"]')) pickSceneMatch(event);
});
$('#page').addEventListener('keydown', (event) => {
  if (event.key === 'Enter' && event.target.id === 'app-add') appsClick($('[data-act="app-add"]'));
});
$('#page').addEventListener('keydown', onListKey);
// 行内改名：双击名称或按 F2 开始；Enter 提交、Esc 取消、失焦提交
$('#page').addEventListener('dblclick', (event) => {
  const name = event.target.closest('.g-name');
  if (S.page === 'gestures' && name) startRename(Number(name.closest('.g-row').dataset.index));
});
$('#page').addEventListener('keydown', (event) => {
  if (!event.target.classList?.contains('g-rename')) return;
  if (event.key === 'Enter' || event.key === 'Escape') {
    event.preventDefault();
    endRename(event.key === 'Enter');
  }
});
$('#page').addEventListener('focusout', (event) => {
  if (event.target.classList?.contains('g-rename')) endRename(true);
});
$('#nav').addEventListener('click', (event) => {
  const button = event.target.closest('[data-page]');
  if (button) showPage(button.dataset.page);
});
$('#save').addEventListener('click', save);
$('#revert').addEventListener('click', revert);
$('#restart').addEventListener('click', restart);
$('#modal').addEventListener('click', (event) => {
  const button = event.target.closest('[data-act]');
  if (button?.dataset.act === 'modal-ok') {
    const ok = S.modalOk;
    closeModal();
    ok?.();
  } else if (button || event.target.id === 'modal') {
    closeModal();
  }
});
// 自定义标题栏：整条可拖动（双击最大化由 Tauri 的拖拽区域处理），右上角三个按钮走窗口接口
const appWindow = window.__TAURI__.window.getCurrentWindow();
async function syncMaximized() {
  $('#titlebar').classList.toggle('maximized', await appWindow.isMaximized());
}
$('#titlebar').addEventListener('click', (event) => {
  const button = event.target.closest('[data-win]');
  if (!button) return;
  const action = button.dataset.win;
  if (action === 'minimize') appWindow.minimize();
  else if (action === 'close') appWindow.close();
  else appWindow.toggleMaximize().then(syncMaximized);
});
window.addEventListener('keydown', onKey);
window.addEventListener('resize', () => { drawPad(); syncMaximized(); });
// 界面自己出了错也要让用户看见，不然只会看到一片空白
window.addEventListener('error', (event) => setStatus('界面出错：' + event.message, 'err'));

// 托盘菜单再点一次：切到指定页面（后端把窗口叫到前面之后调用）
window.strokeflowShow = (page) => {
  if (!S.config || !PAGES[page]) return;
  showPage(page);
};

boot();
