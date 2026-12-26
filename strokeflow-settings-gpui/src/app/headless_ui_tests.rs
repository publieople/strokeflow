use super::*;
use crate::theme;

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
    toml.push_str("[[gestures]]\nstroke = [\"W\"]\nname = \"测试手势\"\naction = { type = \"keys\", sequence = [\"alt\", \"left\"] }\n");
    toml
}


fn context_fixture(extra_globals: usize) -> String {
    let mut toml = String::from(
        "[[scenes]]\nid = \"s2\"\nname = \"浏览器\"\nmatch = [{ process = \"s2a.exe\" }, { process = \"s2b.exe\" }]\n\n[[scenes]]\nid = \"s10\"\nname = \"空场景\"\nmatch = [{ process = \"s10.exe\" }]\n\n",
    );
    toml.push_str("[[gestures]]\nstroke = [\"N\"]\nname = \"全局复制\"\naction = { type = \"keys\", sequence = [\"ctrl\", \"c\"] }\n\n");
    for index in 0..extra_globals {
        toml.push_str(&format!(
            "[[gestures]]\nstroke = [\"W\"]\nname = \"全局{index}\"\naction = {{ type = \"keys\", sequence = [\"ctrl\", \"c\"] }}\n\n"
        ));
    }
    toml.push_str("[[gestures]]\nstroke = [\"S\"]\nscene = \"s2\"\nname = \"场景粘贴\"\naction = { type = \"keys\", sequence = [\"ctrl\", \"v\"] }\n");
    toml
}

fn assert_bounds_stable(before: Bounds<Pixels>, after: Bounds<Pixels>, label: &str) {
    let close = |a: gpui::Pixels, b: gpui::Pixels| (a.as_f32() - b.as_f32()).abs() <= 0.75;
    assert!(
        close(before.left(), after.left())
            && close(before.top(), after.top())
            && close(before.size.width, after.size.width)
            && close(before.size.height, after.size.height),
        "{label} 位置/尺寸发生变化：{before:?} -> {after:?}"
    );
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
        Self::new_with_fixture(test_cx, width, height, scene_fixture()).await
    }

    async fn new_with_fixture(test_cx: &mut TestAppContext, width: f32, height: f32, fixture: String) -> Self {
        static UI_ENV: std::sync::Once = std::sync::Once::new();
        UI_ENV.call_once(|| std::env::set_var("STROKEFLOW_UI_TEST", "1"));
        let dir = unique_temp_dir("ui");
        let config_path = dir.join("config.toml");
        std::fs::write(&config_path, fixture).expect("写入隔离配置");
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

    fn hover_at(&mut self, pos: Point<Pixels>) {
        self.cx.simulate_mouse_move(pos, None, Modifiers::none());
        self.draw(2);
    }

    fn left_down_at(&mut self, pos: Point<Pixels>) {
        self.cx.simulate_mouse_move(pos, None, Modifiers::none());
        self.cx.simulate_event(MouseDownEvent {
            position: pos,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        self.draw(1);
    }

    fn left_up_at(&mut self, pos: Point<Pixels>) {
        self.cx.simulate_event(MouseUpEvent {
            position: pos,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 1,
        });
        self.draw(1);
    }

    /// 模拟真实拖动：在 from 行按下左键，跨过拖拽阈值后移到 to 行松开。
    fn drag_row(&mut self, from_key: &str, to_key: &str) -> Result<(), String> {
        let from = self.bounds(from_key).ok_or_else(|| format!("缺少拖动源 {from_key}"))?.center();
        let to = self.bounds(to_key).ok_or_else(|| format!("缺少投放目标 {to_key}"))?.center();
        self.cx.simulate_mouse_move(from, None, Modifiers::none());
        self.draw(1);
        self.left_down_at(from);
        self.cx.simulate_mouse_move(from + point(px(0.), px(6.)), Some(MouseButton::Left), Modifiers::none());
        self.draw(2);
        self.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        self.draw(2);
        self.left_up_at(to);
        self.draw(2);
        Ok(())
    }

    fn drag_scene_row(&mut self, from_index: usize, to_index: usize) -> Result<(), String> {
        self.drag_row(&format!("scene-select-{from_index}"), &format!("scene-select-{to_index}"))
    }

    fn drag_gesture_row(&mut self, from_raw: usize, to_raw: usize) -> Result<(), String> {
        self.drag_row(&format!("gesture-row-{from_raw}"), &format!("gesture-row-{to_raw}"))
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

    fn screen_slot(&mut self) -> Option<ScreenSlot> {
        self.cx.update(|_, cx| self.shell.read(cx).screen_slot)
    }

    fn screen_action(&mut self, slot: ScreenSlot) -> Option<ScreenAction> {
        self.cx.update(|_, cx| self.shell.read(cx).draft.config.screen_action(slot).cloned())
    }

    fn enable_hot_corners(&mut self) -> bool {
        self.cx.update(|_, cx| self.shell.read(cx).draft.config.recognizer.enable_hot_corners)
    }

    fn enable_rub_edges(&mut self) -> bool {
        self.cx.update(|_, cx| self.shell.read(cx).draft.config.recognizer.enable_rub_edges)
    }

    fn select_rule(&mut self, raw: usize) {
        self.cx.update(|window, cx| {
            self.shell.update(cx, |this, cx| this.select_raw(raw, window, cx));
        });
        self.draw(2);
    }

    fn rule_trigger(&mut self, raw: usize) -> TriggerKey {
        self.cx.update(|_, cx| self.shell.read(cx).draft.config.gestures[raw].trigger)
    }

    fn rule_modifiers(&mut self, raw: usize) -> Vec<Modifier> {
        self.cx.update(|_, cx| self.shell.read(cx).draft.config.gestures[raw].modifiers.clone())
    }

    fn rule_action(&mut self, raw: usize) -> Action {
        self.cx.update(|_, cx| self.shell.read(cx).draft.config.gestures[raw].action.clone())
    }

    fn test_trigger(&mut self) -> TriggerKey {
        self.cx.update(|_, cx| self.shell.read(cx).test.trigger)
    }

    fn test_modifiers(&mut self) -> Vec<Modifier> {
        self.cx.update(|_, cx| self.shell.read(cx).test.modifiers.clone())
    }

    fn capture_mouse_click(&mut self, pos: Point<Pixels>, button: MouseButton, modifiers: Modifiers) {
        self.cx.simulate_mouse_move(pos, None, Modifiers::none());
        self.draw(2);
        self.cx.simulate_event(MouseDownEvent {
            position: pos,
            button,
            modifiers,
            click_count: 1,
            first_mouse: false,
        });
        self.draw(1);
        self.cx.simulate_event(MouseUpEvent { position: pos, button, modifiers, click_count: 1 });
        self.draw(2);
    }

    fn onboarding_handle(&mut self) -> Option<gpui::WindowHandle<OnboardingWindow>> {
        self.cx
            .update(|_, cx| cx.windows().into_iter().find_map(|handle| handle.downcast::<OnboardingWindow>()))
    }

    fn pump_until_onboarding(&mut self) -> gpui::WindowHandle<OnboardingWindow> {
        for _ in 0..12 {
            self.draw(1);
            if let Some(handle) = self.onboarding_handle() {
                return handle;
            }
        }
        panic!("新手引导窗口没有打开");
    }

    fn onboarding_update<R>(
        &mut self,
        update: impl FnOnce(&mut OnboardingWindow, &mut Window, &mut Context<OnboardingWindow>) -> R,
    ) -> R {
        let handle = self.onboarding_handle().expect("缺少新手引导窗口");
        self.cx.update(|_, cx| handle.update(cx, |view, window, cx| update(view, window, cx)).expect("更新引导窗口失败"))
    }

    fn right_click_at(&mut self, pos: Point<Pixels>) {
        self.cx.simulate_mouse_move(pos, None, Modifiers::none());
        self.draw(1);
        self.cx.simulate_event(MouseDownEvent {
            position: pos,
            button: MouseButton::Right,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        self.draw(1);
        self.cx.simulate_event(MouseUpEvent {
            position: pos,
            button: MouseButton::Right,
            modifiers: Modifiers::none(),
            click_count: 1,
        });
        self.draw(2);
    }

    fn right_click(&mut self, key: &str) -> Result<(), String> {
        let bounds = self.bounds(key).ok_or_else(|| format!("缺少可右键目标 {key}"))?;
        self.right_click_at(bounds.center());
        Ok(())
    }

    fn open_scene_manager(&mut self) {
        self.click("nav-scenes").expect("点击侧栏场景");
        let page = self.cx.update(|_, cx| self.shell.read(cx).page);
        assert_eq!(page, Page::Scenes, "场景页未打开");
        assert!(self.bounds("scene-list").is_some(), "缺少场景列表");
    }
}

#[gpui::test]
async fn scene_manager_scrolls_then_clicks_third_and_last_with_detail_selection(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 600.).await;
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

#[cfg(target_os = "linux")]
#[gpui::test]
async fn linux_copy_save_checks_loaded_and_confirmed_bytes_under_lock(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    let path = &h.config_path;
    let original = std::fs::read(path).unwrap();
    let external = format!("# 外部修改\n{}", scene_fixture()).into_bytes();
    let newer = format!("# 再次修改\n{}", scene_fixture()).into_bytes();
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.config.gestures[0].name = Some("保留草稿".into());
            // 模拟界面已检查通过，实际写入前另一个窗口改了文件。
            std::fs::write(path, &external).unwrap();
            assert!(!this.save_now(None, window, cx));
            assert_eq!(std::fs::read(path).unwrap(), external);
            let confirmed = model::DiskFileState::Present(external);
            std::fs::write(path, &newer).unwrap();
            assert!(!this.save_now(Some(confirmed), window, cx));
            assert!(this.is_dirty());
            assert_eq!(this.disk_baseline, model::DiskFileState::Present(original));
            assert_eq!(std::fs::read(path).unwrap(), newer);
            assert!(!settings::backup_path(path).exists());

            this.save(window, cx);
            assert!(this.confirm_overwrite_external);
            this.confirm_overwrite_action(window, cx);
            assert!(!this.is_dirty(), "{}", this.status);
            assert_eq!(std::fs::read(settings::backup_path(path)).unwrap(), newer);
            let saved = std::fs::read(path).unwrap();
            assert_eq!(saved, this.draft.config.to_toml().into_bytes());
            assert_eq!(this.disk_baseline, model::DiskFileState::Present(saved));

            // 用户确认磁盘文件已删除时，Missing 与未确认覆盖是两种不同状态。
            this.draft.config.gestures[0].name = Some("重新创建".into());
            std::fs::remove_file(path).unwrap();
            this.save(window, cx);
            assert_eq!(this.overwrite_disk_state, Some(model::DiskFileState::Missing));
            this.confirm_overwrite_action(window, cx);
            assert!(!this.is_dirty(), "{}", this.status);
            assert_eq!(std::fs::read(path).unwrap(), this.draft.config.to_toml().into_bytes());
            assert_eq!(std::fs::read(settings::backup_path(path)).unwrap(), newer);
        });
    });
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
async fn blacklist_scene_is_fixed_migrates_old_list_and_edits_processes(cx: &mut TestAppContext) {
    let mut fixture = scene_fixture();
    fixture.push_str("\n[general]\ndisabled_apps = [\"hades.exe\", \"java.exe\", \"penguinhotel-win64-shipping.exe\"]\n");
    let mut h = Harness::new_with_fixture(cx, 1200., 780., fixture).await;
    h.open_scene_manager();

    assert!(h.bounds("scene-blacklist").is_some(), "场景页应固定显示黑名单场景");
    h.click("scene-blacklist").expect("选中黑名单场景");
    assert!(h.cx.update(|_, cx| h.shell.read(cx).scene_blacklist_selected), "应切到黑名单场景");
    assert_eq!(
        h.cx.update(|_, cx| h.shell.read(cx).draft.blacklist().to_vec()),
        vec!["hades.exe".to_string(), "java.exe".to_string(), "penguinhotel-win64-shipping.exe".to_string()],
        "旧名单应原样出现在黑名单场景里"
    );
    for index in 0..3 {
        assert!(h.bounds(&format!("scene-blacklist-remove-{index}")).is_some(), "旧名单缺少可移除项 {index}");
    }

    // 一次粘贴多个程序（含路径与重复项），只取文件名并忽略大小写去重。
    h.click_detail("scene-blacklist-input").expect("点击黑名单输入框");
    h.cx.simulate_input("firefox.exe, C:\\Games\\Hades2.exe, JAVA.EXE");
    h.draw(2);
    h.click_detail("scene-blacklist-add").expect("点击添加");
    h.draw(2);
    assert_eq!(
        h.cx.update(|_, cx| h.shell.read(cx).draft.blacklist().to_vec()),
        vec![
            "hades.exe".to_string(),
            "java.exe".to_string(),
            "penguinhotel-win64-shipping.exe".to_string(),
            "firefox.exe".to_string(),
            "Hades2.exe".to_string(),
        ]
    );
    assert!(h.status().0, "增删黑名单应标为未保存");

    h.click_detail("scene-blacklist-remove-1").expect("移除第二项");
    assert_eq!(
        h.cx.update(|_, cx| h.shell.read(cx).draft.blacklist().to_vec()),
        vec![
            "hades.exe".to_string(),
            "penguinhotel-win64-shipping.exe".to_string(),
            "firefox.exe".to_string(),
            "Hades2.exe".to_string(),
        ]
    );
    assert!(gesture_core::config::app_disabled(
        h.cx.update(|_, cx| h.shell.read(cx).draft.blacklist().to_vec()).as_slice(),
        Some("HADES.EXE")
    ));

    // 切回用户场景仍能正常编辑，黑名单不参与普通场景。
    h.click_scene_row(0).expect("切回用户场景");
    assert!(!h.cx.update(|_, cx| h.shell.read(cx).scene_blacklist_selected), "应离开黑名单场景");
    assert_eq!(h.selected_scene(), 0);
    assert_eq!(h.process_input(), "s0a.exe");
    h.click("scene-blacklist").expect("再选黑名单");
    let before = std::fs::read(&h.config_path).expect("读保存前副本");
    h.click("save").expect("保存");
    let (dirty, kind, status) = h.status();
    assert!(!dirty, "保存后仍为未保存：{status}");
    assert_eq!(kind, StatusKind::Ok, "保存失败：{status}");
    let after = std::fs::read(&h.config_path).expect("读保存后副本");
    assert_ne!(before, after, "黑白名单改动应写入配置");
    let reread = Config::from_toml(std::str::from_utf8(&after).unwrap()).expect("重读失败");
    let draft = h.cx.update(|_, cx| h.shell.read(cx).draft.config.clone());
    assert_eq!(reread, draft);
    assert_eq!(
        reread.general.disabled_apps,
        vec!["hades.exe", "penguinhotel-win64-shipping.exe", "firefox.exe", "Hades2.exe"]
    );
    assert_eq!(reread.scenes.len(), 14, "黑名单不应被当成用户场景写入 scenes");

    // 没有用户场景的新配置里黑名单场景仍固定显示。
    let mut empty = Harness::new_with_fixture(cx, 1200., 780., "[general]\ndisabled_apps = [\"only.exe\"]\n".to_string()).await;
    empty.click("nav-scenes").expect("切到场景页");
    assert!(empty.bounds("scene-blacklist").is_some(), "空配置也应有黑名单场景");
    assert!(empty.bounds("scene-blacklist-remove-0").is_some(), "旧/现有名单应可见可删");
    assert_eq!(
        empty.cx.update(|_, cx| empty.shell.read(cx).draft.blacklist().to_vec()),
        vec!["only.exe".to_string()]
    );
}

#[gpui::test]
async fn screen_outline_every_slot_selects_its_editor(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 800.).await;
    h.click("nav-screen-edges").expect("切到触发角与摩擦边页");
    let slots = [
        ("left_top", ScreenSlot::Corner(ScreenCorner::LeftTop)),
        ("right_top", ScreenSlot::Corner(ScreenCorner::RightTop)),
        ("left_bottom", ScreenSlot::Corner(ScreenCorner::LeftBottom)),
        ("right_bottom", ScreenSlot::Corner(ScreenCorner::RightBottom)),
        ("top", ScreenSlot::Edge(ScreenEdge::Top)),
        ("bottom", ScreenSlot::Edge(ScreenEdge::Bottom)),
        ("left", ScreenSlot::Edge(ScreenEdge::Left)),
        ("right", ScreenSlot::Edge(ScreenEdge::Right)),
    ];
    for (key, slot) in slots {
        let target = format!("screen-slot-{key}");
        h.scroll_into_view("screen-edges-viewport", &target).expect("滚到槽位");
        h.click(&target).expect("点击槽位");
        assert_eq!(h.screen_slot(), Some(slot), "点击 {key} 应选中对应槽位");
        let editor = format!("screen-editor-{key}");
        h.scroll_into_view("screen-edges-viewport", &editor).expect("找到对应编辑器");
        assert!(h.bounds(&editor).is_some(), "{key} 缺少编辑器");
    }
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

#[gpui::test]
async fn screen_edges_schematic_edit_capture_and_persist_in_narrow_window(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 860., 760.).await;
    h.click("nav-screen-edges").expect("切到触发角与摩擦边页");
    h.draw(2);
    let viewport = h.bounds("screen-edges-viewport").expect("缺少页面视口");
    assert!(viewport.right() <= px(860.5), "窄窗下页面超出窗口：{viewport:?}");

    // 轮廓示意图：四角是 56×56 的圆弧热区，四边是外侧直线热区，默认选中左下角。
    let panel = h.bounds("screen-edge-panel").expect("缺少边角面板");
    assert!(panel.left() >= viewport.left() - px(0.5) && panel.right() <= viewport.right() + px(0.5), "面板超出窄窗");
    let hot_switch = h.bounds("screen-enable-hot").expect("缺少启用触发角开关");
    assert!(hot_switch.bottom() <= panel.top() + px(0.5), "总开关应在面板上方独立成行");
    assert_eq!(h.screen_slot(), Some(ScreenSlot::Corner(ScreenCorner::LeftBottom)), "默认应选中左下角");
    let mut slots = std::collections::HashMap::new();
    for key in ["left_top", "right_top", "left_bottom", "right_bottom", "top", "bottom", "left", "right"] {
        let bounds = h.bounds(&format!("screen-slot-{key}")).unwrap_or_else(|| panic!("缺少槽位 {key}"));
        assert!(bounds.left() >= panel.left() - px(0.5) && bounds.right() <= panel.right() + px(0.5), "{key} 超出面板");
        assert!(bounds.top() >= panel.top() - px(0.5) && bounds.bottom() <= panel.bottom() + px(0.5), "{key} 超出面板");
        slots.insert(key, bounds);
    }
    for key in ["left_top", "right_top", "left_bottom", "right_bottom"] {
        let bounds = slots[key];
        assert!((bounds.size.width - px(56.)).abs() <= px(3.) && (bounds.size.height - px(56.)).abs() <= px(3.), "{key} 角弧热区应约为 56×56，实际 {:?}×{:?}", bounds.size.width, bounds.size.height);
    }
    for key in ["top", "bottom"] {
        let bounds = slots[key];
        assert!((bounds.size.width - px(240.)).abs() <= px(3.) && (bounds.size.height - px(28.)).abs() <= px(3.), "{key} 边线热区尺寸不对：{:?}×{:?}", bounds.size.width, bounds.size.height);
    }
    for key in ["left", "right"] {
        let bounds = slots[key];
        assert!((bounds.size.width - px(28.)).abs() <= px(3.) && (bounds.size.height - px(120.)).abs() <= px(3.), "{key} 边线热区尺寸不对：{:?}×{:?}", bounds.size.width, bounds.size.height);
    }
    // 相对位置：边线在屏幕轮廓外侧，四角在对应角落外侧。
    assert!(slots["top"].center().y < slots["left_top"].center().y);
    assert!(slots["bottom"].center().y > slots["left_bottom"].center().y);
    assert!(slots["left"].center().x < slots["left_top"].center().x);
    assert!(slots["right"].center().x > slots["right_top"].center().x);
    assert!(slots["left_top"].center().x < slots["right_top"].center().x);
    assert!(slots["left_top"].center().y < slots["left_bottom"].center().y);
    assert!(slots["top"].center().x > slots["left_top"].center().x && slots["top"].center().x < slots["right_top"].center().x);
    let editor = h.bounds("screen-editor-left_bottom").expect("默认选中槽位应显示编辑器");
    assert!(editor.left() >= panel.left() - px(0.5) && editor.right() <= panel.right() + px(0.5), "编辑器应在同一面板内");
    assert!(editor.top() >= panel.top() - px(0.5), "编辑器应在轮廓下方");

    let corner = ScreenSlot::Corner(ScreenCorner::LeftTop);
    h.click("screen-slot-left_top").expect("点击左上角槽位");
    assert_eq!(h.screen_slot(), Some(corner), "点击槽位应切换选中");
    let editor = h.bounds("screen-editor-left_top").expect("点击后应显示左上角编辑器");
    assert!(editor.left() >= panel.left() - px(0.5) && editor.right() <= panel.right() + px(0.5), "切换后编辑器仍在同一面板内");
    assert!(editor.top() >= panel.top() - px(0.5) && editor.bottom() <= panel.bottom() + px(0.5), "编辑器被面板裁切");

    // 动作下拉：先选「什么也不做」，再选「按键序列」并用快捷键录入捕获。
    h.scroll_into_view("screen-edges-viewport", "screen-action-kind-trigger").expect("滚动到动作下拉");
    h.click("screen-action-kind-trigger").expect("打开动作下拉");
    h.scroll_into_view("screen-edges-viewport", "screen-action-kind-option-0").expect("滚动到下拉项");
    h.click("screen-action-kind-option-0").expect("选择什么也不做");
    assert!(h.screen_action(corner).is_none(), "什么也不做未清空动作");
    h.scroll_into_view("screen-edges-viewport", "screen-action-kind-trigger").expect("滚动到动作下拉");
    h.click("screen-action-kind-trigger").expect("再次打开动作下拉");
    h.scroll_into_view("screen-edges-viewport", "screen-action-kind-option-1").expect("滚动到按键序列");
    h.click("screen-action-kind-option-1").expect("选择按键序列");
    assert!(matches!(h.screen_action(corner), Some(ScreenAction { action: Action::Keys { .. }, .. })), "选择动作类型未写入草稿");
    h.scroll_into_view("screen-edges-viewport", "screen-input-name").expect("滚动到名称输入框");
    h.click("screen-input-name").expect("点击名称输入框");
    h.cx.simulate_input("corner");
    h.draw(2);
    h.scroll_into_view("screen-edges-viewport", "screen-action-record").expect("滚动到快捷键录入");
    h.click("screen-action-record").expect("点击快捷键录入");
    assert!(h.cx.update(|_, cx| h.shell.read(cx).is_capturing(CaptureTarget::ScreenAction(corner))), "未进入快捷键捕获");
    h.cx.simulate_keystrokes("ctrl-v");
    h.draw(2);
    match h.screen_action(corner) {
        Some(ScreenAction { name: Some(name), action: Action::Keys { sequence } }) => {
            assert_eq!(name, "corner", "名称未写入草稿");
            let chords = sequence.chords();
            assert_eq!(chords.len(), 1, "应捕获为一段组合键");
            assert_eq!(chords[0], &["ctrl".to_string(), "v".to_string()][..], "快捷键未写入草稿");
        }
        other => panic!("左上角动作不对：{other:?}"),
    }

    // 顶部总开关可以切换。
    h.scroll_into_view("screen-edges-viewport", "screen-enable-hot").expect("滚动到启用触发角开关");
    h.click("screen-enable-hot").expect("点击启用触发角开关");
    assert!(!h.enable_hot_corners(), "启用触发角开关未关掉");
    h.click("screen-enable-hot").expect("再次点击启用触发角开关");
    assert!(h.enable_hot_corners(), "启用触发角开关未恢复");
    h.scroll_into_view("screen-edges-viewport", "screen-enable-rub").expect("滚动到启用摩擦边开关");
    h.click("screen-enable-rub").expect("点击启用摩擦边开关");
    assert!(!h.enable_rub_edges(), "启用摩擦边开关未关掉");

    // 切到左边缘，用下拉选命令行并填写命令与开关。
    let edge = ScreenSlot::Edge(ScreenEdge::Left);
    h.scroll_into_view("screen-edges-viewport", "screen-slot-left").expect("滚动到左边缘槽位");
    h.click("screen-slot-left").expect("点击左边缘槽位");
    assert_eq!(h.screen_slot(), Some(edge), "点击边缘槽位应切换选中");
    assert!(h.bounds("screen-editor-left").is_some(), "左边缘编辑器应显示在同一面板右侧");
    h.scroll_into_view("screen-edges-viewport", "screen-action-kind-trigger").expect("滚动到动作下拉");
    h.click("screen-action-kind-trigger").expect("打开动作下拉");
    h.scroll_into_view("screen-edges-viewport", "screen-action-kind-option-3").expect("滚动到命令行");
    h.click("screen-action-kind-option-3").expect("选择命令行");
    h.scroll_into_view("screen-edges-viewport", "screen-input-action").expect("滚动到命令输入框");
    h.click("screen-input-action").expect("点击命令输入框");
    h.cx.simulate_input("echo hi");
    h.draw(2);
    h.scroll_into_view("screen-edges-viewport", "screen-shell-show").expect("滚动到显示命令行窗口开关");
    h.click("screen-shell-show").expect("点击显示命令行窗口开关");
    match h.screen_action(edge) {
        Some(ScreenAction { action: Action::Shell { command, show_window, auto_set_working_dir, .. }, .. }) => {
            assert_eq!(command, "echo hi", "命令未写入草稿");
            assert!(show_window, "显示命令行窗口开关未写入草稿");
            assert!(!auto_set_working_dir, "工作目录开关不应被误改");
        }
        other => panic!("左边缘动作不对：{other:?}"),
    }

    // 保存到隔离副本并重读核对。
    let before_disk = std::fs::read(&h.config_path).expect("读取保存前副本");
    h.click("save").expect("点击保存");
    let (dirty, kind, status) = h.status();
    assert!(!dirty, "保存后仍为未保存：{status}");
    assert_eq!(kind, StatusKind::Ok, "保存状态不是成功：{status}");
    let after_disk = std::fs::read(&h.config_path).expect("读取保存后副本");
    assert_ne!(before_disk, after_disk, "保存未写盘");
    let reread = std::str::from_utf8(&after_disk)
        .ok()
        .and_then(|text| Config::from_toml(text).ok())
        .expect("重读保存后的配置失败");
    let draft = h.cx.update(|_, cx| h.shell.read(cx).draft.config.clone());
    assert_eq!(reread, draft, "重读配置与草稿不一致");
    assert!(reread.recognizer.enable_hot_corners, "启用触发角开关未保存");
    assert!(!reread.recognizer.enable_rub_edges, "启用摩擦边开关未保存");
    match reread.screen_action(corner) {
        Some(ScreenAction { name: Some(name), action: Action::Keys { sequence } }) => {
            assert_eq!(name, "corner");
            assert_eq!(sequence.chords()[0], &["ctrl".to_string(), "v".to_string()][..]);
        }
        other => panic!("保存后的左上角动作不对：{other:?}"),
    }
    match reread.screen_action(edge) {
        Some(ScreenAction { action: Action::Shell { command, show_window, .. }, .. }) => {
            assert_eq!(command, "echo hi");
            assert!(show_window);
        }
        other => panic!("保存后的左边缘动作不对：{other:?}"),
    }
}

#[gpui::test]
async fn test_page_trigger_capture_records_mouse_and_modifiers(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 900.).await;
    h.click("nav-test").expect("切到测试页");
    h.draw(2);
    h.scroll_into_view("test-viewport", "test-trigger-capture").expect("滚动到触发方式");
    h.click("test-trigger-capture").expect("点击触发方式录入");
    assert!(h.cx.update(|_, cx| h.shell.read(cx).is_capturing(CaptureTarget::TestTrigger)), "未进入触发方式捕获");
    let pos = h.bounds("test-trigger-capture").expect("缺少触发方式框").center();
    let mut modifiers = Modifiers::none();
    modifiers.control = true;
    modifiers.alt = true;
    h.capture_mouse_click(pos, MouseButton::Middle, modifiers);
    assert_eq!(h.test_trigger(), TriggerKey::Middle, "起手键未录入");
    assert_eq!(h.test_modifiers(), vec![Modifier::Ctrl, Modifier::Alt], "修饰键未录入");
    assert!(!h.cx.update(|_, cx| h.shell.read(cx).is_capturing(CaptureTarget::TestTrigger)), "松开后应结束捕获");
}

