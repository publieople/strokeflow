//! 按键名 → 虚拟键码。纯查表，不碰系统 API。

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_NEXT, VK_NUMPAD0, VK_OEM_4, VK_OEM_5,
    VK_OEM_6, VK_OEM_7, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};

/// 单个按键名对应的虚拟键码；认不出返回 `None`。
pub fn virtual_key(name: &str) -> Option<u16> {
    let name = name.to_ascii_lowercase();
    if let Some(number) = name.strip_prefix('f').and_then(|rest| rest.parse::<u16>().ok()) {
        if (1..=12).contains(&number) {
            return Some(VK_F1.0 + (number - 1));
        }
    }
    let key = match name.as_str() {
        "ctrl" | "control" => VK_CONTROL.0,
        "alt" => VK_MENU.0,
        "shift" => VK_SHIFT.0,
        "win" | "meta" | "super" => VK_LWIN.0,
        "left" => VK_LEFT.0,
        "right" => VK_RIGHT.0,
        "up" => VK_UP.0,
        "down" => VK_DOWN.0,
        "enter" | "return" => VK_RETURN.0,
        "esc" | "escape" => VK_ESCAPE.0,
        "tab" => VK_TAB.0,
        "space" => VK_SPACE.0,
        "backspace" => VK_BACK.0,
        "delete" => VK_DELETE.0,
        "home" => VK_HOME.0,
        "end" => VK_END.0,
        "pageup" | "pgup" => VK_PRIOR.0,
        "volume_up" | "vol_up" => VK_VOLUME_UP.0,
        "volume_down" | "vol_down" => VK_VOLUME_DOWN.0,
        "volume_mute" | "mute" => VK_VOLUME_MUTE.0,
        // 键盘符号键与多媒体键：名字与 WGestures 配置里的 VirtualKeyCode 一致
        "oem_plus" => VK_OEM_PLUS.0,
        "oem_minus" => VK_OEM_MINUS.0,
        "oem_period" => VK_OEM_PERIOD.0,
        "oem_4" => VK_OEM_4.0,
        "oem_5" => VK_OEM_5.0,
        "oem_6" => VK_OEM_6.0,
        "oem_7" => VK_OEM_7.0,
        "numpad0" => VK_NUMPAD0.0,
        "media_next_track" => VK_MEDIA_NEXT_TRACK.0,
        "media_prev_track" => VK_MEDIA_PREV_TRACK.0,
        "media_play_pause" => VK_MEDIA_PLAY_PAUSE.0,
        "pagedown" | "pgdn" => VK_NEXT.0,
        // 字母和数字的虚拟键码就是 ASCII 大写
        single if single.len() == 1 && single.as_bytes()[0].is_ascii_alphanumeric() => {
            single.as_bytes()[0].to_ascii_uppercase() as u16
        }
        _ => return None,
    };
    Some(key)
}

/// 一串按键名全部认得出才返回键码，顺序即按下顺序。
pub fn chord(sequence: &[String]) -> Option<Vec<u16>> {
    sequence.iter().map(|name| virtual_key(name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn chords_keep_their_order() {
        assert_eq!(chord(&names(&["ctrl", "shift", "t"])), Some(vec![0x11, 0x10, 0x54]));
        assert_eq!(chord(&names(&["alt", "left"])), Some(vec![0x12, 0x25]));
        assert_eq!(chord(&names(&["alt", "right"])), Some(vec![0x12, 0x27]));
    }

    #[test]
    fn names_ignore_case() {
        assert_eq!(chord(&names(&["CTRL", "T"])), Some(vec![0x11, 0x54]));
    }

    #[test]
    fn one_unknown_key_rejects_the_whole_chord() {
        assert_eq!(chord(&names(&["ctrl", "不存在的键"])), None);
        assert_eq!(chord(&names(&["f13"])), None);
    }

    #[test]
    fn function_keys_and_the_win_key_are_supported() {
        assert_eq!(virtual_key("f1"), Some(0x70));
        assert_eq!(virtual_key("F12"), Some(0x7B));
        assert_eq!(virtual_key("win"), Some(0x5B));
    }

    #[test]
    fn volume_keys_are_supported() {
        assert_eq!(virtual_key("volume_up"), Some(0xAF));
        assert_eq!(virtual_key("volume_down"), Some(0xAE));
        assert_eq!(virtual_key("volume_mute"), Some(0xAD));
    }

    #[test]
    fn symbol_and_media_keys_match_the_wgestures_key_codes() {
        assert_eq!(virtual_key("oem_plus"), Some(187));
        assert_eq!(virtual_key("oem_minus"), Some(189));
        assert_eq!(virtual_key("oem_period"), Some(190));
        assert_eq!(virtual_key("oem_4"), Some(219));
        assert_eq!(virtual_key("oem_5"), Some(220));
        assert_eq!(virtual_key("oem_6"), Some(221));
        assert_eq!(virtual_key("oem_7"), Some(222));
        assert_eq!(virtual_key("numpad0"), Some(96));
        assert_eq!(virtual_key("media_next_track"), Some(176));
        assert_eq!(virtual_key("media_prev_track"), Some(177));
        assert_eq!(virtual_key("media_play_pause"), Some(179));
        // 名字忽略大小写
        assert_eq!(virtual_key("OEM_PLUS"), Some(187));
    }
}
