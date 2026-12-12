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

/// 键盘事件是缩放快捷键就给出缩放消息。纯函数:不读任何全局状态,测试可以直接调。
pub(super) fn zoom_message(event: &iced::keyboard::Event) -> Option<Msg> {
    let iced::keyboard::Event::KeyPressed {
        key: iced::keyboard::Key::Character(key),
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    zoom_chord(*modifiers, key).map(Msg::Zoom)
}

/// 浏览器页签有焦点时,原生菜单快捷键回传的缩放请求。
pub(super) fn action_of_shortcut(
    shortcut: bytehost_desktop::web_child::ZoomShortcut,
) -> ZoomAction {
    use bytehost_desktop::web_child::ZoomShortcut;
    match shortcut {
        ZoomShortcut::In => ZoomAction::In,
        ZoomShortcut::Out => ZoomAction::Out,
        ZoomShortcut::Reset => ZoomAction::Reset,
    }
}

/// 应用 webview 经共享注入脚本回传的缩放请求。
pub(super) fn action_of_ipc(ipc: bytehost_webview::AppIpc) -> Option<ZoomAction> {
    use bytehost_webview::AppIpc;
    match ipc {
        AppIpc::ZoomIn => Some(ZoomAction::In),
        AppIpc::ZoomOut => Some(ZoomAction::Out),
        AppIpc::ZoomReset => Some(ZoomAction::Reset),
        AppIpc::Focus | AppIpc::MouseUp => None,
    }
}

/// 页面 IPC 的缩放请求变成要派发的缩放消息。
pub(super) fn task_of_ipc(ipc: bytehost_webview::AppIpc) -> Task<Msg> {
    action_of_ipc(ipc)
        .map(|action| Task::done(Msg::Zoom(action)))
        .unwrap_or_else(Task::none)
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

    fn press(key: &str, modifiers: Modifiers) -> iced::keyboard::Event {
        Event::KeyPressed {
            key: Key::Character(key.into()),
            modified_key: Key::Character(key.into()),
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }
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
    fn app_webview_zoom_ipc_maps_and_focus_ipc_does_not() {
        use bytehost_webview::AppIpc;
        assert_eq!(action_of_ipc(AppIpc::ZoomIn), Some(ZoomAction::In));
        assert_eq!(action_of_ipc(AppIpc::ZoomOut), Some(ZoomAction::Out));
        assert_eq!(action_of_ipc(AppIpc::ZoomReset), Some(ZoomAction::Reset));
        assert_eq!(action_of_ipc(AppIpc::Focus), None);
    }

    #[test]
    fn other_keys_and_modifier_sets_are_not_zoom() {
        assert_eq!(zoom_chord(Modifiers::empty(), "-"), None, "没按 Ctrl");
        assert_eq!(zoom_chord(Modifiers::CTRL, "a"), None);
        assert_eq!(zoom_chord(Modifiers::CTRL | Modifiers::ALT, "-"), None);
        assert_eq!(zoom_chord(Modifiers::ALT, "="), None);
    }

    /// 缩放键要在终端收到它之前被拦下(Ctrl+- 在终端里是 0x1f)。拦截是纯函数 `zoom_message`,
    /// 不依赖任何全局状态;`agent_event` 里它必须排在"终端输入被屏蔽"的判断之前,下面一条钉住这个顺序。
    #[test]
    fn the_zoom_message_is_built_from_the_chord_only() {
        assert!(matches!(
            zoom_message(&press("-", Modifiers::CTRL)),
            Some(Msg::Zoom(ZoomAction::Out))
        ));
        assert!(zoom_message(&press("c", Modifiers::CTRL)).is_none());
        assert!(zoom_message(&Event::ModifiersChanged(Modifiers::CTRL)).is_none());
        let _ = Named::Escape;
    }

    #[test]
    fn agent_event_takes_the_zoom_chord_before_the_blocked_agent_check() {
        let source = include_str!("agent.rs");
        let zoom = source
            .find("zoom_message(")
            .expect("agent_event 拦截缩放键");
        let blocked = source
            .find("AGENT_KEYS_BLOCKED.load")
            .expect("agent_event 判断终端输入是否被屏蔽");
        assert!(zoom < blocked, "缩放键必须先于屏蔽判断");
    }
}