#[gpui::test]
async fn gesture_detail_trigger_and_hotkey_capture_updates_draft(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 900.).await;
    h.select_rule(0);
    h.scroll_into_view("detail-viewport", "detail-trigger-capture").expect("滚动到触发方式录入框");
    h.click("detail-trigger-capture").expect("点击触发方式录入框");
    assert!(h.cx.update(|_, cx| h.shell.read(cx).is_capturing(CaptureTarget::RuleTrigger)), "未进入触发方式捕获");
    let pos = h.bounds("detail-trigger-capture").expect("缺少触发方式录入框").center();
    let mut modifiers = Modifiers::none();
    modifiers.control = true;
    modifiers.shift = true;
    h.capture_mouse_click(pos, MouseButton::Middle, modifiers);
    assert_eq!(h.rule_trigger(0), TriggerKey::Middle, "起手键未写入草稿");
    assert_eq!(h.rule_modifiers(0), vec![Modifier::Ctrl, Modifier::Shift], "修饰键未写入草稿");

    h.scroll_into_view("detail-viewport", "detail-action-record").expect("滚动到快捷键录入");
    h.click("detail-action-record").expect("点击快捷键录入");
    assert!(h.cx.update(|_, cx| h.shell.read(cx).is_capturing(CaptureTarget::RuleAction)), "未进入快捷键捕获");
    h.cx.simulate_keystrokes("ctrl-alt-x");
    h.draw(2);
    match h.rule_action(0) {
        Action::Keys { sequence: gesture_core::action::KeySequence::Chord(keys) } => {
            assert_eq!(keys, vec!["ctrl".to_string(), "alt".to_string(), "x".to_string()], "录入的快捷键未写入草稿");
        }
        other => panic!("快捷键动作不对：{other:?}"),
    }

    // Esc 取消录入，不改动已保存的快捷键。
    h.scroll_into_view("detail-viewport", "detail-action-record").expect("滚回快捷键录入");
    h.click("detail-action-record").expect("再次点击快捷键录入");
    h.cx.simulate_keystrokes("escape");
    h.draw(2);
    assert!(!h.cx.update(|_, cx| h.shell.read(cx).is_capturing(CaptureTarget::RuleAction)), "Esc 应取消快捷键捕获");
    match h.rule_action(0) {
        Action::Keys { sequence: gesture_core::action::KeySequence::Chord(keys) } => {
            assert_eq!(keys, vec!["ctrl".to_string(), "alt".to_string(), "x".to_string()], "取消后不应改动动作");
        }
        other => panic!("取消后快捷键动作不对：{other:?}"),
    }
}

#[gpui::test]
async fn trajectory_preview_layers_white_border_under_the_colored_line(cx: &mut TestAppContext) {
    let stroke = [Direction::E, Direction::SE, Direction::S, Direction::NE];
    let (width, height) = (160.0f32, 72.0f32);
    let halo = trajectory_svg(&stroke, width, height, true).expect("缺少白色底边 SVG");
    let core = trajectory_svg(&stroke, width, height, false).expect("缺少彩色线 SVG");
    let (halo_image, core_image) = cx.update(|cx| {
        let renderer = cx.svg_renderer();
        (
            renderer.render_single_frame(&halo, 1.0).expect("白边 SVG 栅格化失败"),
            renderer.render_single_frame(&core, 1.0).expect("彩线 SVG 栅格化失败"),
        )
    });
    assert_eq!(halo_image.size(0), core_image.size(0), "两层 SVG 尺寸应一致");
    let size = halo_image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    assert!(w >= 80 && h >= 36, "栅格化尺寸过小：{w}×{h}");
    let hb = halo_image.as_bytes(0).expect("白边层缺像素");
    let cb = core_image.as_bytes(0).expect("彩线层缺像素");
    let bg = (28.0f32, 32.0f32, 40.0f32);
    let core_ink = (47.0f32, 91.0f32, 255.0f32);
    let peak = hb.chunks_exact(4).map(|pixel| pixel[3]).max().unwrap();
    assert!((59..=63).contains(&peak), "淡轮廓应保持约 24% 不透明度，实际峰值 {peak}");
    let mut white = Vec::new();
    let mut colored = Vec::new();
    let mut soft_halo = 0usize;
    let mut soft_core = 0usize;
    for y in 0..h {
        for x in 0..w {
            let index = (y * w + x) * 4;
            let ha = hb[index + 3];
            let ca = cb[index + 3];
            if ha > 0 && ha < peak {
                soft_halo += 1;
            }
            if ca > 0 && ca < 255 {
                soft_core += 1;
            }
            let ha_f = ha as f32 / 255.0;
            let ca_f = ca as f32 / 255.0;
            let mix = |base: f32, under: f32, over: f32| {
                (base * (1.0 - ha_f) + under * ha_f) * (1.0 - ca_f) + over * ca_f
            };
            let (r, g, b) = (
                mix(bg.0, 255.0, core_ink.0),
                mix(bg.1, 255.0, core_ink.1),
                mix(bg.2, 255.0, core_ink.2),
            );
            if ha > 12 && ca < 20 && r > bg.0 + 8.0 && g > bg.1 + 8.0 && b > bg.2 + 8.0 {
                white.push((x, y));
            }
            if ca > 200 && r < 120.0 && b > 190.0 {
                colored.push((x, y));
            }
        }
    }
    assert!(!colored.is_empty(), "彩线层没有渲染出蓝色线芯");
    assert!(!white.is_empty(), "白色底边层没有渲染出来");
    assert!(soft_halo > 0, "白边外缘没有抗锯齿过渡");
    assert!(soft_core > 0, "彩线边缘没有抗锯齿过渡");
    // 白色底边必须紧贴彩线外侧（放大到栅格化比例后距离不超过几像素）。
    let scale = (w as f32 / width).max(h as f32 / height);
    let reach = (6.0 * scale).ceil() as i32;
    let near_white = white.iter().any(|&(wx, wy)| {
        colored
            .iter()
            .any(|&(cx, cy)| (wx as i32 - cx as i32).abs() <= reach && (wy as i32 - cy as i32).abs() <= reach)
    });
    assert!(near_white, "白边没有包在彩线外侧");
}

#[gpui::test]
async fn navigation_lists_scenes_tab_and_drops_record_tab(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    let order = ["gestures", "scenes", "screen-edges", "test", "options", "transfer", "quickstart", "about"];
    let tops: Vec<f32> = order
        .iter()
        .map(|id| {
            let key = format!("nav-{id}");
            h.bounds(&key).unwrap_or_else(|| panic!("缺少侧栏项 {key}")).top().as_f32()
        })
        .collect();
    for pair in tops.windows(2) {
        assert!(pair[1] > pair[0], "侧栏顺序应为 手势→场景→触发角→测试→选项→导入导出→快速入门→关于：{tops:?}");
    }
    // 分组分隔线让相邻组之间的间距明显大于组内间距。
    let in_group = h.bounds("nav-scenes").unwrap().top().as_f32() - h.bounds("nav-gestures").unwrap().top().as_f32();
    let between_groups = h.bounds("nav-options").unwrap().top().as_f32() - h.bounds("nav-test").unwrap().top().as_f32();
    assert!(between_groups > in_group + 1.0, "功能分组之间应有分隔间距：{in_group} vs {between_groups}");
    assert!(h.bounds("nav-record").is_none(), "录制不应再有独立标签页");
    h.click("nav-scenes").expect("点击场景标签页");
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).page), Page::Scenes);
    assert!(h.bounds("scene-list").is_some(), "场景页应显示场景列表");
    h.click("nav-gestures").expect("切回手势页");
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).page), Page::Gestures);
}

