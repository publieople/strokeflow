//! 把 gesture-core 的按键名翻译成 wtype 参数。
//!
//! wtype 通过 wayland 的 zwp_virtual_keyboard_v1 发键，按键名是 xkbcommon keysym 名。

use gesture_core::action::KeySequence;

/// 识别成修饰键的别名；返回 wtype -M/-m 接受的名字。
pub fn modifier_name(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "leftctrl" | "rightctrl" => Some("ctrl"),
        "alt" | "leftalt" | "rightalt" => Some("alt"),
        "shift" | "leftshift" | "rightshift" => Some("shift"),
        "win" | "super" | "meta" | "logo" | "cmd" | "command" => Some("logo"),
        _ => None,
    }
}

/// 常用键名到 xkbcommon keysym 名的映射；没列出来的原样交给 wtype 解析。
pub fn keysym(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "return" | "enter" => "Return",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "space" | "spacebar" => "space",
        "backspace" | "back" => "BackSpace",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "Page_Up",
        "pagedown" | "pgdn" => "Page_Down",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "prtsc" | "printscreen" => "Print",
        "pause" => "Pause",
        "menu" | "apps" => "Menu",
        "capslock" | "caps" => "Caps_Lock",
        "numlock" => "Num_Lock",
        "scrolllock" => "Scroll_Lock",
        "volume_up" | "volumeup" => "XF86AudioRaiseVolume",
        "volume_down" | "volumedown" => "XF86AudioLowerVolume",
        "volume_mute" | "volumemute" | "mute" => "XF86AudioMute",
        "media_play" | "media_play_pause" | "play_pause" => "XF86AudioPlay",
        "media_next" | "media_next_track" => "XF86AudioNext",
        "media_prev" | "media_prev_track" => "XF86AudioPrev",
        "media_stop" => "XF86AudioStop",
        "win" | "super" | "meta" | "logo" => "Super_L",
        "ctrl" | "control" => "Control_L",
        "alt" => "Alt_L",
        "shift" => "Shift_L",
        "plus" => "plus",
        "oem_plus" | "equal" | "equals" | "=" => "equal",
        "minus" | "oem_minus" | "-" => "minus",
        "+" => "plus",
        "comma" | "oem_comma" | "," => "comma",
        "period" | "dot" | "oem_period" | "." => "period",
        "slash" | "oem_2" | "/" => "slash",
        "backslash" | "oem_5" | "\\" => "backslash",
        "semicolon" | "oem_1" | ";" => "semicolon",
        "apostrophe" | "quote" | "oem_7" | "'" => "apostrophe",
        "grave" | "backtick" | "oem_3" | "`" => "grave",
        "bracketleft" | "oem_4" | "[" => "bracketleft",
        "bracketright" | "oem_6" | "]" => "bracketright",
        "less" | "<" => "less",
        "greater" | ">" => "greater",
        _ => {
            // Windows 小键盘键名 numpad0..numpad9 → xkb KP_0..KP_9
            if let Some(rest) = lower.strip_prefix("numpad") {
                if rest.len() == 1 {
                    if let Some(digit) = rest.chars().next().filter(|c| c.is_ascii_digit()) {
                        return format!("KP_{digit}");
                    }
                }
            }
            // f1..f24 统一成大写 F1..F24
            if let Some(rest) = lower.strip_prefix('f') {
                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(n) = rest.parse::<u8>() {
                        if (1..=24).contains(&n) {
                            return format!("F{n}");
                        }
                    }
                }
            }
            return name.trim().to_string();
        }
    };
    mapped.to_string()
}

/// wtype 的一次调用参数。
pub fn chord_args(chord: &[String]) -> Vec<String> {
    let mut mods: Vec<&'static str> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for name in chord {
        if let Some(m) = modifier_name(name) {
            if !mods.contains(&m) {
                mods.push(m);
            }
        } else if !name.trim().is_empty() {
            keys.push(keysym(name));
        }
    }
    let mut args = Vec::new();
    for m in &mods {
        args.push("-M".into());
        args.push((*m).into());
    }
    for key in &keys {
        args.push("-k".into());
        args.push(key.clone());
    }
    for m in mods.iter().rev() {
        args.push("-m".into());
        args.push((*m).into());
    }
    args
}

/// 一段或多段组合键依次转成 wtype 参数。
pub fn sequence_args(sequence: &KeySequence) -> Vec<Vec<String>> {
    sequence.chords().into_iter().map(chord_args).filter(|args| !args.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_modifiers_and_keys() {
        let chord: Vec<String> = ["ctrl", "shift", "t"].iter().map(|s| s.to_string()).collect();
        assert_eq!(chord_args(&chord), vec!["-M", "ctrl", "-M", "shift", "-k", "t", "-m", "shift", "-m", "ctrl"]);
        assert_eq!(keysym("return"), "Return");
        assert_eq!(keysym("F5"), "F5");
        assert_eq!(keysym("f12"), "F12");
        assert_eq!(keysym("volume_up"), "XF86AudioRaiseVolume");
        assert_eq!(modifier_name("Win"), Some("logo"));
    }

    #[test]
    fn standalone_modifier_chord_presses_and_releases() {
        assert_eq!(chord_args(&["win".into()]), vec!["-M", "logo", "-m", "logo"]);
        let seq = KeySequence::Chords(vec![vec!["ctrl".into(), "tab".into()], vec!["ctrl".into(), "w".into()]]);
        let args = sequence_args(&seq);
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], vec!["-M", "ctrl", "-k", "Tab", "-m", "ctrl"]);
        assert_eq!(args[1], vec!["-M", "ctrl", "-k", "w", "-m", "ctrl"]);
    }

    #[test]
    fn oem_plus_minus_map_to_safe_xkb_names() {
        assert_eq!(keysym("oem_plus"), "equal");
        assert_eq!(keysym("oem_minus"), "minus");
        assert_eq!(keysym("-"), "minus");
        assert_eq!(keysym("="), "equal");
        assert_eq!(keysym("+"), "plus");
        let minus = chord_args(&["ctrl".into(), "oem_minus".into()]);
        assert_eq!(minus, vec!["-M", "ctrl", "-k", "minus", "-m", "ctrl"]);
        assert!(!minus.iter().any(|arg| arg == "-"));
    }

    #[test]
    fn windows_oem_punctuation_numpad_and_media_names_resolve() {
        for (input, expected) in [
            ("oem_4", "bracketleft"),
            ("oem_6", "bracketright"),
            ("oem_5", "backslash"),
            ("oem_7", "apostrophe"),
            ("oem_1", "semicolon"),
            ("oem_2", "slash"),
            ("oem_3", "grave"),
            ("oem_period", "period"),
            ("<", "less"),
            (">", "greater"),
            ("numpad0", "KP_0"),
            ("numpad7", "KP_7"),
            ("media_play_pause", "XF86AudioPlay"),
            ("media_next_track", "XF86AudioNext"),
            ("media_prev_track", "XF86AudioPrev"),
            ("media_stop", "XF86AudioStop"),
        ] {
            assert_eq!(keysym(input), expected, "{input} 应映射到 {expected}");
        }
    }
}
