use super::*;

use gpui::{
    Bounds, Modifiers, Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    VisualTestContext, WindowBounds, WindowOptions, point, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;

fn scene_fixture() -> String {
    let mut toml = String::new();
    for index in 0..14usize {
        let id = format!("s{index}");
        let name = if index == 0 {
            "超长场景名称·浏览器与辅助进程以及远程调试窗口管理专用场景".to_string()
        } else if index == 13 {
            "最后一个场景".to_string()
        } else {
            format!("场景 {index}")
        };
        if index == 2 {
            toml.push_str(&format!(
                "[[scenes]]\nid = \"{id}\"\nname = \"{name}\"\nmatch = [{{ process = \"s{index}a.exe\" }}, {{ process = \"s{index}b.exe\" }}]\n\n"
            ));
        } else {
            toml.push_str(&format!(
                "[[scenes]]\nid = \"{id}\"\nname = \"{name}\"\nmatch = [{{ process = \"s{index}a.exe\" }}]\n\n"
            ));
        }
    }
    toml
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "strokeflow-headless-{tag}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("创建临时目录");
    dir
}

struct Harness {
    cx: VisualTestContext,
    shell: Entity<AppShell>,
    probe: UiProbeMap,
    config_path: PathBuf,
    dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Harness {
    async fn new(test_cx: &mut TestAppContext, width: f32, height: f32) -> Self {
        static UI_ENV: std::sync::Once = std::sync::Once::new();
        UI_ENV.call_once(|| std::env::set_var("STROKEFLOW_UI_TEST", "1"));
        let dir = unique_temp_dir("ui");
        let config_path = dir.join("config.toml");
        std::fs::write(&config_path, scene_fixture()).expect("写入隔离配置");
        let loaded = model::load_with_baseline(Some(&config_path)).expect("读取隔离配置");
        let shell_slot: Rc<RefCell<Option<Entity<AppShell>>>> = Rc::new(RefCell::new(None));
        let slot = shell_slot.clone();
        let path_for_mount = config_path.clone();
        let config_text = config_path.display().to_string();
        let window = test_cx
            .update(|cx| {
                gpui_component::init(cx);
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: point(px(0.), px(0.)),
                            size: size(px(width), px(height)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let mounted = mount(
                            loaded.config,
                            loaded.baseline,
                            Some(path_for_mount),
                            config_text,
                            Page::Gestures,
                            "隔离 UI 测试".to_string(),
                            false,
                            Instant::now(),
                            None,
                            false,
                            false,
                            false,
                            None,
                            window,
                            cx,
                        );
                        *slot.borrow_mut() = Some(mounted.shell.clone());
                        mounted.root
                    },
                )
            })
            .await
            .expect("打开测试窗口");
        let mut cx = VisualTestContext::from_window(window.into(), test_cx);
        let shell = shell_slot.borrow().clone().expect("拿到界面实体");
        let probe = cx.update(|_, cx| shell.read(cx).ui_probe.clone().expect("探针未启用"));
        let mut harness = Self {
            cx,
            shell,
            probe,
            config_path,
            dir,
        };
        harness.draw(3);
        harness
    }

    fn draw(&mut self, frames: usize) {
        for _ in 0..frames {
            self.cx.update(|window, cx| {
                let _ = window.draw(cx);
            });
            self.cx.run_until_parked();
        }
    }

    fn bounds(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.probe.borrow().get(key).copied()
    }

    fn click_at(&mut self, pos: Point<Pixels>) {
        self.cx.simulate_mouse_move(pos, None, Modifiers::none());
        self.cx.simulate_click(pos, Modifiers::none());
        self.draw(2);
    }

    fn click(&mut self, key: &str) -> Result<(), String> {
        let bounds = self.bounds(key).ok_or_else(|| format!("缺少可点击目标 {key}"))?;
        let list = self.bounds("scene-list");
        if let Some(list) = list {
            if key.starts_with("scene-select-") {
                let center = bounds.center();
                if center.y < list.top() || center.y > list.bottom() {
                    return Err(format!("{key} 不在场景列表可视区，拒绝点击"));
                }
            }
        }
        self.click_at(bounds.center());
        Ok(())
    }

    fn scroll_into_view(&mut self, list_key: &str, target_key: &str) -> Result<usize, String> {
        let mut sign = -1.0f32;
        let mut calibrated = false;
        let mut steps = 0usize;
        for _ in 0..80 {
            let (list, target) = {
                let map = self.probe.borrow();
                (
                    map.get(list_key).copied().ok_or_else(|| format!("缺少滚动容器 {list_key}"))?,
                    map.get(target_key).copied().ok_or_else(|| format!("缺少目标行 {target_key}"))?,
                )
            };
            let center = target.center();
            if center.y >= list.top() + px(4.) && center.y <= list.bottom() - px(4.) {
                return Ok(steps);
            }
            let want_down = center.y > list.center().y;
            let y_before = center.y;
            let delta_y = 120.0 * sign;
            self.cx.simulate_event(ScrollEvent {
                position: list.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
                modifiers: Modifiers::none(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            self.draw(1);
            steps += 1;
            if !calibrated {
                calibrated = true;
                let moved_right = self.bounds(target_key).is_some_and(|after| {
                    let y_after = after.center().y;
                    if want_down {
                        y_after < y_before - px(0.5)
                    } else {
                        y_after > y_before + px(0.5)
                    }
                });
                if !moved_right {
                    sign = -sign;
                }
            }
        }
        Err(format!("滚动后目标仍不可见：{target_key}"))
    }

    fn click_scene_row(&mut self, index: usize) -> Result<usize, String> {
        let key = format!("scene-select-{index}");
        let steps = self.scroll_into_view("scene-list", &key)?;
        self.click(&key)?;
        Ok(steps)
    }

    fn click_detail(&mut self, key: &str) -> Result<(), String> {
        self.scroll_into_view("scene-detail", key)?;
        self.click(key)
    }

    fn selected_scene(&mut self) -> usize {
        self.cx.update(|_, cx| self.shell.read(cx).scene_selected)
    }

    fn selected_match(&mut self) -> usize {
        self.cx.update(|_, cx| self.shell.read(cx).scene_match_selected)
    }

    fn process_input(&mut self) -> String {
        self.cx.update(|_, cx| {
            self.shell
                .read(cx)
                .scene_input(ScopeField::Process)
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default()
        })
    }

    fn draft_process(&mut self, scene: usize, matched: usize) -> String {
        self.cx.update(|_, cx| {
            self.shell
                .read(cx)
                .draft
                .config
                .scenes
                .get(scene)
                .and_then(|scene| scene.matches.get(matched))
                .and_then(|app| app.process.clone())
                .unwrap_or_default()
        })
    }

    fn match_count(&mut self, scene: usize) -> usize {
        self.cx.update(|_, cx| {
            self.shell
                .read(cx)
                .draft
                .config
                .scenes
                .get(scene)
                .map(|scene| scene.matches.len())
                .unwrap_or(0)
        })
    }

    fn status(&mut self) -> (bool, StatusKind, String) {
        self.cx.update(|_, cx| {
            let shell = self.shell.read(cx);
            (shell.is_dirty(), shell.status_kind, shell.status.to_string())
        })
    }

    fn open_scene_manager(&mut self) {
        self.click("scene-manager-toggle").expect("点击场景管理");
        let open = self.cx.update(|_, cx| self.shell.read(cx).scene_manager_open);
        assert!(open, "场景管理未打开");
        assert!(self.bounds("scene-list").is_some(), "缺少场景列表");
    }
}

#[gpui::test]
async fn scene_manager_scrolls_then_clicks_third_and_last_with_detail_selection(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.open_scene_manager();

    // 先滚到列表末尾，再滚回来点第 3 项：坐标必须随真实滚轮更新。
    h.scroll_into_view("scene-list", "scene-select-13").expect("滚到末项");
    assert!(h.click_scene_row(2).expect("滚动后点击第 3 项") > 0, "点击第 3 项前应发生真实滚轮滚动");
    assert_eq!(h.selected_scene(), 2, "第 3 项未选中");
    assert_eq!(h.selected_match(), 0, "切换场景应选中第一条匹配");
    assert_eq!(h.process_input(), "s2a.exe", "详情未同步第一条匹配");

    // 再滚到末项点击。
    assert!(h.click_scene_row(13).expect("滚动后点击末项") > 0, "点击末项前应发生真实滚轮滚动");
    assert_eq!(h.selected_scene(), 13, "末项未选中");
    assert_eq!(h.process_input(), "s13a.exe", "末项详情未同步");

    // 回到多匹配场景，点击详情里的第二条匹配，输入框随之切换。
    h.click_scene_row(2).expect("回到第 3 项");
    h.click_detail("scene-match-1").expect("点击第二条匹配");
    assert_eq!(h.selected_match(), 1, "详情未选中第二条匹配");
    assert_eq!(h.process_input(), "s2b.exe", "详情未同步第二条匹配");
    h.click_detail("scene-match-0").expect("点击第一条匹配");
    assert_eq!(h.selected_match(), 0, "详情未选回第一条匹配");
    assert_eq!(h.process_input(), "s2a.exe", "详情未同步回第一条匹配");
}

#[gpui::test]
async fn scene_edit_keeps_draft_and_multi_match_saves_to_isolated_copy(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.open_scene_manager();
    h.click_scene_row(2).expect("选择多匹配场景");

    // 点击输入框并键入，走真实按键事件。
    h.click_detail("scene-input-process").expect("点击进程输入框");
    h.cx.simulate_input("x");
    h.draw(2);
    assert_eq!(h.process_input(), "s2a.exex", "键入未进入输入框");
    assert_eq!(h.draft_process(2, 0), "s2a.exex", "键入未同步草稿");
    assert!(h.status().0, "编辑后应标记为未保存");

    // 切走再切回，草稿和输入框都不能丢。
    h.click_scene_row(1).expect("切到场景 1");
    assert_eq!(h.process_input(), "s1a.exe", "切换后详情未同步");
    h.click_scene_row(2).expect("切回场景 2");
    assert_eq!(h.process_input(), "s2a.exex", "切回后草稿丢失");
    assert_eq!(h.draft_process(2, 0), "s2a.exex", "切回后草稿配置丢失");

    // 点按钮新增一条匹配并编辑它。
    h.click_detail("scene-add-match").expect("点击添加匹配");
    assert_eq!(h.match_count(2), 3, "添加匹配无效果");
    assert_eq!(h.selected_match(), 2, "新增匹配未被选中");
    h.click_detail("scene-match-2").expect("选中新增匹配");
    h.click_detail("scene-input-process").expect("点击新增匹配的进程输入框");
    h.cx.simulate_input("y");
    h.draw(2);
    assert_eq!(h.process_input(), "y", "新增匹配键入失败");
    assert_eq!(h.draft_process(2, 2), "y", "新增匹配草稿未同步");

    // 再切走切回，多匹配与最后一条编辑保持。
    h.click_scene_row(0).expect("切到场景 0");
    h.click_scene_row(2).expect("切回场景 2");
    assert_eq!(h.draft_process(2, 0), "s2a.exex", "多匹配编辑后第一条草稿丢失");
    assert_eq!(h.match_count(2), 3, "切回后匹配数量不对");

    let before_disk = std::fs::read(&h.config_path).expect("读取保存前副本");
    h.click("save").expect("点击保存");
    let (dirty, kind, status) = h.status();
    assert!(!dirty, "保存后仍为未保存：{status}");
    assert_eq!(kind, StatusKind::Ok, "保存状态不是成功：{status}");
    assert!(status.contains("已保存到"), "保存提示不对：{status}");

    let after_disk = std::fs::read(&h.config_path).expect("读取保存后副本");
    assert_ne!(before_disk, after_disk, "保存未写盘");
    let reread = std::str::from_utf8(&after_disk)
        .ok()
        .and_then(|text| Config::from_toml(text).ok())
        .expect("重读保存后的配置失败");
    let draft = h.cx.update(|_, cx| h.shell.read(cx).draft.config.clone());
    assert_eq!(reread, draft, "重读配置与草稿不一致");
    let scene = reread.scenes.get(2).expect("缺少场景 2");
    assert_eq!(scene.matches.len(), 3, "保存后匹配数量不对");
    assert_eq!(scene.matches[0].process.as_deref(), Some("s2a.exex"), "第一条匹配未保存");
    assert_eq!(scene.matches[2].process.as_deref(), Some("y"), "新增匹配未保存");
}

#[gpui::test]
async fn empty_scene_match_blocks_save_without_touching_file(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.open_scene_manager();
    h.click_scene_row(1).expect("选择单匹配场景");

    // 删掉唯一匹配，触发保存前校验阻断。
    h.click_detail("scene-remove-match").expect("点击删除匹配");
    assert_eq!(h.match_count(1), 0, "删除匹配无效果");
    let before = std::fs::read(&h.config_path).expect("读取删除前副本");
    h.click("save").expect("点击保存");
    let (dirty, kind, status) = h.status();
    assert!(dirty, "校验失败后不应清掉未保存状态");
    assert_eq!(kind, StatusKind::Error, "校验失败未报错：{status}");
    assert!(status.contains("未保存"), "校验失败提示不对：{status}");
    let after = std::fs::read(&h.config_path).expect("读取保存后副本");
    assert_eq!(before, after, "校验失败仍改写了配置副本");
}