#[cfg(target_os = "linux")]
#[gpui::test]
async fn recording_disconnect_releases_the_modal(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            let (sender, receiver) = mpsc::channel();
            this.record_session = Some(RecordSession {
                token: 1,
                receiver: Arc::new(Mutex::new(receiver)),
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            sender.send(RecordMessage::Started(Ok(()))).unwrap();
            assert!(this.poll_record_session(cx));
            drop(sender);
            assert!(!this.poll_record_session(cx));
            assert!(!this.record_locked());
            assert!(this.status.contains("录制连接已关闭"));
        });
    });
}

#[gpui::test]
async fn recording_shows_modal_dialog_that_cancels_by_button_and_escape(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    let open_demo = |h: &mut Harness| {
        h.cx.update(|_, cx| {
            h.shell
                .update(cx, |this, cx| this.demo_record_preview(true, vec![Direction::N], cx));
        });
        h.draw(2);
    };
    open_demo(&mut h);
    assert!(h.bounds("record-dialog").is_some(), "录制时应弹出正在录制手势的窗口");
    assert!(h.bounds("record-save").is_some(), "录制弹窗缺少保存按钮");
    assert!(h.bounds("record-cancel").is_some(), "录制弹窗缺少取消按钮");
    assert_eq!(
        h.cx.update(|_, cx| h.shell.read(cx).page),
        Page::Gestures,
        "录制弹窗不应切换离开当前页"
    );
    h.click("record-cancel").expect("点击取消录制");
    assert!(!h.cx.update(|_, cx| h.shell.read(cx).record_locked()), "取消后录制弹窗状态应清除");
    let (_, kind, status) = h.status();
    assert_eq!(kind, StatusKind::Info, "取消后应回到普通提示：{status}");
    assert!(status.contains("取消录制"), "缺少取消录制反馈：{status}");

    open_demo(&mut h);
    assert!(h.cx.update(|_, cx| h.shell.read(cx).record_locked()));
    h.cx.simulate_keystrokes("escape");
    h.draw(2);
    assert!(!h.cx.update(|_, cx| h.shell.read(cx).record_locked()), "Esc 应作废并关闭录制弹窗");
    let (_, _, status) = h.status();
    assert!(status.contains("取消录制"), "Esc 取消缺少反馈：{status}");
}

#[cfg(windows)]
#[gpui::test]
async fn elevation_takeover_updates_feedback_and_permission_without_closing(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.click("nav-options").expect("切到选项页");
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            this.elevating_since = Some(Instant::now());
            this.elevation = Some(settings::Elevation { state: settings::State::Normal, detail: String::new() });
            this.elevation_feedback = Some(ElevationFeedback::Waiting);
            cx.notify();
        });
    });
    h.draw(2);
    assert!(h.bounds("opt-elevate").is_some(), "等待 UAC 时选项页仍应保持显示");
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| this.on_takeover_ready(cx));
    });
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.elevating_since.is_none(), "接管完成后应结束等待态");
        assert_eq!(shell.elevation.as_ref().map(|e| e.state), Some(settings::State::Elevated));
        assert_eq!(shell.elevation_feedback, Some(ElevationFeedback::Success));
        assert!(shell.status.contains("已提权"), "缺少提权成功反馈：{}", shell.status);
        assert!(!shell.can_elevate(), "已提权后不应允许再次提权");
    });
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).page), Page::Options, "接管后应留在原页面");
}

fn scene_drag_fixture() -> String {
    "[general]\ndisabled_apps = [\"blocked.exe\"]\n\n[[scenes]]\nid = \"alpha\"\nname = \"甲\"\nmatch = [{ process = \"a.exe\" }, { process = \"a2.exe\" }]\n\n[[scenes]]\nid = \"beta\"\nname = \"乙\"\nmatch = [{ process = \"b.exe\" }]\n\n[[scenes]]\nid = \"gamma\"\nname = \"丙\"\nmatch = [{ process = \"c.exe\" }]\n\n[[gestures]]\nstroke = [\"E\"]\nscene = \"beta\"\nname = \"乙手势\"\naction = { type = \"window\", op = \"close\" }\n\n[[gestures]]\nstroke = [\"S\"]\nname = \"全局\"\naction = { type = \"window\", op = \"minimize\" }\n"
        .to_string()
}

#[gpui::test]
async fn scene_rows_drag_reorder_keeps_selection_edits_bindings_and_persists_across_reopen(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., scene_drag_fixture()).await;
    h.click("nav-scenes").expect("切到场景页");
    h.draw(2);
    let blacklist_before = h.bounds("scene-blacklist").expect("缺少固定黑名单场景行");
    // 原位拖动不改变顺序、不标记未保存
    h.drag_scene_row(0, 0).expect("原位拖动");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["alpha", "beta", "gamma"], "原位拖动不应改变顺序");
        assert!(!shell.is_dirty(), "原位拖动不应标记未保存");
    });

    // 选中乙并留下未保存的匹配改动
    h.click("scene-select-1").expect("选中乙场景");
    h.draw(2);
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.set_scene_match_field(1, 0, ScopeField::Process, "b-edited.exe".to_string());
            this.note_draft_changed();
            this.sync_scene_inputs(window, cx);
            cx.notify();
        });
    });
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.is_dirty(), "修改匹配后应标记未保存");
        assert_eq!(shell.scene_selected, 1);
        assert_eq!(shell.draft.config.gestures[0].scene.as_deref(), Some("beta"));
    });

    // 拖动未选中的丙到首位：顺序变化，选中项仍跟随乙，匹配条目与输入框不丢
    h.drag_scene_row(2, 0).expect("拖动丙到首位");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["gamma", "alpha", "beta"]);
        assert_eq!(shell.scene_selected, 2, "选中项应跟随乙到新位置");
        assert_eq!(shell.draft.config.scenes[2].matches[0].process.as_deref(), Some("b-edited.exe"), "乙的未保存匹配改动应跟随");
        assert_eq!(shell.scene_match_selected, 0);
        assert_eq!(shell.scene_input(ScopeField::Process).map(|input| input.read(cx).value().to_string()).as_deref(), Some("b-edited.exe"), "输入框应跟随选中的乙");
        assert_eq!(shell.draft.config.scenes[1].matches.iter().map(|m| m.process.clone().unwrap_or_default()).collect::<Vec<_>>(), vec!["a.exe", "a2.exe"], "甲的匹配条目与顺序不应丢失");
        assert_eq!(shell.scene_blacklist_selected, false);
        assert!(shell.is_dirty());
        assert_eq!(shell.draft.config.gestures[0].scene.as_deref(), Some("beta"), "手势关联仍指向乙");
        assert_eq!(shell.draft.config.gestures[1].scene, None, "全局手势不受影响");
    });
    assert_eq!(h.bounds("scene-blacklist").expect("黑名单行仍存在"), blacklist_before, "黑名单固定项位置不应随自定义场景排序移动");
    let before_save = std::fs::read_to_string(&h.config_path).expect("读取保存前副本");

    // 再把选中的乙拖到首位：选中项随拖拽场景移动，输入框同步到乙
    h.drag_scene_row(2, 0).expect("拖动乙到首位");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["beta", "gamma", "alpha"]);
        assert_eq!(shell.scene_selected, 0, "选中项应跟随被拖动的乙");
        assert_eq!(shell.scene_input(ScopeField::Process).map(|input| input.read(cx).value().to_string()).as_deref(), Some("b-edited.exe"));
        assert_eq!(shell.draft.config.scenes[0].matches.len(), 1);
        assert_eq!(shell.draft.config.scenes[2].matches.len(), 2);
        assert_eq!(shell.draft.config.gestures[0].scene.as_deref(), Some("beta"));
    });
    assert_eq!(std::fs::read_to_string(&h.config_path).expect("读取保存前副本"), before_save, "拖动排序与编辑不应自动保存");

    h.click("save").expect("点击保存");
    h.draw(2);
    h.cx.update(|_, cx| {
        assert!(!h.shell.read(cx).is_dirty(), "保存后应清除未保存标记");
    });
    let saved_text = std::fs::read_to_string(&h.config_path).expect("读取保存后的配置");
    let saved = Config::from_toml(&saved_text).expect("重读保存后的配置");
    assert_eq!(saved.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["beta", "gamma", "alpha"], "排序应随配置保存");
    assert_eq!(saved.scenes[0].matches[0].process.as_deref(), Some("b-edited.exe"));
    assert_eq!(saved.gestures[0].scene.as_deref(), Some("beta"));

    // 重开：用保存出的配置新建窗口，列表顺序和编辑值保持不变
    let mut reopened = Harness::new_with_fixture(cx, 1200., 780., saved_text.clone()).await;
    reopened.click("nav-scenes").expect("重开切到场景页");
    reopened.draw(2);
    reopened.cx.update(|_, cx| {
        let shell = reopened.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["beta", "gamma", "alpha"], "重开后顺序应保留");
        assert_eq!(shell.draft.config.scenes[0].name, "乙");
    });
    reopened.click("scene-select-0").expect("重开后选中乙");
    reopened.draw(2);
    assert_eq!(reopened.process_input(), "b-edited.exe", "重开后乙的匹配仍是保存值");
}

#[gpui::test]
async fn scene_drag_reorder_keeps_cross_scene_overlap_block_and_save_message(cx: &mut TestAppContext) {
    let overlap = "[recognizer]\nfuzz = 0\n\n[[scenes]]\nid = \"one\"\nname = \"一\"\nmatch = [{ process = \"same.exe\" }]\n\n[[scenes]]\nid = \"two\"\nname = \"二\"\nmatch = [{ process = \"same.exe\" }]\n\n[[gestures]]\nscene = \"one\"\nstroke = [\"E\"]\naction = { type = \"window\", op = \"close\" }\n\n[[gestures]]\nscene = \"two\"\nstroke = [\"E\"]\naction = { type = \"window\", op = \"minimize\" }\n";
    let mut h = Harness::new_with_fixture(cx, 1200., 780., overlap.to_string()).await;
    h.click("nav-scenes").expect("切到场景页");
    h.draw(2);
    let before_disk = std::fs::read(&h.config_path).expect("读取保存前副本");
    h.drag_scene_row(0, 1).expect("拖动重叠场景调序");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["two", "one"]);
        assert!(shell.is_dirty());
        let issue = strokeflow_settings_core::validate(&shell.draft.config).expect_err("重叠场景调序后仍应非法");
        assert!(issue.message.contains("可能命中同一个窗口") && issue.message.contains("保存后两条都不会触发"), "保存拦截提示口径变了：{}", issue.message);
    });
    h.click("save").expect("点击保存");
    h.draw(2);
    let (dirty, kind, status) = h.status();
    assert!(dirty, "保存被拦下后仍应为未保存");
    assert_eq!(kind, StatusKind::Error, "保存应报错并拦截：{status}");
    assert!(status.contains("可能命中同一个窗口") && status.contains("保存后两条都不会触发"), "界面拦截提示应保持原规则：{status}");
    assert_eq!(std::fs::read(&h.config_path).expect("读取保存后副本"), before_disk, "被拦截时不应改写配置文件");
}

#[gpui::test]
async fn duplicate_scene_ids_drag_the_selected_row_without_touching_disk(cx: &mut TestAppContext) {
    let fixture = "[[scenes]]\nid = \"same\"\nname = \"甲\"\nmatch = [{ process = \"a.exe\" }]\n\n[[scenes]]\nid = \"same\"\nname = \"乙\"\nmatch = [{ process = \"b.exe\" }]\n\n[[scenes]]\nid = \"other\"\nname = \"丙\"\nmatch = [{ process = \"c.exe\" }]\n";
    let mut h = Harness::new_with_fixture(cx, 1200., 780., fixture.to_string()).await;
    h.click("nav-scenes").expect("重复 ID 配置应能进入场景编辑器");
    h.click("scene-select-1").expect("选中乙");
    let before_disk = std::fs::read(&h.config_path).expect("读取保存前磁盘快照");

    h.drag_scene_row(1, 2).expect("把乙拖到丙的位置");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.iter().map(|scene| scene.name.as_str()).collect::<Vec<_>>(), vec!["甲", "丙", "乙"], "拖动乙不能误移同 ID 的甲");
        assert_eq!(shell.draft.config.scenes[2].matches[0].process.as_deref(), Some("b.exe"));
        assert_eq!(shell.draft.config.scenes[0].matches[0].process.as_deref(), Some("a.exe"));
        assert_eq!(shell.scene_selected, 2, "选中项应跟随乙");
    });
    assert_eq!(std::fs::read(&h.config_path).unwrap(), before_disk, "控件拖动后、保存前不应写盘");

    h.click("save").expect("尝试保存重复 ID 配置");
    assert_eq!(std::fs::read(&h.config_path).unwrap(), before_disk, "重复 ID 校验失败时仍不应写盘");
}

fn gesture_drag_fixture() -> String {
    "[[scenes]]\nid = \"work\"\nname = \"工作\"\nmatch = [{ process = \"work.exe\" }]\n\n[[gestures]]\nstroke = [\"E\"]\nname = \"全局0\"\naction = { type = \"window\", op = \"close\" }\n\n[[gestures]]\nstroke = [\"W\"]\nname = \"全局1\"\naction = { type = \"window\", op = \"minimize\" }\n\n[[gestures]]\nstroke = [\"S\"]\nscene = \"work\"\nname = \"场景0\"\naction = { type = \"window\", op = \"maximize\" }\n\n[[gestures]]\nstroke = [\"N\"]\nname = \"全局2\"\naction = { type = \"window\", op = \"top_most\" }\n\n[[gestures]]\nstroke = [\"E\"]\nscene = \"work\"\nname = \"场景1\"\naction = { type = \"window\", op = \"close\" }\n"
        .to_string()
}

