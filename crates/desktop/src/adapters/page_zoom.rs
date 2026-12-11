//! wry 页面拿着键盘焦点时 iced 收不到 Ctrl+加 / 减 / 1。每个自建页面注入共享脚本,
//! 脚本经带 nonce 的 IPC 把缩放键交还宿主;页面自己无法伪造这条消息。

use bytehost_webview::AppIpc;

/// 一个页面的缩放桥:每个 webview 一个新 nonce。
pub struct PageZoom {
    nonce: String,
}

/// 一条 IPC 消息的归类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ipc {
    /// 缩放请求(只会是 `ZoomIn` / `ZoomOut` / `ZoomReset`)。
    Zoom(AppIpc),
    /// 共享脚本发的焦点 / 鼠标松开:这里用不到,吞掉,不能再当业务事件解析。
    Swallow,
    /// 不是共享脚本的消息,交给页面自己的解析。
    Page,
}

impl PageZoom {
    pub fn new() -> Self {
        Self {
            nonce: bytehost_webview::new_ipc_nonce(),
        }
    }

    pub fn init_script(&self) -> String {
        bytehost_webview::app_init_script(&self.nonce, false)
    }

    pub fn classify(&self, body: &str) -> Ipc {
        match AppIpc::parse(body, &self.nonce) {
            Some(ipc @ (AppIpc::ZoomIn | AppIpc::ZoomOut | AppIpc::ZoomReset)) => Ipc::Zoom(ipc),
            Some(AppIpc::Focus | AppIpc::MouseUp) => Ipc::Swallow,
            None => Ipc::Page,
        }
    }
}

impl Default for PageZoom {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_messages_with_this_pages_nonce_are_zoom() {
        let zoom = PageZoom::new();
        let n = &zoom.nonce;
        assert_eq!(
            zoom.classify(&format!("{n}:zoom_in")),
            Ipc::Zoom(AppIpc::ZoomIn)
        );
        assert_eq!(zoom.classify(&format!("{n}:focus")), Ipc::Swallow);
        assert_eq!(zoom.classify("zoom_in"), Ipc::Page, "no nonce: page forged");
        assert_eq!(zoom.classify("{\"type\":\"ready\"}"), Ipc::Page);
        assert!(zoom.init_script().contains(n.as_str()));
    }
}
