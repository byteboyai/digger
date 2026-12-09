//! Ctrl+加 / Ctrl+减 / Ctrl+1:整个界面缩放(与 Dozer 同一套键位与步长)。

use super::*;

/// 每按一次放大(缩小用倒数)的倍率;与 Dozer 的 `UI_ZOOM_STEP` 同值。
pub(super) const ZOOM_STEP: f32 = 1.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomAction {
    In,
    Out,
    Reset,
}

/// 这个按键是不是缩放快捷键:只认单独的 Ctrl(可带 Shift,`+` 在多数键盘上要按 Shift),
/// 不认 Cmd / Alt,免得抢走应用快捷键与终端里的 Alt 组合。`=` 与 `+` 都算放大。
pub(super) fn zoom_chord(modifiers: iced::keyboard::Modifiers, key: &str) -> Option<ZoomAction> {
    if !modifiers.control() || modifiers.logo() || modifiers.alt() {
        return None;
    }
    match key {
        "+" | "=" => Some(ZoomAction::In),
        "-" => Some(ZoomAction::Out),
        "1" => Some(ZoomAction::Reset),
        _ => None,
    }
}

/// 改缩放并落盘。布局每帧按新缩放重排;Agent 终端网格在每条消息里重新比较,所以不用另外同步。
pub(super) fn apply(action: ZoomAction, path: &std::path::Path) {
    match action {
        ZoomAction::In => {
            icon_size::zoom_by(ZOOM_STEP);
            icon_size::persist_scale(path);
        }
        ZoomAction::Out => {
            icon_size::zoom_by(1.0 / ZOOM_STEP);
            icon_size::persist_scale(path);
        }
        ZoomAction::Reset => icon_size::reset_scale(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::{Event, Key, Modifiers, key::Named};

    fn press(key: &str, modifiers: Modifiers) -> iced::Event {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Character(key.into()),
            modified_key: Key::Character(key.into()),
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    }

    #[test]
    fn ctrl_plus_minus_and_one_are_the_zoom_chords() {
        let ctrl = Modifiers::CTRL;
        assert_eq!(zoom_chord(ctrl, "="), Some(ZoomAction::In));
        assert_eq!(
            zoom_chord(ctrl | Modifiers::SHIFT, "+"),
            Some(ZoomAction::In)
        );
        assert_eq!(zoom_chord(ctrl, "-"), Some(ZoomAction::Out));
        assert_eq!(zoom_chord(ctrl, "1"), Some(ZoomAction::Reset));
    }

    #[test]
    fn other_keys_and_modifier_sets_are_not_zoom() {
        assert_eq!(zoom_chord(Modifiers::empty(), "-"), None, "没按 Ctrl");
        assert_eq!(zoom_chord(Modifiers::CTRL, "a"), None);
        assert_eq!(zoom_chord(Modifiers::CTRL | Modifiers::ALT, "-"), None);
        assert_eq!(zoom_chord(Modifiers::ALT, "="), None);
    }

    /// 缩放键必须在终端收到它之前被拦下:Ctrl+- 在终端里是 0x1f,Ctrl+1 也不该漏进去;
    /// 输入框占着焦点(终端输入被屏蔽)时同样要能缩放。
    #[test]
    fn the_zoom_chord_wins_over_the_terminal_and_a_blocked_agent() {
        for blocked in [false, true] {
            crate::AGENT_KEYS_BLOCKED.store(blocked, std::sync::atomic::Ordering::Relaxed);
            let msg = agent::agent_event(
                press("-", Modifiers::CTRL),
                iced::event::Status::Ignored,
                iced::window::Id::unique(),
            );
            assert!(
                matches!(msg, Some(Msg::Zoom(ZoomAction::Out))),
                "blocked={blocked}"
            );
        }
        crate::AGENT_KEYS_BLOCKED.store(false, std::sync::atomic::Ordering::Relaxed);
        // 不是缩放键的 Ctrl 组合照常进终端。
        let msg = agent::agent_event(
            press("c", Modifiers::CTRL),
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        );
        assert!(!matches!(msg, Some(Msg::Zoom(_))));
        let _ = Named::Escape;
    }
}