#[gpui::test]
async fn gesture_rows_drag_reorder_within_group_keep_selection_edits_and_persist_across_reopen(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., gesture_drag_fixture()).await;
    h.click("nav-gestures").expect("切到手势页");
    h.draw(2);
    let before_save = std::fs::read(&h.config_path).expect("读取拖动前磁盘快照");
    assert!(h.bounds("gesture-row-0").is_some() && h.bounds("gesture-row-1").is_some() && h.bounds("gesture-row-3").is_some(), "全局组应默认展开并显示三条全局手势");

    // 选中全局1并留下未保存的名称改动
    h.select_rule(1);
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.set_name("全局1改".to_string());
            this.mark_rule_dirty(1);
            this.note_draft_changed();
            this.sync_inputs(window, cx);
            cx.notify();
        });
    });
    h.draw(2);
    let moved_before = h.cx.update(|_, cx| h.shell.read(cx).draft.config.gestures[0].clone());
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.selected(), Some(1));
        assert!(shell.is_dirty());
        assert!(shell.dirty_rules.contains(&1));
    });

    // 拖动未选中的全局0到全局2位置：组内顺序变化，选中与编辑内容仍跟随全局1改
    h.drag_gesture_row(0, 3).expect("拖动全局0到全局2位置");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.gestures.iter().map(|r| r.name.as_deref().unwrap_or_default()).collect::<Vec<_>>(), vec!["全局1改", "场景0", "全局2", "全局0", "场景1"]);
        assert_eq!(shell.draft.config.gestures[3], moved_before, "调序不改变被移动手势的场景、动作与匹配字段");
        assert_eq!(shell.draft.selected(), Some(0), "选中项应跟随全局1改到新下标");
        assert_eq!(shell.draft.config.gestures[0].name.as_deref(), Some("全局1改"));
        assert!(shell.dirty_rules.contains(&0), "该规则的脏标记应跟随规则移动");
        assert!(!shell.dirty_rules.contains(&3), "被拖动但未修改内容的规则不应误标脏");
        assert_eq!(shell.name.read(cx).value().as_ref(), "全局1改", "名称输入框应保持全局1改");
        assert!(shell.is_dirty());
    });

    // 展开场景分组，验证跨分组拖动被拒绝且不改配置
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| this.toggle_group("s:work".to_string(), cx));
    });
    h.draw(2);
    assert!(h.bounds("gesture-row-1").is_some() && h.bounds("gesture-row-4").is_some(), "展开后应显示场景组两条手势");
    let before_cross = h.cx.update(|_, cx| h.shell.read(cx).draft.config.clone());
    h.drag_gesture_row(0, 1).expect("跨组拖动");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config, before_cross, "跨分组拖动不应改变任何顺序或字段");
        assert!(shell.status.contains("只能在同一分组内拖动排序"), "跨分组拖动应给出提示：{}", shell.status);
    });

    // 场景分组内拖动：场景0 与 场景1 互换位置
    h.drag_gesture_row(1, 4).expect("场景组内拖动");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.gestures.iter().map(|r| r.name.as_deref().unwrap_or_default()).collect::<Vec<_>>(), vec!["全局1改", "全局2", "全局0", "场景1", "场景0"]);
        assert_eq!(shell.draft.config.gestures[3].scene.as_deref(), Some("work"));
        assert_eq!(shell.draft.config.gestures[4].scene.as_deref(), Some("work"));
        assert_eq!(shell.draft.config.gestures[3].action, Action::Window { op: WindowOp::Close });
        assert_eq!(shell.draft.config.gestures[4].action, Action::Window { op: WindowOp::Maximize });
        assert_eq!(shell.draft.config.gestures[0].scene, None, "全局手势仍保持全局归属");
        assert_eq!(shell.draft.selected(), Some(0), "拖动别的分组不应串改当前选中");
    });
    assert_eq!(std::fs::read(&h.config_path).expect("读取保存前副本"), before_save, "多次控件拖动后、保存前不应写盘");

    h.click("save").expect("点击保存");
    h.draw(2);
    let saved_text = std::fs::read_to_string(&h.config_path).expect("读取保存后的配置");
    let saved = Config::from_toml(&saved_text).expect("重读保存后的配置");
    assert_eq!(saved.gestures.iter().map(|r| r.name.as_deref().unwrap_or_default()).collect::<Vec<_>>(), vec!["全局1改", "全局2", "全局0", "场景1", "场景0"], "手势顺序应随配置保存");
    assert_eq!(saved.gestures[3].scene.as_deref(), Some("work"));
    assert_eq!(saved.gestures[3].action, Action::Window { op: WindowOp::Close });

    // 重开：顺序、编辑值、普通点击与右键菜单都保持可用
    let mut reopened = Harness::new_with_fixture(cx, 1200., 780., saved_text.clone()).await;
    reopened.click("nav-gestures").expect("重开切到手势页");
    reopened.draw(2);
    reopened.cx.update(|_, cx| {
        assert_eq!(reopened.shell.read(cx).draft.config.gestures.iter().map(|r| r.name.as_deref().unwrap_or_default()).collect::<Vec<_>>(), vec!["全局1改", "全局2", "全局0", "场景1", "场景0"], "重开后手势顺序应保留");
    });
    reopened.click("gesture-row-2").expect("普通点击全局0");
    reopened.draw(2);
    reopened.cx.update(|_, cx| {
        let shell = reopened.shell.read(cx);
        assert_eq!(shell.draft.selected(), Some(2), "普通点击仍应选中对应手势");
        assert_eq!(shell.name.read(cx).value().as_ref(), "全局0");
    });
    reopened.right_click("gesture-row-2").expect("右键全局0");
    reopened.cx.update(|_, cx| {
        let shell = reopened.shell.read(cx);
        assert!(matches!(shell.context_menu, Some(ContextMenu::Gesture { raw: 2, .. })), "右键菜单仍应可用");
    });
    reopened.cx.update(|_, cx| {
        reopened.shell.update(cx, |this, cx| this.close_context_menu(cx));
    });
    reopened.draw(2);

    // 非「顺序」排序下拖动不改顺序，并给出一次提示
    let pinned = reopened.cx.update(|_, cx| reopened.shell.read(cx).draft.config.gestures.clone());
    reopened.cx.update(|_, cx| {
        reopened.shell.update(cx, |this, cx| this.set_sort(SortMode::Name, cx));
    });
    reopened.draw(2);
    reopened.drag_gesture_row(0, 2).expect("按名称排序时尝试拖动");
    reopened.cx.update(|_, cx| {
        let shell = reopened.shell.read(cx);
        assert_eq!(shell.draft.config.gestures, pinned, "非顺序排序下拖动不应改写配置顺序");
        assert!(shell.status.contains("顺序"), "非顺序排序拖动应有简短反馈：{}", shell.status);
    });
    reopened.cx.update(|_, cx| {
        reopened.shell.update(cx, |this, cx| this.set_sort(SortMode::Config, cx));
    });
    reopened.draw(2);

    // 搜索过滤生效时不能拖动，给出反馈
    reopened.cx.update(|_, cx| {
        reopened.shell.update(cx, |this, cx| {
            this.draft.set_query("全局".to_string());
            cx.notify();
        });
    });
    reopened.draw(2);
    reopened.drag_gesture_row(0, 2).expect("搜索过滤下尝试拖动");
    reopened.cx.update(|_, cx| {
        let shell = reopened.shell.read(cx);
        assert_eq!(shell.draft.config.gestures, pinned, "搜索过滤下拖动不应改写配置顺序");
        assert!(shell.status.contains("搜索"), "搜索过滤下拖动应有简短反馈：{}", shell.status);
    });
    reopened.cx.update(|_, cx| {
        reopened.shell.update(cx, |this, cx| {
            this.draft.set_query(String::new());
            cx.notify();
        });
    });
    reopened.draw(2);
}

#[gpui::test]
async fn scene_context_jump_allows_immediate_group_drag_without_early_save(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., gesture_drag_fixture()).await;
    let before_disk = std::fs::read(&h.config_path).expect("读取拖动前磁盘快照");
    h.click("nav-scenes").expect("切到场景页");
    h.right_click("scene-select-0").expect("右键工作场景");
    h.click("context-goto-gestures").expect("点击在手势页查看此场景");
    h.draw(2);
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).scene_filter.clone()), SceneFilter::Scene("work".to_string()));
    assert!(h.bounds("gesture-row-2").is_some() && h.bounds("gesture-row-4").is_some());

    h.drag_gesture_row(2, 4).expect("单场景筛选下直接拖动场景手势");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.gestures.iter().map(|rule| rule.name.as_deref().unwrap_or_default()).collect::<Vec<_>>(), vec!["全局0", "全局1", "全局2", "场景1", "场景0"]);
        assert_eq!(shell.scene_filter, SceneFilter::Scene("work".to_string()), "拖动不应清除场景筛选");
        assert!(shell.status.contains("手势顺序已调整"), "{}", shell.status);
    });
    assert_eq!(std::fs::read(&h.config_path).unwrap(), before_disk, "控件拖动后、保存前不应写盘");
}

#[gpui::test]
async fn scene_page_renames_and_reorders_without_breaking_selection(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.open_scene_manager();
    h.click_scene_row(2).expect("选择场景 2");
    h.click_detail("scene-input-name").expect("点击场景名输入框");
    h.cx.simulate_input("X");
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes[2].name, "场景 2X", "场景改名未写入草稿");
        assert!(shell.is_dirty(), "改名后应标记未保存");
    });
    h.click_detail("scene-move-up").expect("点击上移");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.scene_selected, 1, "上移后应保持选中被移动的场景");
        assert_eq!(shell.draft.config.scenes[1].name, "场景 2X", "上移后场景名丢失");
    });
    h.click_detail("scene-move-down").expect("点击下移");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.scene_selected, 2, "下移后应回到原下标");
        assert_eq!(shell.draft.config.scenes[2].name, "场景 2X");
    });
}

#[gpui::test]
async fn brand_icons_render_in_color_with_tail_and_cursor_cutout(cx: &mut TestAppContext) {
    let (small, main, mono) = cx.update(|cx| {
        let renderer = cx.svg_renderer();
        (
            renderer
                .render_single_frame(include_bytes!("../../../icons/strokeflow-small.svg"), 1.0)
                .expect("简化版品牌图标应能栅格化"),
            renderer
                .render_single_frame(include_bytes!("../../../icons/strokeflow.svg"), 1.0)
                .expect("主品牌图标应能栅格化"),
            renderer
                .render_single_frame(include_bytes!("../../../icons/strokeflow-mono.svg"), 1.0)
                .expect("单色兜底图标应能栅格化"),
        )
    });
    for (label, image) in [("small", &small), ("main", &main)] {
        let size = image.size(0);
        assert!(size.width.0 >= 256 && size.height.0 >= 256, "{label} 尺寸不对：{size:?}");
        let bytes = image.as_bytes(0).expect("缺少像素");
        let mut colors = std::collections::BTreeSet::new();
        let mut opaque = 0usize;
        for pixel in bytes.chunks_exact(4) {
            if pixel[3] > 200 {
                opaque += 1;
                colors.insert([pixel[2], pixel[1], pixel[0]]);
            }
        }
        assert!(opaque > 1000, "{label} 几乎全是透明像素");
        assert!(colors.len() > 20, "{label} 只有 {} 种颜色，像被压成了单色实心块", colors.len());
        let bright = colors.iter().any(|color| color[0] > 180 && color[1] > 200 && color[2] > 220);
        let dark = colors.iter().any(|color| color[0] < 60 && color[1] < 90);
        assert!(bright && dark, "{label} 缺少浅色头部或深色彗尾");
    }
    let mono_bytes = mono.as_bytes(0).expect("缺少单色像素");
    let mono_size = mono.size(0);
    let width = mono_size.width.0 as usize;
    let height = mono_size.height.0 as usize;
    let alpha_at = |x: usize, y: usize| mono_bytes[(y * width + x) * 4 + 3];
    let opaque = mono_bytes.chunks_exact(4).filter(|pixel| pixel[3] > 200).count();
    assert!(opaque > 1000, "单色兜底剪影不应为空");
    // 从边框洪水填充外部透明区，剩下的透明像素就是剪影内部的镂空（光标孔）
    let mut outside = vec![false; width * height];
    let mut stack = Vec::new();
    for x in 0..width {
        for y in [0, height - 1] {
            if alpha_at(x, y) < 128 && !outside[y * width + x] {
                outside[y * width + x] = true;
                stack.push((x, y));
            }
        }
    }
    for y in 0..height {
        for x in [0, width - 1] {
            if alpha_at(x, y) < 128 && !outside[y * width + x] {
                outside[y * width + x] = true;
                stack.push((x, y));
            }
        }
    }
    while let Some((x, y)) = stack.pop() {
        let visit = |nx: usize, ny: usize, outside: &mut Vec<bool>, stack: &mut Vec<(usize, usize)>| {
            let index = ny * width + nx;
            if !outside[index] && alpha_at(nx, ny) < 128 {
                outside[index] = true;
                stack.push((nx, ny));
            }
        };
        if x > 0 {
            visit(x - 1, y, &mut outside, &mut stack);
        }
        if x + 1 < width {
            visit(x + 1, y, &mut outside, &mut stack);
        }
        if y > 0 {
            visit(x, y - 1, &mut outside, &mut stack);
        }
        if y + 1 < height {
            visit(x, y + 1, &mut outside, &mut stack);
        }
    }
    let holes = mono_bytes
        .chunks_exact(4)
        .enumerate()
        .filter(|(index, pixel)| pixel[3] < 128 && !outside[*index])
        .count();
    assert!(holes > 100, "单色兜底剪影缺少内部光标镂空：{holes}");
}

#[gpui::test]
async fn scene_page_deletes_only_after_confirmation_and_reverts_with_discard(cx: &mut TestAppContext) {
    let mut fixture = scene_fixture();
    fixture.push_str(
        "[[gestures]]\nstroke = [\"S\"]\nscene = \"s2\"\naction = { type = \"window\", op = \"close\" }\n",
    );
    let mut h = Harness::new_with_fixture(cx, 1200., 780., fixture).await;
    h.open_scene_manager();
    h.click_scene_row(2).expect("选择场景 2");

    h.click("scene-delete").expect("点击删除场景");
    assert!(h.cx.update(|_, cx| h.shell.read(cx).confirm_scene_delete), "应先弹出确认框");
    h.click("scene-delete-cancel").expect("取消删除");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(!shell.confirm_scene_delete);
        assert_eq!(shell.draft.config.scenes.len(), 14, "取消后不应删除场景");
        assert_eq!(shell.draft.config.gestures.len(), 2);
    });

    h.click("scene-delete").expect("再次点击删除场景");
    h.click("scene-delete-confirm").expect("确认删除");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(!shell.confirm_scene_delete, "确认后应关闭弹窗");
        assert_eq!(shell.draft.config.scenes.len(), 13, "场景未删除");
        assert_eq!(shell.draft.config.scenes[2].id, "s3", "删除后应选中原来的下一个场景");
        assert_eq!(shell.scene_selected, 2);
        assert_eq!(shell.draft.config.gestures.len(), 1, "场景名下规则应一并删除，全局规则保留");
        assert!(shell.draft.config.gestures[0].scene.is_none(), "保留的全局规则不应被改动");
        assert!(shell.is_dirty(), "删除场景应标记未保存");
        assert!(shell.status.contains("已删除场景"), "缺少删除反馈：{}", shell.status);
    });

    // 未保存前放弃修改：场景与规则都回来，场景名/输入框也重新同步
    h.click("discard").expect("点击放弃修改");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.len(), 14, "放弃后场景应恢复");
        assert_eq!(shell.draft.config.gestures.len(), 2, "放弃后规则应恢复");
        assert_eq!(shell.draft.config.gestures[1].scene.as_deref(), Some("s2"));
        assert!(!shell.is_dirty());
        assert_eq!(
            shell.scene_name_input.read(cx).value().as_ref(),
            "场景 2",
            "放弃后场景名输入框应重新同步"
        );
    });

    // 再删一次并保存：删除结果应写盘
    h.click_scene_row(2).expect("重新选择场景 2");
    h.click("scene-delete").expect("再次点击删除场景");
    h.click("scene-delete-confirm").expect("确认删除");
    h.click("save").expect("点击保存");
    let (dirty, kind, status) = h.status();
    assert!(!dirty, "保存后仍为未保存：{status}");
    assert_eq!(kind, StatusKind::Ok, "保存状态不是成功：{status}");
    let saved = std::fs::read_to_string(&h.config_path).expect("读取保存后的配置");
    let reread = Config::from_toml(&saved).expect("重读保存后的配置失败");
    assert_eq!(reread.scenes.len(), 13, "删除场景未写盘");
    assert_eq!(reread.gestures.len(), 1, "场景名下规则删除未写盘");
}

#[gpui::test]
async fn external_reload_shrinking_scenes_resyncs_selection_and_name_input(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.open_scene_manager();
    h.click_scene_row(13).expect("选择最后一个场景");
    assert_eq!(h.selected_scene(), 13);
    let smaller = r#"[[scenes]]
id = "a"
name = "A"
[[scenes.match]]
process = "a.exe"

[[scenes]]
id = "b"
name = "B"
[[scenes.match]]
process = "b.exe"

[[gestures]]
stroke = ["W"]
name = "测试手势"
action = { type = "keys", sequence = ["alt", "left"] }
"#;
    std::fs::write(&h.config_path, smaller).expect("写入外部修改后的配置");
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| this.refresh_disk_state(window, cx));
    });
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.scenes.len(), 2, "外部配置应已自动载入");
        assert!(shell.scene_selected < 2, "场景下标应被夹到新范围内：{}", shell.scene_selected);
        let expected = shell.draft.config.scenes[shell.scene_selected].name.clone();
        assert_eq!(shell.scene_name_input.read(cx).value().as_ref(), expected, "场景名输入框应同步到新选中项");
        assert!(!shell.is_dirty(), "自动重载后不应处于未保存状态");
    });
}

#[gpui::test]
async fn context_menu_gesture_jumps_to_scene_and_handles_global_and_recording(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., context_fixture(0)).await;
    // 草稿里制造一处未保存改动，并设置搜索词：跨页跳转必须保留
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.config.gestures[0].name = Some("改过的全局".to_string());
            this.draft.query = "场景".to_string();
            this.draft.refresh();
            this.search.update(cx, |state, cx| state.set_value("场景", window, cx));
            this.select_raw(1, window, cx);
            this.note_draft_changed();
            cx.notify();
        });
    });
    h.draw(2);
    h.right_click("gesture-row-1").expect("右键场景手势");
    h.cx.update(|_, cx| {
        assert!(matches!(h.shell.read(cx).context_menu, Some(ContextMenu::Gesture { raw: 1, .. })), "应弹出手势右键菜单");
    });
    h.click("context-goto-scene").expect("点击定位到场景");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes, "应跳到场景页");
        assert_eq!(shell.scene_selected, 0, "应选中手势所属场景");
        assert_eq!(shell.scene_match_selected, 0, "应选中该场景第一条匹配");
        assert!(shell.status.contains("已定位到场景"), "缺少状态提示：{}", shell.status);
        assert_eq!(shell.draft.query, "场景", "搜索词应保留");
        assert_eq!(shell.draft.selected(), Some(1), "手势选择应保留");
        assert!(shell.is_dirty(), "未保存草稿应保留");
        assert_eq!(shell.draft.config.gestures[0].name.as_deref(), Some("改过的全局"), "草稿改动不能丢");
        assert!(shell.context_menu.is_none(), "跳转后菜单应关闭");
    });
    assert_eq!(h.process_input(), "s2a.exe", "场景详情应同步到选中匹配");

    // 清掉搜索词，让全局手势重新显示；草稿改动与选择仍保留
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.query.clear();
            this.draft.refresh();
            this.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
            cx.notify();
        });
    });
    h.draw(2);

    // 未绑定场景的全局手势：明确说明并打开场景页
    h.click("nav-gestures").expect("回到手势页");
    h.right_click("gesture-row-0").expect("右键全局手势");
    assert!(h.bounds("context-open-scenes").is_some(), "全局手势菜单应提供打开场景页入口");
    h.click("context-open-scenes").expect("点击打开场景页");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes);
        assert!(shell.status.contains("未绑定场景"), "缺少明确处理提示：{}", shell.status);
        assert!(shell.is_dirty(), "草稿仍未保存");
    });

    // Esc 关闭右键菜单
    h.click("nav-gestures").expect("回到手势页");
    h.right_click("gesture-row-1").expect("再次右键");
    h.cx.simulate_keystrokes("escape");
    h.draw(2);
    h.cx.update(|_, cx| assert!(h.shell.read(cx).context_menu.is_none(), "Esc 应关闭右键菜单"));

    // 录制期间右键不弹菜单，不与录制冲突
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| this.demo_record_preview(true, vec![Direction::N], cx));
    });
    h.draw(2);
    h.right_click("gesture-row-1").expect("录制中右键");
    h.cx.update(|_, cx| {
        assert!(h.shell.read(cx).context_menu.is_none(), "录制期间不应弹右键菜单");
        h.shell.update(cx, |this, cx| this.cancel_recording(cx));
    });
}

#[gpui::test]
async fn context_menu_scene_jumps_to_gestures_with_filter_scroll_empty_and_search_states(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 600., context_fixture(18)).await;
    let scene_rule = 19usize;
    h.click("nav-scenes").expect("切到场景页");
    h.right_click("scene-select-0").expect("右键有手势的场景");
    assert!(h.bounds("context-goto-gestures").is_some());
    h.click("context-goto-gestures").expect("点击在手势页查看");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Gestures, "应跳到手势页");
        assert_eq!(shell.scene_filter, SceneFilter::Scene("s2".to_string()), "应按该场景筛选");
        assert_eq!(shell.draft.selected(), Some(scene_rule), "应选中该场景的手势");
        assert!(shell.status.contains("已按场景"), "缺少定位提示：{}", shell.status);
        assert!(shell.context_menu.is_none());
    });
    let pane = h.bounds("gestures-list-pane").expect("缺少手势列表视口");
    let row = h.bounds(&format!("gesture-row-{scene_rule}")).expect("目标手势行应被滚入渲染范围");
    assert!(row.center().y >= pane.top() - px(1.) && row.center().y <= pane.bottom() + px(1.), "目标手势应滚动到可见区域");

    // 无手势场景：切到该场景筛选并提示没有手势，保留原选中
    h.click("nav-scenes").expect("回到场景页");
    h.right_click("scene-select-1").expect("右键空场景");
    h.click("context-goto-gestures").expect("查看空场景");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Gestures);
        assert_eq!(shell.scene_filter, SceneFilter::Scene("s10".to_string()));
        assert!(shell.status.contains("还没有手势"), "空场景提示不对：{}", shell.status);
        assert_eq!(shell.draft.selected(), Some(scene_rule), "空场景跳转应保留之前的选择");
    });

    // 当前搜索隐藏该场景手势：保留搜索并明确提示，不静默清空
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.query = "不存在的搜索".to_string();
            this.draft.refresh();
            this.search.update(cx, |state, cx| state.set_value("不存在的搜索", window, cx));
            cx.notify();
        });
    });
    h.click("nav-scenes").expect("回到场景页");
    h.right_click("scene-select-0").expect("再次右键有手势场景");
    h.click("context-goto-gestures").expect("再次查看有手势场景");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.query, "不存在的搜索", "搜索词应保留");
        assert_eq!(shell.scene_filter, SceneFilter::Scene("s2".to_string()));
        assert!(shell.status.contains("被当前搜索"), "缺少搜索隐藏提示：{}", shell.status);
    });
}

#[gpui::test]
async fn dropdown_open_keeps_label_columns_page_width_and_constrains_menu(cx: &mut TestAppContext) {
    for (width, height) in [(1200.0f32, 780.0f32), (860.0, 760.0), (1500.0, 900.0)] {
        let mut h = Harness::new(cx, width, height).await;
        h.click("nav-screen-edges").expect("切到触发角与摩擦边页");
        h.scroll_into_view("screen-edges-viewport", "screen-slot-right").expect("滚到右边缘");
        h.click("screen-slot-right").expect("选中右边缘");
        h.cx.update(|window, cx| {
            h.shell.update(cx, |this, cx| {
                this.draft.set_screen_action(
                    ScreenSlot::Edge(ScreenEdge::Right),
                    Some(ScreenAction {
                        name: Some("非常长的动作名称用于验证标签列与字段列不受长文本影响".to_string()),
                        action: Action::Launch {
                            command: "C:\\Program Files\\Very Long Application Name\\very-long-program-name.exe".to_string(),
                        },
                    }),
                );
                this.reload_screen_editor(window, cx);
                cx.notify();
            });
        });
        h.draw(2);
        h.scroll_into_view("screen-edges-viewport", "screen-action-kind-trigger").expect("滚到动作下拉");
        h.draw(2);
        let keys = [
            "screen-label-action",
            "screen-label-name",
            "screen-field-action",
            "screen-action-kind-trigger",
            "screen-editor-right",
            "screen-edge-panel",
            "screen-edges-viewport",
        ];
        let before: Vec<(&str, Bounds<Pixels>)> = keys
            .iter()
            .map(|key| (*key, h.bounds(key).unwrap_or_else(|| panic!("{width}x{height} 缺少 {key}"))))
            .collect();
        let label_action = h.bounds("screen-label-action").unwrap();
        let label_name = h.bounds("screen-label-name").unwrap();
        let field_action = h.bounds("screen-field-action").unwrap();
        assert!((label_action.left().as_f32() - label_name.left().as_f32()).abs() <= 0.75, "动作/名称标签列未左对齐");
        assert!(
            (field_action.left().as_f32() - label_action.left().as_f32() - FORM_FIELD_OFFSET).abs() <= 1.0,
            "字段列起点应固定在标签列右侧 {FORM_FIELD_OFFSET}px：label={} field={}",
            label_action.left().as_f32(),
            field_action.left().as_f32()
        );

        h.click("screen-action-kind-trigger").expect("展开动作下拉");
        h.draw(2);
        for (key, previous) in &before {
            assert_bounds_stable(*previous, h.bounds(key).unwrap_or_else(|| panic!("展开后缺少 {key}")), key);
        }
        let option = h.bounds("screen-action-kind-option-0").expect("下拉选项应位于窗口图层");
        assert!(option.left() >= px(0.) && option.right() <= px(width + 0.5), "下拉菜单超出窗口：{option:?}");
        assert!(
            option.size.width.as_f32() <= POPUP_WIDTH_MAX + 1.0,
            "下拉菜单自身宽度应受约束，实际 {}",
            option.size.width.as_f32()
        );
        h.click("screen-action-kind-trigger").expect("收起动作下拉");
        h.draw(2);
        for (key, previous) in &before {
            assert_bounds_stable(*previous, h.bounds(key).unwrap_or_else(|| panic!("收起后缺少 {key}")), key);
        }
    }
}

#[gpui::test]
async fn screen_action_dropdown_shows_first_and_last_and_scrolls_when_space_is_short(cx: &mut TestAppContext) {
    let slot = ScreenSlot::Edge(ScreenEdge::Left);
    let inside = |inner: Bounds<Pixels>, outer: Bounds<Pixels>| {
        inner.left().as_f32() >= outer.left().as_f32() - 0.75
            && inner.right().as_f32() <= outer.right().as_f32() + 0.75
            && inner.top().as_f32() >= outer.top().as_f32() - 0.75
            && inner.bottom().as_f32() <= outer.bottom().as_f32() + 0.75
    };
    for (width, height, expect_scrolling) in [
        (1200.0f32, 780.0f32, false),
        (1200.0, 1200.0, false),
        (860.0, 760.0, false),
        (1200.0, 360.0, true),
    ] {
        let mut h = Harness::new(cx, width, height).await;
        h.click("nav-screen-edges").expect("切到触发角与摩擦边页");
        h.scroll_into_view("screen-edges-viewport", "screen-slot-left").expect("滚到左边缘");
        h.click("screen-slot-left").expect("选中左边缘");
        let install_action = |h: &mut Harness| {
            h.cx.update(|window, cx| {
                h.shell.update(cx, |this, cx| {
                    this.draft.set_screen_action(
                        slot,
                        Some(ScreenAction {
                            name: Some("控制面板".to_string()),
                            action: Action::Window { op: WindowOp::Close },
                        }),
                    );
                    this.reload_screen_editor(window, cx);
                    cx.notify();
                });
            });
            h.draw(2);
        };
        install_action(&mut h);
        h.scroll_into_view("screen-edges-viewport", "screen-action-kind-trigger").expect("滚到动作下拉");
        h.draw(2);
        let trigger = h.bounds("screen-action-kind-trigger").expect("缺少动作下拉");

        // 第一次展开：检查菜单边界与可见性，并选首项「什么也不做」
        h.click("screen-action-kind-trigger").expect("展开动作下拉");
        h.draw(2);
        let menu = h.bounds("screen-action-kind-menu").expect("缺少动作下拉菜单外框");
        assert!(
            menu.left().as_f32() >= 7.0
                && menu.right().as_f32() <= width - 7.0 + 0.75
                && menu.top().as_f32() >= 7.0
                && menu.bottom().as_f32() <= height - 7.0 + 0.75,
            "{width}x{height} 菜单超出窗口安全边距：{menu:?}"
        );
        assert!(
            menu.bottom().as_f32() <= trigger.top().as_f32() - 0.5
                || menu.top().as_f32() >= trigger.bottom().as_f32() + 0.5,
            "{width}x{height} 菜单不应遮住触发控件：menu={menu:?} trigger={trigger:?}"
        );
        let mut options = Vec::new();
        for index in 0..9 {
            options.push(
                h.bounds(&format!("screen-action-kind-option-{index}"))
                    .unwrap_or_else(|| panic!("{width}x{height} 缺少第 {index} 项")),
            );
        }
        assert!(inside(options[0], menu), "{width}x{height} 首项应完整可见：{:?} / {menu:?}", options[0]);
        if expect_scrolling {
            assert!(!inside(options[8], menu), "{width}x{height} 矮窗下末项初始应被裁切：{:?} / {menu:?}", options[8]);
        } else {
            for (index, bounds) in options.iter().enumerate() {
                assert!(inside(*bounds, menu), "{width}x{height} 第 {index} 项未完整显示：{bounds:?} / {menu:?}");
            }
        }
        h.click("screen-action-kind-option-0").expect("点击首项");
        h.draw(2);
        h.cx.update(|_, cx| {
            assert!(
                h.shell.read(cx).draft.config.screen_action(slot).is_none(),
                "{width}x{height} 点击首项后槽位应清空"
            );
            assert!(h.shell.read(cx).open_select.is_none(), "选择后菜单应关闭");
        });

        // 重新填入动作并展开：选末项「任务切换」，矮窗先滚动到末项可见
        install_action(&mut h);
        h.scroll_into_view("screen-edges-viewport", "screen-action-kind-trigger").expect("再次滚到动作下拉");
        h.draw(2);
        h.click("screen-action-kind-trigger").expect("再次展开动作下拉");
        h.draw(2);
        let menu = h.bounds("screen-action-kind-menu").expect("缺少二次展开菜单外框");
        if expect_scrolling {
            let mut sign = 1.0f32;
            let mut previous_top = h.bounds("screen-action-kind-option-8").unwrap().top().as_f32();
            let mut visible = false;
            for _ in 0..40 {
                let bounds = h.bounds("screen-action-kind-option-8").unwrap();
                if inside(bounds, menu) && bounds.bottom().as_f32() <= menu.bottom().as_f32() - 0.5 {
                    visible = true;
                    break;
                }
                let pos = point(
                    px(menu.left().as_f32() + 60.0),
                    px(menu.top().as_f32() + menu.size.height.as_f32() * 0.5),
                );
                h.cx.simulate_event(ScrollEvent {
                    position: pos,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-70.0 * sign))),
                    modifiers: Modifiers::none(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                });
                h.draw(1);
                let top_after = h.bounds("screen-action-kind-option-8").unwrap().top().as_f32();
                if (top_after - previous_top).abs() < 0.1 {
                    sign = -sign;
                }
                previous_top = top_after;
            }
            assert!(
                visible,
                "{width}x{height} 滚轮后末项仍不可见：option8={:?} menu={menu:?}",
                h.bounds("screen-action-kind-option-8")
            );
        } else {
            let last = h.bounds("screen-action-kind-option-8").expect("缺少末项");
            assert!(inside(last, menu), "{width}x{height} 末项应完整可见：{last:?} / {menu:?}");
        }
        h.click("screen-action-kind-option-8").expect("点击末项");
        h.draw(2);
        h.cx.update(|_, cx| {
            let action = h
                .shell
                .read(cx)
                .draft
                .config
                .screen_action(slot)
                .map(|binding| binding.action.clone());
            assert_eq!(action, Some(Action::TaskSwitcher), "{width}x{height} 点击末项后应切到任务切换");
        });
    }
}

fn gesture_jump_fixture() -> String {
    let mut toml = String::new();
    for index in 0..14usize {
        let extra = match index {
            3 => ", { process = \"multi.exe\" }",
            11 => ", { process = \"multi.exe\" }",
            13 => ", { process = \"s13b.exe\" }",
            _ => "",
        };
        toml.push_str(&format!(
            "[[scenes]]\nid = \"s{index}\"\nname = \"场景 {index}\"\nmatch = [{{ process = \"s{index}a.exe\" }}{extra}]\n\n"
        ));
    }
    toml.push_str(
        "[[gestures]]\nstroke = [\"W\"]\nname = \"全局测试\"\naction = { type = \"keys\", sequence = [\"ctrl\", \"c\"] }\n\n[[gestures]]\nstroke = [\"E\"]\nname = \"远端多匹配\"\napp = { process = \"s13b.exe\" }\naction = { type = \"keys\", sequence = [\"ctrl\", \"v\"] }\n\n[[gestures]]\nstroke = [\"S\"]\nname = \"多场景共用\"\napp = { process = \"multi.exe\" }\naction = { type = \"window\", op = \"close\" }\n\n[[gestures]]\nstroke = [\"N\"]\nname = \"显式远端\"\nscene = \"s13\"\naction = { type = \"keys\", sequence = [\"ctrl\", \"z\"] }\n",
    );
    toml
}

#[gpui::test]
async fn gesture_right_click_locates_far_and_multi_scenes_and_keeps_reverse_left_edit(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., gesture_jump_fixture()).await;
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.config.gestures[0].name = Some("未保存改动".to_string());
            this.select_raw(0, window, cx);
            this.note_draft_changed();
            this.toggle_group("s:s13".to_string(), cx);
            cx.notify();
        });
    });
    h.draw(2);
    let row = h.bounds("gesture-row-1").expect("缺少手势行 1");
    for fraction in [0.02f32, 0.12, 0.28, 0.44, 0.58, 0.72, 0.86, 0.985] {
        let pos = point(
            px(row.left().as_f32() + row.size.width.as_f32() * fraction),
            row.center().y,
        );
        h.right_click_at(pos);
        h.cx.update(|_, cx| {
            let shell = h.shell.read(cx);
            assert_eq!(shell.page, Page::Gestures, "右键 {fraction} 不应切页");
            assert!(
                matches!(shell.context_menu, Some(ContextMenu::Gesture { raw: 1, .. })),
                "行内 {fraction} 处右键未弹出手势菜单"
            );
            assert_eq!(shell.draft.selected(), Some(0), "右键不应改变选中");
            assert!(shell.is_dirty(), "右键不应清掉未保存标记");
            assert_eq!(shell.draft.config.gestures[0].name.as_deref(), Some("未保存改动"));
        });
        assert!(h.bounds("context-goto-scene").is_some(), "{fraction} 处菜单缺少定位场景入口");
        h.cx.simulate_keystrokes("escape");
        h.draw(2);
    }

    // 远端多匹配应用范围手势：定位到场景 13 第 2 条匹配并滚入可见区
    h.right_click("gesture-row-1").expect("右键远端多匹配手势");
    h.click("context-goto-scene").expect("点击定位场景");
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes);
        assert_eq!(shell.scene_selected, 13, "应定位到远端场景 13");
        assert_eq!(shell.scene_match_selected, 1, "应选中多匹配中的第 2 条");
        assert!(shell.status.contains("场景 13"), "状态应说明目标场景：{}", shell.status);
        assert!(shell.status.contains("2 / 2"), "状态应说明匹配序号：{}", shell.status);
        assert_eq!(shell.draft.selected(), Some(0), "跳转后手势选中应保留");
        assert!(shell.is_dirty(), "跳转后未保存状态应保留");
        assert_eq!(shell.draft.config.gestures[0].name.as_deref(), Some("未保存改动"));
        assert_eq!(shell.scene_name_input.read(cx).value().as_ref(), "场景 13");
    });
    assert_eq!(h.process_input(), "s13b.exe", "详情应同步选中匹配的进程名");
    let list = h.bounds("scene-list").expect("缺少场景列表");
    let row = h.bounds("scene-select-13").expect("缺少远端场景行");
    assert!(
        row.top() >= list.top() - px(0.5) && row.bottom() <= list.bottom() + px(0.5),
        "远端场景应整体滚入可见区：row={row:?} list={list:?}"
    );

    // 多场景共用应用范围：定位配置顺序首个场景（场景 3 第 2 条匹配）并提示共 2 个
    h.click("nav-gestures").expect("回到手势页");
    h.right_click("gesture-row-2").expect("右键多场景共用");
    h.click("context-goto-scene").expect("定位多场景共用");
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes);
        assert_eq!(shell.scene_selected, 3, "多场景命中应定位配置顺序首个（场景 3）");
        assert_eq!(shell.scene_match_selected, 1, "场景 3 内应定位 multi.exe 所在匹配");
        assert!(shell.status.contains("场景 3"), "状态应说明目标场景：{}", shell.status);
        assert!(
            shell.status.contains("共 2 个匹配场景"),
            "状态应说明多场景命中总数：{}",
            shell.status
        );
        assert_eq!(shell.draft.selected(), Some(0));
        assert!(shell.is_dirty());
    });
    assert_eq!(h.process_input(), "multi.exe");
    let list = h.bounds("scene-list").expect("缺少场景列表");
    let row = h.bounds("scene-select-3").expect("缺少场景 3 行");
    assert!(
        row.top() >= list.top() - px(0.5) && row.bottom() <= list.bottom() + px(0.5),
        "从列表底部跳回场景 3 也应可见：row={row:?} list={list:?}"
    );

    // 显式绑定远端场景：定位场景 13 第 1 条匹配
    h.click("nav-gestures").expect("回到手势页");
    h.right_click("gesture-row-3").expect("右键显式远端");
    h.click("context-goto-scene").expect("定位显式远端");
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes);
        assert_eq!(shell.scene_selected, 13);
        assert_eq!(shell.scene_match_selected, 0);
        assert!(shell.status.contains("已定位到场景「场景 13」"), "{}", shell.status);
        assert!(shell.status.contains("1 / 2"), "{}", shell.status);
        assert_eq!(shell.draft.selected(), Some(0));
        assert!(shell.is_dirty());
    });
    assert_eq!(h.process_input(), "s13a.exe");
    let list = h.bounds("scene-list").expect("缺少场景列表");
    let row = h.bounds("scene-select-13").expect("缺少远端场景行");
    assert!(
        row.top() >= list.top() - px(0.5) && row.bottom() <= list.bottom() + px(0.5),
        "显式远端场景应滚入可见区：row={row:?} list={list:?}"
    );

    // 场景 → 手势反向右键：筛选场景 13 并定位场景内手势，草稿与脏标记保留
    h.right_click("scene-select-13").expect("右键场景 13");
    assert!(h.bounds("context-goto-gestures").is_some(), "场景右键缺少查看手势入口");
    h.click("context-goto-gestures").expect("跳回手势页");
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Gestures);
        assert_eq!(shell.scene_filter, SceneFilter::Scene("s13".to_string()));
        assert_eq!(shell.draft.selected(), Some(3), "反向右键应定位场景 13 对应手势");
        assert!(shell.status.contains("场景 13"), "反向右键缺少场景说明：{}", shell.status);
        assert!(shell.is_dirty(), "反向右键不应清掉未保存草稿");
        assert_eq!(shell.draft.config.gestures[0].name.as_deref(), Some("未保存改动"));
    });
    let pane = h.bounds("gestures-list-pane").expect("缺少手势列表视口");
    let row = h.bounds("gesture-row-3").expect("过滤后应显示场景 13 手势");
    assert!(
        row.top() >= pane.top() - px(0.5) && row.bottom() <= pane.bottom() + px(0.5),
        "反向右键目标应可见：row={row:?} pane={pane:?}"
    );

    // 清掉筛选后左键仍可正常选中与同步详情，草稿改动保留
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| this.set_scene_filter(SceneFilter::All, window, cx));
    });
    h.draw(2);
    h.click("gesture-row-2").expect("左键选中多场景共用");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Gestures);
        assert_eq!(shell.draft.selected(), Some(2), "左键应正常选中");
        assert_eq!(shell.name.read(cx).value().as_ref(), "多场景共用", "详情名称未同步");
        assert!(shell.is_dirty(), "左键选中不应清掉草稿");
        assert_eq!(shell.draft.config.gestures[0].name.as_deref(), Some("未保存改动"));
    });
}

#[gpui::test]
async fn gesture_detail_dropdown_and_scene_filter_popup_do_not_shift_form_or_list(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.select_rule(0);
    h.scroll_into_view("detail-viewport", "detail-action-kind-trigger").expect("滚到动作类型下拉");
    h.draw(2);
    let detail_before = h.bounds("detail-viewport").expect("缺少详情视口");
    let trigger_before = h.bounds("detail-action-kind-trigger").expect("缺少动作类型下拉");
    h.click("detail-action-kind-trigger").expect("展开手势动作类型下拉");
    h.draw(2);
    assert_bounds_stable(detail_before, h.bounds("detail-viewport").unwrap(), "手势详情视口");
    assert_bounds_stable(trigger_before, h.bounds("detail-action-kind-trigger").unwrap(), "手势动作类型下拉");
    let option = h.bounds("detail-action-kind-option-0").expect("下拉选项应可见");
    assert!(option.left() >= px(0.) && option.right() <= px(1200.5), "手势页下拉超出窗口");
    assert!(option.size.width.as_f32() <= POPUP_WIDTH_MAX + 1.0, "手势页下拉宽度未受约束");
    h.click("detail-action-kind-trigger").expect("收起手势动作类型下拉");
    h.draw(2);
    assert_bounds_stable(detail_before, h.bounds("detail-viewport").unwrap(), "收起后详情视口");

    // 场景筛选菜单同样以弹出层显示，不把工具栏/列表向下推。
    let pane_before = h.bounds("gestures-list-pane").expect("缺少手势列表视口");
    let button_before = h.bounds("scene-filter-button").expect("缺少场景筛选按钮");
    h.click("scene-filter-button").expect("打开场景筛选");
    h.draw(2);
    assert_bounds_stable(pane_before, h.bounds("gestures-list-pane").unwrap(), "场景筛选打开后的手势列表");
    assert_bounds_stable(button_before, h.bounds("scene-filter-button").unwrap(), "场景筛选按钮");
    let menu = h.bounds("scene-filter-menu").expect("场景筛选弹出层应可见");
    assert!(menu.left() >= px(0.) && menu.right() <= px(1200.5), "场景筛选菜单超出窗口：{menu:?}");
    h.click("scene-filter-button").expect("收起场景筛选");
    h.draw(2);
    assert_bounds_stable(pane_before, h.bounds("gestures-list-pane").unwrap(), "场景筛选收起后的手势列表");
}

#[gpui::test]
async fn titlebar_controls_are_visible_sized_and_right_aligned(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    let bar = h.bounds("titlebar").expect("缺少自绘标题栏");
    assert!((bar.size.height.as_f32() - TITLEBAR_HEIGHT).abs() <= 0.75, "标题栏高度不对：{:?}", bar.size.height);
    let minimize = h.bounds("titlebar-minimize").expect("缺少最小化按钮");
    let maximize = h.bounds("titlebar-maximize").expect("缺少最大化/还原按钮");
    let close = h.bounds("titlebar-close").expect("缺少关闭按钮");
    let drag = h.bounds("titlebar-drag").expect("缺少标题栏拖动区");
    for (name, bounds) in [("最小化", minimize), ("最大化", maximize), ("关闭", close)] {
        assert!(
            (bounds.size.width.as_f32() - TITLEBAR_CONTROL_WIDTH).abs() <= 0.75,
            "{name}按钮宽度应充足：{:?}",
            bounds.size.width
        );
        assert!((bounds.size.height.as_f32() - TITLEBAR_HEIGHT).abs() <= 0.75, "{name}按钮高度不对");
        assert!(bounds.top() >= bar.top() - px(0.5) && bounds.bottom() <= bar.bottom() + px(0.5), "{name}按钮不在标题栏内");
    }
    assert!(minimize.right() <= maximize.left() + px(0.5), "最小化/最大化按钮重叠");
    assert!(maximize.right() <= close.left() + px(0.5), "最大化/关闭按钮重叠");
    assert!((close.right().as_f32() - 1200.0).abs() <= 1.0, "关闭按钮应贴窗口最右上角：{}", close.right().as_f32());
    assert!(drag.right() <= minimize.left() + px(0.5), "拖动区与窗口控件冲突");
    assert!((drag.left().as_f32()).abs() <= 0.5, "拖动区应从标题栏左侧开始");
    assert!((drag.size.height.as_f32() - TITLEBAR_HEIGHT).abs() <= 0.75);

    let (restore_label, restore_icon) = titlebar_maximize_control(true);
    let (maximize_label, maximize_icon) = titlebar_maximize_control(false);
    assert_eq!(restore_label, "还原");
    assert_eq!(maximize_label, "最大化");
    assert_ne!(restore_icon, maximize_icon, "最大化/还原应使用不同图标");

    h.cx.update(|_, cx| {
        let renderer = cx.svg_renderer();
        for (name, icon) in [
            ("最小化", ICON_TITLEBAR_MINIMIZE),
            ("最大化", ICON_TITLEBAR_MAXIMIZE),
            ("还原", ICON_TITLEBAR_RESTORE),
            ("关闭", ICON_TITLEBAR_CLOSE),
        ] {
            let image = renderer.render_single_frame(icon, 1.0).unwrap_or_else(|error| panic!("{name} 图标栅格化失败：{error}"));
            let size = image.size(0);
            assert!(size.width.0 >= 16 && size.height.0 >= 16, "{name} 图标尺寸过小：{size:?}");
            let bytes = image.as_bytes(0).expect("缺少像素");
            let visible = bytes.chunks_exact(4).filter(|pixel| pixel[3] > 8).count();
            assert!(visible > 20, "{name} 图标渲染为空白（仅 {visible} 个可见像素）");
        }
    });
}

#[gpui::test]
async fn path_picker_results_fill_fields_and_suggest_names_without_dialogs(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 900.).await;
    h.select_rule(0);
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.set_name(String::new());
            this.sync_inputs(window, cx);
            this.set_rule_action_kind(ActionKind::Launch, window, cx);
            assert!(this.apply_rule_action_program("C:\\Apps\\Notepad.exe", window, cx));
            let rule = &this.draft.config.gestures[0];
            assert_eq!(rule.action, Action::Launch { command: "C:\\Apps\\Notepad.exe".to_string() });
            assert_eq!(rule.name.as_deref(), Some("Notepad"), "名称为空时应按所选程序建议名称");
            assert_eq!(this.name.read(cx).value().as_ref(), "Notepad");
            assert_eq!(this.action_input.read(cx).value().as_ref(), "C:\\Apps\\Notepad.exe");

            // 用户已填名称时不覆盖
            this.draft.set_name("已有名字".to_string());
            assert!(this.apply_rule_action_program("D:\\Apps\\Other.exe", window, cx));
            assert_eq!(this.draft.config.gestures[0].name.as_deref(), Some("已有名字"));

            // 取消（空路径）保持原值
            let before = this.draft.config.gestures[0].action.clone();
            assert!(!this.apply_rule_action_program("   ", window, cx));
            assert_eq!(this.draft.config.gestures[0].action, before);

            // 命令行：程序路径加引号、工作目录回填
            this.set_rule_action_kind(ActionKind::Shell, window, cx);
            assert!(this.apply_rule_action_program("C:\\Program Files\\My App\\run.bat", window, cx));
            assert!(this.apply_rule_working_dir("D:\\Work\\Dir", window, cx));
            let Action::Shell { command, working_dir, .. } = &this.draft.config.gestures[0].action else {
                panic!("应为命令行动作");
            };
            assert_eq!(command, "\"C:\\Program Files\\My App\\run.bat\"");
            assert_eq!(working_dir.as_deref(), Some("D:\\Work\\Dir"));
            assert_eq!(this.action_workdir_input.read(cx).value().as_ref(), "D:\\Work\\Dir");
            assert!(this.is_dirty());
        });
    });

    // 触发角与摩擦边槽位动作同样支持回填与名称建议
    h.click("nav-screen-edges").expect("切到触发角页");
    h.click("screen-slot-right").expect("选中右边缘");
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            let slot = ScreenSlot::Edge(ScreenEdge::Right);
            this.draft.set_screen_action(slot, None);
            this.reload_screen_editor(window, cx);
            this.set_screen_action_kind(ActionKind::Launch, window, cx);
            assert!(this.apply_screen_action_program("C:\\Apps\\Calc.exe", window, cx));
            let binding = this.draft.config.screen_action(slot).cloned().expect("槽位动作缺失");
            assert_eq!(binding.action, Action::Launch { command: "C:\\Apps\\Calc.exe".to_string() });
            assert_eq!(binding.name.as_deref(), Some("Calc"), "槽位名称为空时建议程序名");
            assert_eq!(this.screen_name_input.read(cx).value().as_ref(), "Calc");
            this.set_screen_action_kind(ActionKind::Shell, window, cx);
            assert!(this.apply_screen_working_dir("C:\\Work", window, cx));
            let binding = this.draft.config.screen_action(slot).cloned().expect("槽位命令行动作缺失");
            let Action::Shell { working_dir, .. } = &binding.action else { panic!("应为命令行动作") };
            assert_eq!(working_dir.as_deref(), Some("C:\\Work"));
            assert_eq!(this.screen_workdir_input.read(cx).value().as_ref(), "C:\\Work");
        });
    });

    // 场景匹配路径回填；进程名为空才补，已有进程名不覆盖
    h.click("nav-scenes").expect("切到场景页");
    h.click_scene_row(2).expect("选中双匹配场景");
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.scene_match_selected = 1;
            this.draft.set_scene_match_field(2, 1, ScopeField::Process, String::new());
            assert!(this.apply_scene_match_path_at(2, 1, "E:\\Tools\\helper.exe", window, cx));
            let matcher = &this.draft.config.scenes[2].matches[1];
            assert_eq!(matcher.path.as_deref(), Some("E:\\Tools\\helper.exe"));
            assert_eq!(matcher.process.as_deref(), Some("helper.exe"));
            assert!(this.apply_scene_match_path_at(2, 0, "E:\\Tools\\other.exe", window, cx));
            let matcher = &this.draft.config.scenes[2].matches[0];
            assert_eq!(matcher.path.as_deref(), Some("E:\\Tools\\other.exe"));
            assert_eq!(matcher.process.as_deref(), Some("s2a.exe"), "已有进程名不应被覆盖");
        });
    });
    h.draw(2);
    let browse_path = h.bounds("scene-browse-path").expect("场景匹配路径缺少浏览按钮");
    let detail = h.bounds("scene-detail").expect("缺少场景详情视口");
    assert!(browse_path.right() <= detail.right() + px(0.5), "场景路径浏览按钮超出详情区：{browse_path:?}");

    // 黑名单从程序选择框回填进程名；重复项不重复加
    h.click("scene-blacklist").expect("选中黑名单场景");
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            assert_eq!(this.apply_blacklist_program("C:\\Games\\Hades.exe", cx), 1);
            assert_eq!(this.apply_blacklist_program("C:\\Games\\HADES.EXE", cx), 0);
            assert!(this.draft.blacklist().contains(&"Hades.exe".to_string()));
            assert_eq!(this.apply_blacklist_program("C:\\Games\\Other.exe", cx), 1);
        });
    });
    assert!(h.bounds("scene-blacklist-browse").is_some(), "黑名单缺少选择程序按钮");

    // 测试页模拟路径回填
    h.click("nav-test").expect("切到测试页");
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            assert!(this.apply_test_path("C:\\Apps\\Mock.exe", window, cx));
            assert_eq!(this.test_path.read(cx).value().as_ref(), "C:\\Apps\\Mock.exe");
        });
    });
}

#[gpui::test]
async fn blacklist_long_process_names_stay_inside_narrow_detail(cx: &mut TestAppContext) {
    let long_name = "very-long-process-name-for-a-browser-helper-component-with-many-words.exe";
    let mut fixture = scene_fixture();
    fixture.push_str(&format!("\n[general]\ndisabled_apps = [\"{long_name}\", \"java.exe\"]\n"));
    let mut h = Harness::new_with_fixture(cx, 860., 760., fixture).await;
    h.click("nav-scenes").expect("切到场景页");
    h.click("scene-blacklist").expect("打开黑名单场景");
    h.draw(2);
    let detail = h.bounds("scene-detail").expect("缺少场景详情视口");
    let chip = h.bounds("scene-blacklist-chip-0").expect("缺少第一个名单项");
    assert!(chip.left() >= detail.left() - px(0.5) && chip.right() <= detail.right() + px(0.5), "长进程名溢出详情区：{chip:?} vs {detail:?}");
    assert!(chip.size.width.as_f32() <= 321.0, "长进程名标签应受最大宽度约束");
    for key in ["scene-blacklist-input", "scene-blacklist-browse", "scene-blacklist-add"] {
        let bounds = h.bounds(key).unwrap_or_else(|| panic!("缺少 {key}"));
        assert!(bounds.left() >= detail.left() - px(0.5) && bounds.right() <= detail.right() + px(0.5), "{key} 超出窄窗详情区");
    }
    let input = h.bounds("scene-blacklist-input").unwrap();
    let browse = h.bounds("scene-blacklist-browse").unwrap();
    let add = h.bounds("scene-blacklist-add").unwrap();
    assert!(input.right() <= browse.left() + px(0.5) && browse.right() <= add.left() + px(0.5), "黑名单添加区控件重叠");
    h.click_detail("scene-blacklist-remove-0").expect("删除长进程名");
    h.draw(2);
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).draft.blacklist().to_vec()), vec!["java.exe".to_string()]);
    assert!(h.bounds("scene-blacklist-chip-0").is_some());
}

#[gpui::test]
async fn gesture_right_click_works_across_whole_row_and_locates_scenes(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., context_fixture(0)).await;
    // 保留搜索、选中和未保存草稿，右键不得破坏
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.config.gestures[0].name = Some("改过的全局".to_string());
            this.draft.query = "场景".to_string();
            this.draft.refresh();
            this.search.update(cx, |state, cx| state.set_value("场景", window, cx));
            this.select_raw(1, window, cx);
            this.note_draft_changed();
            cx.notify();
        });
    });
    h.draw(2);
    let row = h.bounds("gesture-row-1").expect("缺少场景手势行");
    for fraction in [0.02f32, 0.12, 0.30, 0.55, 0.72, 0.88, 0.985] {
        let pos = point(
            px(row.left().as_f32() + row.size.width.as_f32() * fraction),
            row.center().y,
        );
        h.right_click_at(pos);
        h.cx.update(|_, cx| {
            let shell = h.shell.read(cx);
            assert!(matches!(shell.context_menu, Some(ContextMenu::Gesture { raw: 1, .. })), "行内 {fraction} 处右键未弹出手势菜单");
            assert_eq!(shell.draft.selected(), Some(1), "右键不应改变选中");
            assert_eq!(shell.draft.query, "场景", "右键不应清掉搜索");
            assert!(shell.is_dirty(), "右键不应清掉未保存草稿");
            assert_eq!(shell.draft.config.gestures[0].name.as_deref(), Some("改过的全局"));
        });
        assert!(h.bounds("context-goto-scene").is_some(), "绑定场景的手势菜单应有定位场景入口");
        h.cx.simulate_keystrokes("escape");
        h.draw(2);
    }
    // 真正点击菜单项跳转场景
    h.right_click("gesture-row-1").expect("再次右键场景手势");
    h.click("context-goto-scene").expect("点击定位场景");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes);
        assert_eq!(shell.scene_selected, 0, "应选中 s2 场景");
        assert_eq!(shell.draft.selected(), Some(1), "跳转后手势选中保留");
        assert_eq!(shell.draft.query, "场景", "搜索保留");
        assert!(shell.is_dirty());
        assert!(shell.status.contains("已定位到场景"), "缺少定位反馈：{}", shell.status);
        assert!(shell.context_menu.is_none());
    });
    assert_eq!(h.process_input(), "s2a.exe");

    // 全局手势：不静默，菜单明确提示并打开场景页说明未绑定
    h.click("nav-gestures").expect("回到手势页");
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.query.clear();
            this.draft.refresh();
            this.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
            cx.notify();
        });
    });
    h.draw(2);
    let row0 = h.bounds("gesture-row-0").expect("缺少全局手势行");
    // 右击最右侧启用开关所在区域也必须弹出菜单
    let right_pos = point(px(row0.right().as_f32() - 15.0), row0.center().y);
    h.right_click_at(right_pos);
    h.cx.update(|_, cx| {
        assert!(matches!(h.shell.read(cx).context_menu, Some(ContextMenu::Gesture { raw: 0, .. })));
    });
    assert!(h.bounds("context-open-scenes").is_some());
    h.click("context-open-scenes").expect("打开场景页");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes);
        assert!(shell.status.contains("未绑定场景"), "缺少未绑定提示：{}", shell.status);
        assert!(shell.status.contains("全局手势"), "应说明全局手势：{}", shell.status);
    });

    // 无显式 scene、但按应用范围匹配到场景的手势：定位匹配场景，并说明多场景取首个
    let app_fixture = String::from(
        "[[scenes]]\nid = \"s2\"\nname = \"浏览器\"\nmatch = [{ process = \"s2a.exe\" }]\n\n[[scenes]]\nid = \"s20\"\nname = \"备用浏览器\"\nmatch = [{ process = \"s2a.exe\" }]\n\n[[gestures]]\nstroke = [\"E\"]\nname = \"按应用启动\"\napp = { process = \"s2a.exe\" }\naction = { type = \"keys\", sequence = [\"ctrl\", \"x\"] }\n",
    );
    let mut app = Harness::new_with_fixture(cx, 1200., 780., app_fixture).await;
    app.right_click("gesture-row-0").expect("右键按应用手势");
    assert!(app.bounds("context-goto-scene").is_some(), "按应用匹配到场景时应提供定位入口");
    app.click("context-goto-scene").expect("定位匹配场景");
    app.cx.update(|_, cx| {
        let shell = app.shell.read(cx);
        assert_eq!(shell.page, Page::Scenes);
        assert_eq!(shell.scene_selected, 0, "多个匹配场景应按顺序定位首个");
        assert!(shell.status.contains("匹配的场景"), "缺少按应用匹配说明：{}", shell.status);
        assert!(shell.status.contains("共 2 个匹配场景"), "多场景应说明取首个：{}", shell.status);
    });
}

#[gpui::test]
async fn onboarding_wizard_opens_separate_window_navigates_persists_and_keeps_settings_independent(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    assert!(h.onboarding_handle().is_none(), "界面测试模式不应自动弹向导");

    // 从快速入门打开独立窗口；设置窗口不被遮挡也不被锁住。
    h.click("nav-quickstart").expect("切到快速入门");
    h.click("quickstart-onboarding").expect("从快速入门打开向导");
    let opened = h.pump_until_onboarding();
    let mut onboarding_cx = VisualTestContext::from_window(opened.into(), &h.cx);
    onboarding_cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    assert_eq!(h.onboarding_update(|view, _, _| view.step()), 0, "向导应从第一步打开");
    // 独立窗口内键盘操作：右/回车下一步、左退回、Esc 跳过。
    onboarding_cx.simulate_keystrokes("right");
    assert_eq!(h.onboarding_update(|view, _, _| view.step()), 1, "右方向键应进入下一步");
    onboarding_cx.simulate_keystrokes("left");
    assert_eq!(h.onboarding_update(|view, _, _| view.step()), 0, "左方向键应回到上一步");
    h.click("nav-options").expect("引导开着时设置窗口仍可操作");
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).page), Page::Options, "设置窗口应正常切页");
    assert!(h.onboarding_handle().is_some(), "切设置页不应关掉引导窗口");
    let draft_before = h.cx.update(|_, cx| h.shell.read(cx).draft.config.clone());

    // 下一步/上一步，直到走完最后一步完成。
    h.onboarding_update(|view, window, cx| view.next(window, cx));
    h.onboarding_update(|view, window, cx| view.next(window, cx));
    assert_eq!(h.onboarding_update(|view, _, _| view.step()), 2);
    h.onboarding_update(|view, _, cx| view.prev(cx));
    assert_eq!(h.onboarding_update(|view, _, _| view.step()), 1);
    while h.onboarding_update(|view, _, _| view.step()) + 1 < ONBOARDING_STEPS {
        h.onboarding_update(|view, window, cx| view.next(window, cx));
    }
    h.onboarding_update(|view, window, cx| view.next(window, cx));
    h.draw(2);
    assert!(h.onboarding_handle().is_none(), "完成后引导窗口应关闭");
    assert!(settings::onboarding::is_done(&h.config_path), "完成状态应持久化到配置文件旁");
    assert!(std::fs::read_to_string(settings::onboarding::path_for_config(&h.config_path)).unwrap().contains("status=completed"));
    // 引导窗口开关不影响设置窗口的页面与草稿。
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).page), Page::Options, "关闭引导不应切走设置页");
    assert_eq!(h.cx.update(|_, cx| h.shell.read(cx).draft.config.clone()), draft_before, "关闭引导不应改动设置草稿");

    // 选项页也能重开；已开着一扇时再点只置前，不叠第二扇。
    h.click("opt-onboarding").expect("从选项页重开向导");
    h.pump_until_onboarding();
    assert_eq!(h.onboarding_update(|view, _, _| view.step()), 0, "重开应从第一步开始");
    h.click("opt-onboarding").expect("再次点击重开");
    h.draw(2);
    let onboarding_windows = h.cx.update(|_, cx| {
        cx.windows()
            .into_iter()
            .filter(|handle| handle.downcast::<OnboardingWindow>().is_some())
            .count()
    });
    assert_eq!(onboarding_windows, 1, "不应叠出第二扇引导窗口");
    h.onboarding_update(|view, window, cx| view.skip(window, cx));
    h.draw(2);
    assert!(h.onboarding_handle().is_none(), "跳过后向导窗口应关闭");
    assert!(settings::onboarding::is_done(&h.config_path), "重看后跳过仍有完成标记");

    // 新用户直接跳过也要落盘，避免下次再弹；设置窗口保持打开。
    let mut fresh = Harness::new_with_fixture(cx, 1200., 780., scene_fixture()).await;
    assert!(!settings::onboarding::is_done(&fresh.config_path));
    fresh.click("nav-quickstart").expect("切到快速入门");
    fresh.click("quickstart-onboarding").expect("打开向导");
    fresh.pump_until_onboarding();
    fresh.onboarding_update(|view, window, cx| view.skip(window, cx));
    fresh.draw(2);
    assert!(fresh.onboarding_handle().is_none(), "直接跳过后引导窗口应关闭");
    assert!(settings::onboarding::is_done(&fresh.config_path), "跳过状态应持久化");
    assert!(std::fs::read_to_string(settings::onboarding::path_for_config(&fresh.config_path)).unwrap().contains("status=skipped"));

    // 直接关掉引导窗口按跳过持久化，且不影响设置窗口。
    let mut closed = Harness::new_with_fixture(cx, 1200., 780., scene_fixture()).await;
    closed.click("nav-quickstart").expect("切到快速入门");
    closed.click("quickstart-onboarding").expect("打开向导");
    closed.pump_until_onboarding();
    closed.onboarding_update(|view, _, cx| view.closed_by_user(cx));
    closed.draw(2);
    assert!(settings::onboarding::is_done(&closed.config_path), "关窗关闭向导应按跳过持久化");
    assert!(!closed.cx.update(|_, cx| *closed.shell.read(cx).onboarding_opening.borrow()), "打开标记应清理");
    // 关设置窗口不应关掉或落盘引导窗口
    let mut both = Harness::new_with_fixture(cx, 1200., 780., scene_fixture()).await;
    both.click("nav-quickstart").expect("切到快速入门");
    both.click("quickstart-onboarding").expect("打开向导");
    both.pump_until_onboarding();
    both.cx.update(|_, cx| {
        assert!(both.shell.update(cx, |this, cx| this.close_requested(cx)), "设置窗口无草稿应允许关闭");
    });
    both.draw(2);
    assert!(both.onboarding_handle().is_some(), "关设置窗口不应关掉引导窗口");
    assert!(!settings::onboarding::is_done(&both.config_path), "关设置窗口不应替引导落盘");
}

fn scene_pick_fixture() -> String {
    "[[scenes]]\nid = \"files\"\nname = \"文件管理器\"\nmatch = [{ process = \"explorer.exe\" }, {}]\n\n[[scenes]]\nid = \"other\"\nname = \"其他程序\"\nmatch = [{ process = \"other.exe\" }]\n\n[[gestures]]\nstroke = [\"W\"]\nname = \"测试手势\"\naction = { type = \"keys\", sequence = [\"alt\", \"left\"] }\n"
        .to_string()
}

#[gpui::test]
async fn scene_crosshair_pick_fills_selected_match_and_saves_without_touching_first_match(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., scene_pick_fixture()).await;
    h.click("nav-scenes").expect("切到场景页");
    h.draw(2);
    h.click("scene-select-0").expect("选中文件管理器场景");
    h.draw(2);
    h.click("scene-match-1").expect("选中第二条待填写匹配");
    h.draw(2);
    assert_eq!(h.bounds("scene-pick-window").is_some(), true, "场景操作行应显示准星拾取按钮");
    assert!(SCENE_PICK_TOOLTIP.contains("按住并拖动到目标窗口"), "缺少悬停提示文案");
    assert!(SCENE_PICK_TOOLTIP.contains("松开后定位所属进程"), "缺少松开说明");

    // 第二条空匹配：按住准星（用隔离注入模拟松开后取到 notepad.exe），回填进程名
    set_scene_pick_test_result(Ok(settings::Pick::Process {
        name: "notepad.exe".to_string(),
        path: Some("C:\\Windows\\notepad.exe".to_string()),
    }));
    let before_disk = std::fs::read_to_string(&h.config_path).expect("读配置副本");
    let pos = h.bounds("scene-pick-window").expect("缺少准星按钮").center();
    h.left_down_at(pos);
    h.left_up_at(pos);
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        let matches = &shell.draft.config.scenes[0].matches;
        assert_eq!(matches[0].process.as_deref(), Some("explorer.exe"), "第一条匹配必须保持不变");
        assert_eq!(matches[1].process.as_deref(), Some("notepad.exe"), "当前匹配应填入进程名");
        assert_eq!(matches[1].title, None, "不应自动把窗口标题设成限制条件");
        assert_eq!(matches[1].path, None, "默认按进程匹配，不自动写路径");
        assert!(shell.is_dirty(), "回填后应标记未保存草稿");
        assert_eq!(shell.scene_match_selected, 1, "选中匹配不应被改变");
        assert!(shell.status.contains("notepad.exe") && shell.status.contains("第 2 条"), "缺少回填反馈：{}", shell.status);
        assert_eq!(
            shell.scene_input(ScopeField::Process).map(|input| input.read(cx).value().to_string()).as_deref(),
            Some("notepad.exe"),
            "进程名输入框应同步"
        );
    });
    assert_eq!(std::fs::read_to_string(&h.config_path).unwrap(), before_disk, "拾取不应自动保存");
    h.click("save").expect("点击保存");
    h.draw(2);
    let saved = model::load_with_baseline(Some(&h.config_path)).expect("重读保存后的配置");
    let scene = saved.config.scenes.iter().find(|scene| scene.id == "files").expect("缺少文件管理器场景");
    assert_eq!(scene.matches.len(), 2, "保存后应保留两条匹配");
    assert_eq!(scene.matches[0].process.as_deref(), Some("explorer.exe"), "保存后第一条不变");
    assert_eq!(scene.matches[1].process.as_deref(), Some("notepad.exe"), "保存后第二条匹配生效");
    assert_eq!(scene.matches[1].title, None, "保存后不包含自动标题限制");
    assert!(!h.cx.update(|_, cx| h.shell.read(cx).is_dirty()), "保存后应清除未保存标记");

    // 新建场景同样能按住准星；先确认未自动保存，保存后生效
    h.click("scene-new").expect("新建场景");
    h.draw(2);
    let new_scene_index = h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.scene_blacklist_selected == false);
        assert_eq!(shell.scene_match_selected, 0);
        shell.scene_selected
    });
    assert!(h.bounds("scene-pick-window").is_some(), "新场景也应显示准星按钮");
    set_scene_pick_test_result(Ok(settings::Pick::Process {
        name: "calc.exe".to_string(),
        path: Some("C:\\Windows\\System32\\calc.exe".to_string()),
    }));
    let before_new_disk = std::fs::read_to_string(&h.config_path).unwrap();
    let pos = h.bounds("scene-pick-window").unwrap().center();
    h.left_down_at(pos);
    h.left_up_at(pos);
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        let scene = &shell.draft.config.scenes[new_scene_index];
        assert_eq!(scene.matches[0].process.as_deref(), Some("calc.exe"), "新建场景匹配应填入进程名");
        assert_eq!(scene.matches[0].title, None, "新场景也不自动写标题");
        assert!(shell.is_dirty());
    });
    assert_eq!(std::fs::read_to_string(&h.config_path).unwrap(), before_new_disk, "新场景拾取不应自动保存");
    h.click("save").expect("保存新场景");
    h.draw(2);
    let saved = model::load_with_baseline(Some(&h.config_path)).expect("重读保存后的配置");
    assert!(
        saved.config.scenes.iter().any(|scene| scene.matches.iter().any(|matcher| matcher.process.as_deref() == Some("calc.exe"))),
        "保存后新场景的匹配应生效"
    );
    let files = saved.config.scenes.iter().find(|scene| scene.id == "files").unwrap();
    assert_eq!(files.matches[0].process.as_deref(), Some("explorer.exe"));
    assert_eq!(files.matches[1].process.as_deref(), Some("notepad.exe"));
}

#[gpui::test]
async fn scene_crosshair_failures_and_cancel_keep_match_values_and_clear_active_state(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., scene_pick_fixture()).await;
    h.click("nav-scenes").expect("切到场景页");
    h.click("scene-select-0").expect("选中场景");
    h.click("scene-match-1").expect("选中第二条匹配");
    h.draw(2);
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.draft.set_scene_match_field(0, 1, ScopeField::Process, "keep.exe".to_string());
            this.draft.set_scene_match_field(0, 1, ScopeField::Title, "保留标题".to_string());
            this.sync_scene_inputs(window, cx);
            cx.notify();
        });
    });
    h.draw(2);
    let before = h.cx.update(|_, cx| h.shell.read(cx).draft.config.clone());
    let failures: Vec<(&str, Result<settings::Pick, String>)> = vec![
        ("选到自身", Ok(settings::Pick::OwnWindow)),
        ("没有目标窗口", Ok(settings::Pick::NoWindow)),
        ("超时", Ok(settings::Pick::Timeout)),
        ("取消", Ok(settings::Pick::Cancelled)),
        ("读取失败", Err("读不到光标位置".to_string())),
    ];
    let pos = h.bounds("scene-pick-window").unwrap().center();
    for (label, result) in failures {
        set_scene_pick_test_result(result);
        h.left_down_at(pos);
        h.left_up_at(pos);
        h.draw(2);
        h.cx.update(|_, cx| {
            let shell = h.shell.read(cx);
            assert_eq!(shell.draft.config, before, "{label} 不应破坏原值");
            assert!(!shell.scene_pick_active, "{label} 结束后应清除拾取状态");
            assert!(
                shell.status.contains("未改动") || shell.status.contains("已取消"),
                "{label} 应有不破坏原值的反馈：{}",
                shell.status
            );
            let matches = &shell.draft.config.scenes[0].matches;
            assert_eq!(matches[0].process.as_deref(), Some("explorer.exe"));
            assert_eq!(matches[1].process.as_deref(), Some("keep.exe"));
            assert_eq!(matches[1].title.as_deref(), Some("保留标题"));
        });
    }
}

#[gpui::test]
async fn stale_scene_pick_after_external_reload_is_discarded_without_writing_wrong_target(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., scene_pick_fixture()).await;
    h.click("nav-scenes").expect("切到场景页");
    h.draw(2);
    h.click("scene-select-0").expect("选中文件管理器场景");
    h.click("scene-match-1").expect("选中第二条匹配");
    h.draw(2);
    set_scene_pick_test_hold();
    let pos = h.bounds("scene-pick-window").expect("缺少准星按钮").center();
    h.left_down_at(pos);
    h.left_up_at(pos);
    h.draw(2);
    let old_token = h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.scene_pick_active, "按住准星后应停在等待异步结果状态");
        let target = shell.scene_pick_target.as_ref().expect("缺少进行中的拾取目标");
        assert_eq!(target.scene_id, "files");
        assert_eq!(target.match_index, 1);
        target.token
    });

    // 外部重载：场景顺序颠倒、目标场景匹配缩短，旧下标现在指向别的场景/不存在的匹配
    let reloaded = "[[scenes]]\nid = \"other\"\nname = \"其他程序\"\nmatch = [{ process = \"renamed.exe\" }]\n\n[[scenes]]\nid = \"files\"\nname = \"文件管理器\"\nmatch = [{ process = \"explorer.exe\" }]\n\n[[gestures]]\nstroke = [\"W\"]\nname = \"测试手势\"\naction = { type = \"keys\", sequence = [\"alt\", \"left\"] }\n";
    std::fs::write(&h.config_path, reloaded).expect("写入外部修改后的配置");
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| this.refresh_disk_state(window, cx));
    });
    h.draw(2);
    let after_reload = h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(!shell.scene_pick_active, "重载后进行中的拾取应失效");
        assert!(shell.scene_pick_target.is_none(), "重载后应清除拾取目标");
        assert_eq!(shell.draft.config.scenes.len(), 2);
        assert_eq!(shell.draft.config.scenes[0].id, "other");
        shell.draft.config.clone()
    });

    // 迟到的旧结果：必须因 token 失效被丢弃，不能按旧下标写入重载后的任何场景
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.finish_scene_match_pick(
                old_token,
                Ok(settings::Pick::Process { name: "late.exe".to_string(), path: None }),
                window,
                cx,
            );
        });
    });
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config, after_reload, "过期拾取结果不能改动重载后的配置");
        assert!(!shell.is_dirty(), "过期结果不应标记未保存");
        assert!(!shell.scene_pick_active);
    });

    // 重新开始一次新拾取；旧 token 再回来也不能抢占新拾取或写入错误匹配
    set_scene_pick_test_hold();
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.scene_blacklist_selected = false;
            this.scene_selected = 0;
            this.scene_match_selected = 0;
            this.start_scene_match_pick(window, cx);
        });
    });
    h.draw(2);
    let new_token = h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.scene_pick_active, "新拾取应处于等待结果状态");
        shell.scene_pick_target.as_ref().expect("缺少新拾取目标").token
    });
    assert_ne!(new_token, old_token, "重载后的新拾取必须换新 token");
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.finish_scene_match_pick(
                old_token,
                Ok(settings::Pick::Process { name: "late.exe".to_string(), path: None }),
                window,
                cx,
            );
        });
    });
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.scene_pick_active, "旧 token 不应取消进行中的新拾取");
        assert_eq!(shell.draft.config, after_reload, "旧 token 不应改动配置");
    });
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.finish_scene_match_pick(
                new_token,
                Ok(settings::Pick::Process { name: "new.exe".to_string(), path: None }),
                window,
                cx,
            );
        });
    });
    h.draw(2);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(!shell.scene_pick_active);
        assert_eq!(shell.draft.config.scenes[0].id, "other");
        assert_eq!(shell.draft.config.scenes[0].matches[0].process.as_deref(), Some("new.exe"));
        assert_eq!(shell.draft.config.scenes[1].matches[0].process.as_deref(), Some("explorer.exe"));
        assert!(shell.is_dirty());
    });
}

#[gpui::test]
async fn interactive_controls_use_spring_transitions_for_hover_press_release_and_exit(cx: &mut TestAppContext) {
    let mut h = Harness::new_with_fixture(cx, 1200., 780., scene_pick_fixture()).await;
    h.cx.update(|_, cx| cx.set_reduce_motion(false));
    h.click("nav-scenes").expect("切到场景页");
    h.draw(2);

    fn drive(h: &mut Harness, needle: &str, target: f32) -> Vec<f32> {
        let mut samples = Vec::new();
        for _ in 0..60 {
            h.cx.executor().advance_clock(Duration::from_millis(8));
            h.draw(1);
            samples = motion_trace_samples(needle);
            if let Some(last) = samples.last() {
                if (last - target).abs() < 0.02 {
                    break;
                }
            }
        }
        samples
    }
    let assert_transition = |samples: &[f32], target: f32, label: &str| {
        let high = samples.iter().copied().fold(0.0f32, f32::max);
        let has_mid = samples.iter().any(|value| *value > 0.03 && *value < high - 0.03);
        assert!(samples.len() >= 3, "{label} 缺少逐帧采样：{samples:?}");
        assert!(has_mid, "{label} 缺少中间态，只有静态变色：{samples:?}");
        let last = *samples.last().unwrap();
        assert!((last - target).abs() < 0.06, "{label} 终态不对：{samples:?}");
    };

    // 1) 侧栏导航（MotionSurface）：进入 → 中间态 → 悬停目标 → 移出回零
    motion_trace_clear();
    let nav_pos = h.bounds("motion-nav-gestures").or_else(|| h.bounds("nav-gestures")).expect("缺少侧栏导航").center();
    h.hover_at(nav_pos);
    let samples = drive(&mut h, "motion-nav-gestures", theme::MOTION_HOVER_TARGET);
    assert_transition(&samples, theme::MOTION_HOVER_TARGET, "侧栏导航悬停");
    motion_trace_clear();
    h.hover_at(point(px(5.), px(5.)));
    let samples = drive(&mut h, "motion-nav-gestures", 0.0);
    assert_transition(&samples, 0.0, "侧栏导航移出");

    // 2) 场景列表行（MotionSurface）：悬停淡入并移出
    motion_trace_clear();
    let row_pos = h.bounds("scene-select-1").expect("缺少第二个场景行").center();
    h.hover_at(row_pos);
    let samples = drive(&mut h, "motion-scene-row-1", theme::MOTION_HOVER_TARGET);
    assert_transition(&samples, theme::MOTION_HOVER_TARGET, "场景列表行悬停");
    motion_trace_clear();
    h.hover_at(point(px(5.), px(5.)));
    let samples = drive(&mut h, "motion-scene-row-1", 0.0);
    assert_transition(&samples, 0.0, "场景列表行移出");

    // 3) 标题栏窗口控件（MotionSurface）：悬停淡入并移出
    motion_trace_clear();
    let title_pos = h.bounds("titlebar-close").expect("缺少关闭按钮").center();
    h.hover_at(title_pos);
    let samples = drive(&mut h, "titlebar-motion-titlebar-close", theme::MOTION_HOVER_TARGET);
    assert_transition(&samples, theme::MOTION_HOVER_TARGET, "标题栏关闭按钮悬停");
    motion_trace_clear();
    h.hover_at(point(px(400.), px(400.)));
    let samples = drive(&mut h, "titlebar-motion-titlebar-close", 0.0);
    assert_transition(&samples, 0.0, "标题栏关闭按钮移出");

    // 3) 场景准星（Button 外壳）：悬停 → 按住 → 松开 → 移出；按住时走取消回填，不改配置
    h.click("scene-match-1").expect("选中第二条匹配");
    h.draw(2);
    let pick_pos = h.bounds("scene-pick-window").expect("缺少准星按钮").center();
    motion_trace_clear();
    h.hover_at(pick_pos);
    let samples = drive(&mut h, "scene-pick-window", theme::MOTION_HOVER_TARGET);
    assert_transition(&samples, theme::MOTION_HOVER_TARGET, "准星悬停");
    set_scene_pick_test_result(Ok(settings::Pick::Cancelled));
    motion_trace_clear();
    h.left_down_at(pick_pos);
    let samples = drive(&mut h, "scene-pick-window", 1.0);
    assert_transition(&samples, 1.0, "准星按压");
    #[cfg(windows)]
    h.cx.update(|_, cx| assert!(h.shell.read(cx).status.contains("已取消"), "按住准星时应启动 Windows 拖动拾取"));
    motion_trace_clear();
    h.left_up_at(pick_pos);
    #[cfg(target_os = "linux")]
    h.cx.update(|_, cx| assert!(h.shell.read(cx).status.contains("已取消"), "点击准星完成后应启动 niri 拾取并收到取消反馈"));
    let samples = drive(&mut h, "scene-pick-window", theme::MOTION_HOVER_TARGET);
    assert_transition(&samples, theme::MOTION_HOVER_TARGET, "准星释放回悬停");
    motion_trace_clear();
    h.hover_at(point(px(400.), px(400.)));
    let samples = drive(&mut h, "scene-pick-window", 0.0);
    assert_transition(&samples, 0.0, "准星移出");
}

#[cfg(windows)]
#[gpui::test]
async fn about_page_renders_update_notes_progress_ready_and_failed_states(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 780.).await;
    h.click("nav-about").expect("切到关于页");
    h.draw(2);
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            this.update_state = UpdateUiState::Result(settings::update::UpdateStatus::UpdateAvailable {
                current: "0.1.2".into(),
                latest: "0.2.0".into(),
                notes: "修复若干问题".into(),
                assets: vec![
                    gesture_core::update::ReleaseAsset { name: "SHA256SUMS".into(), size: 202 },
                    gesture_core::update::ReleaseAsset {
                        name: "strokeflow-gpui-setup-v0.2.0-x64.exe".into(),
                        size: 9_588_592,
                    },
                ],
            });
            this.update_install = UpdateInstallState::Idle;
            cx.notify();
        });
    });
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("about-download-update").is_some(), "发现新版本应显示下载按钮");

    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            this.update_install = UpdateInstallState::Downloading {
                version: "0.2.0".into(),
                total: 100,
                done: Arc::new(AtomicU64::new(50)),
            };
            cx.notify();
        });
    });
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("about-download-update").is_none(), "下载中不显示重复下载按钮");

    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            this.update_install = UpdateInstallState::Ready {
                version: "0.2.0".into(),
                kind: settings::update::InstallKind::Installed,
                path: PathBuf::from("setup.exe"),
                sha256: "f8a519638a00eb905563c05e4618d546ffc219c65b162df2c8983ff2e23858c3".into(),
            };
            cx.notify();
        });
    });
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("about-run-update").is_some(), "校验完成后应显示安装按钮");

    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            this.update_install = UpdateInstallState::Failed("SHA-256 校验失败".into());
            cx.notify();
        });
    });
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("about-download-update").is_some(), "失败后应允许重试下载");
}

#[gpui::test]
async fn options_page_collapses_unfocused_groups_and_remembers_them_when_switching_pages(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 1100.).await;
    h.click("nav-options").expect("切到选项页");
    h.probe.borrow_mut().clear();
    h.draw(2);
    for id in ["general", "recognizer", "trajectory", "name"] {
        assert!(h.bounds(&format!("opt-section-{id}")).is_some(), "缺少折叠分组标题 {id}");
    }
    assert!(h.bounds("opt-section-body-general").is_some(), "通用分组默认展开");
    if cfg!(windows) {
        assert!(h.bounds("opt-elevate").is_some(), "Windows 应显示提权控件");
    } else {
        assert!(h.bounds("opt-elevate").is_none(), "Linux 不应显示 Windows 提权控件");
    }
    assert!(h.bounds("opt-section-body-recognizer").is_none(), "参数分组默认收起");
    assert!(h.bounds("opt-section-body-name").is_none(), "手势名称分组默认收起");

    h.click("opt-section-recognizer").expect("展开参数分组");
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("opt-section-body-recognizer").is_some(), "点击标题后应展开参数分组");
    h.click("opt-section-recognizer").expect("收起参数分组");
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("opt-section-body-recognizer").is_none(), "再次点击应收起分组");

    h.click("opt-section-name").expect("展开手势名称分组");
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("opt-position-trigger").is_some(), "名称分组展开后应显示原有下拉控件");

    h.click("nav-scenes").expect("切到场景页");
    h.click("nav-options").expect("切回选项页");
    h.probe.borrow_mut().clear();
    h.draw(2);
    assert!(h.bounds("opt-section-body-recognizer").is_none(), "切页后保留参数分组收起状态");
    assert!(h.bounds("opt-position-trigger").is_some(), "切页后保留名称分组展开状态");
}

#[gpui::test]
async fn ui_theme_switch_previews_immediately_and_discard_or_save_respects_draft_flow(cx: &mut TestAppContext) {
    let fixture = "[general]\nui_theme = \"light\"\n\n[[gestures]]\nstroke = [\"W\"]\nname = \"测试\"\naction = { type = \"keys\", sequence = [\"ctrl\", \"c\"] }\n".to_string();
    let mut h = Harness::new_with_fixture(cx, 1200., 900., fixture).await;
    assert!(!h.cx.update(|_, cx| gpui_component::Theme::global(cx).is_dark()), "启动应沿用已保存的浅色主题");
    h.click("nav-options").expect("切到选项页");
    h.draw(2);
    for id in ["system", "light", "dark"] {
        assert!(h.bounds(&format!("opt-theme-{id}")).is_some(), "缺少主题选项 {id}");
    }

    // 点击已选中的偏好不产生脏草稿。
    h.click("opt-theme-light").expect("点击当前主题");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(!shell.is_dirty(), "重复点击当前主题不应弄脏草稿");
    });

    h.click("opt-theme-dark").expect("切到深色主题");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.general.ui_theme, UiTheme::Dark);
        assert!(shell.is_dirty(), "主题预览仍是未保存草稿");
        assert!(shell.status.contains("即时预览"));
        assert!(gpui_component::Theme::global(cx).is_dark(), "选择深色后应立即预览");
    });

    h.click("discard").expect("放弃主题预览");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert_eq!(shell.draft.config.general.ui_theme, UiTheme::Light, "放弃后恢复已保存主题");
        assert!(!shell.is_dirty());
        assert!(!gpui_component::Theme::global(cx).is_dark(), "放弃后界面应恢复浅色");
    });

    h.click("nav-options").expect("切回选项页");
    h.click("opt-theme-dark").expect("再次切到深色");
    h.click("save").expect("保存主题偏好");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(!shell.is_dirty());
        assert_eq!(shell.draft.saved.general.ui_theme, UiTheme::Dark);
        assert!(gpui_component::Theme::global(cx).is_dark());
    });
    let text = std::fs::read_to_string(&h.config_path).expect("读取保存后的配置");
    assert!(text.contains("ui_theme = \"dark\""), "主题应写入配置：{text}");

    // 新窗口从已保存配置启动时直接使用深色，无需依赖系统外观。
    let mut reopened = Harness::new_with_fixture(cx, 1200., 780., text).await;
    assert!(reopened.cx.update(|_, cx| gpui_component::Theme::global(cx).is_dark()), "重新打开应沿用深色主题");
    reopened.draw(2);
}

/// 假传输层：记录收到的消息并返回预设回复，不访问网络。
struct ScriptedTransport {
    reply: String,
    seen: std::sync::Mutex<Vec<settings::ai::Message>>,
}

impl settings::ai::Transport for ScriptedTransport {
    fn complete(
        &self,
        _settings: &settings::ai::Settings,
        messages: &[settings::ai::Message],
    ) -> Result<String, String> {
        *self.seen.lock().expect("seen lock") = messages.to_vec();
        Ok(self.reply.clone())
    }
}

#[gpui::test]
async fn assistant_page_previews_ai_changes_and_requires_confirmation(cx: &mut TestAppContext) {
    let mut h = Harness::new(cx, 1200., 900.).await;
    let reply = concat!(
        "```json\n",
        "{\"operations\":[{\"op\":\"add_gesture\",\"rule\":{\"stroke\":[\"N\",\"E\"],",
        "\"trigger\":\"middle\",\"name\":\"AI 测试\",",
        "\"action\":{\"type\":\"keys\",\"sequence\":[\"ctrl\",\"c\"]}}}]}\n",
        "```"
    )
    .to_string();
    let transport = Arc::new(ScriptedTransport {
        reply,
        seen: std::sync::Mutex::new(Vec::new()),
    });
    let t = transport.clone();
    h.cx.update(|_, cx| {
        h.shell.update(cx, |this, cx| {
            this.ai.transport = t;
            this.ai.settings = settings::ai::Settings {
                base_url: "http://127.0.0.1:9/v1".into(),
                model: "fake".into(),
                api_key: String::new(),
            };
            cx.notify();
        });
    });
    assert!(
        h.click("nav-assistant").is_ok(),
        "侧栏应有 AI 助手入口"
    );
    h.cx.update(|window, cx| {
        h.shell.update(cx, |this, cx| {
            this.ai_question.update(cx, |state, cx| {
                state.set_value("加一个中键向右上发送 Ctrl+C", window, cx)
            });
            this.ai_send(window, cx);
        });
    });
    h.draw(3);
    h.probe.borrow_mut().clear();
    h.draw(1);
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.ai.pending.is_some(), "假模型给出的操作应生成待确认预览");
        assert!(!shell.ai.busy, "请求应已完成");
        assert!(shell.is_dirty() == false, "预览不应改动草稿");
    });
    assert!(h.bounds("ai-apply").is_some(), "应显示确认写入按钮");
    h.scroll_into_view("assistant-viewport", "ai-apply").expect("滚到确认按钮");
    let count_before = h.cx.update(|_, cx| h.shell.read(cx).draft.config.gestures.len());
    let before = std::fs::read_to_string(&h.config_path).expect("读取隔离配置");
    // 这批变更含按键动作（exec 风险）：第一次点击只亮出风险，不写盘。
    h.click("ai-apply").expect("第一次点击");
    let after_first = std::fs::read_to_string(&h.config_path).expect("读取隔离配置");
    assert_eq!(before, after_first, "风险未确认前不应写盘");
    h.scroll_into_view("assistant-viewport", "ai-apply").expect("滚到确认按钮");
    h.click("ai-apply").expect("第二次点击");
    let after = std::fs::read_to_string(&h.config_path).expect("读取隔离配置");
    assert!(after.contains("AI 测试"), "确认后应写入配置：{after}");
    assert!(h.config_path.with_file_name("config.toml.history").is_dir(), "应保留历史版本");
    h.cx.update(|_, cx| {
        let shell = h.shell.read(cx);
        assert!(shell.ai.pending.is_none(), "写入后预览应清空");
        assert!(!shell.is_dirty(), "写入后草稿应与磁盘一致");
        assert_eq!(shell.draft.config.gestures.len(), count_before + 1, "应新增 1 条手势");
    });
    let seen = transport.seen.lock().expect("seen lock");
    assert!(seen.iter().any(|m| m.role == settings::ai::Role::System && m.content.contains("不可信")), "系统提示应声明配置不可信");
    assert!(seen.iter().any(|m| m.role == settings::ai::Role::User && m.content.contains("中键")), "应发送用户问题");
}
