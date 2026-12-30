//! 任务详情弹窗正文的 wry 子视图宿主。
//!
//! 结构照 `todo_native.rs`:epoch 防旧实例回传、资源走 `digger-todo-detail://`
//! 自定义协议(只服务库里的 `detail_web::DETAIL_HTML`)。与列表页不同,推送不走
//! `WebviewPushState`:载荷是宿主算好的整份 JSON(`detail_web::payload_json`),
//! 去重只比"和上次推的是不是同一份";ready 且推过首帧内容之前视图一直藏着,
//! 避免白闪(同 Dozer `todo_detail_overlay`)。
//!
//! 页面回传的 `close`(Dozer 里直接映射成 `Message::DetailClose`)在库的
//! `TodoWebviewEvent` 里没有对应变体,所以 `Page` 事件带的是 [`PageEvent`]:
//! `Close` 关弹窗,`Content` 交 `route_event`。`cursor` 忽略(弹窗不做页面级光标)。

use bytehost_core::LogicalRect;
use dozer_panel_todo::{TodoWebviewEvent, detail_web, parse_todo_event};
use iced::{Task, window};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use bytehost_desktop::native_child::{self, Host};

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Ready(u64),
    Built(u64, Result<(), String>),
    Page(u64, PageEvent),
    Done,
}

/// 详情页面回传的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum PageEvent {
    /// 页面请求关闭弹窗(关闭按钮 / 查看态 Esc)。
    Close,
    /// 其余页面事件,交 `route_event` 校验并派发。
    Content(TodoWebviewEvent),
}

pub struct Native {
    host: Host,
    epoch: Arc<AtomicU64>,
    live: bool,
    ready: bool,
    pushed: Option<String>,
    error: Option<String>,
    tx: tokio::sync::mpsc::UnboundedSender<Event>,
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<Event>>,
}

impl Default for Native {
    fn default() -> Self {
        Self::new()
    }
}

impl Native {
    pub fn new() -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let epoch = Arc::new(AtomicU64::new(0));
        Self {
            host: Host::new(epoch.clone()),
            epoch,
            live: false,
            ready: false,
            pushed: None,
            error: None,
            tx,
            rx: Some(rx),
        }
    }

    pub fn take_receiver(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<Event>> {
        self.rx.take()
    }

    pub fn update(&mut self, event: Event) -> Option<PageEvent> {
        match event {
            Event::Ready(g) if self.live && g == self.epoch.load(Ordering::SeqCst) => {
                self.ready = true;
                self.error = None;
                None
            }
            Event::Built(g, Err(error)) if self.live && g == self.epoch.load(Ordering::SeqCst) => {
                self.ready = false;
                self.error = Some(error);
                None
            }
            Event::Page(g, event) if self.live && g == self.epoch.load(Ordering::SeqCst) => {
                Some(event)
            }
            _ => None,
        }
    }

    fn desired(&self, rect: LogicalRect) -> native_child::Desired {
        native_child::Desired {
            identity: "todo-detail".into(),
            url: "digger-todo-detail://localhost/".into(),
            rect,
            scale: f64::from(byteui::theme::icon_size::scale()),
            // 页面 ready 且推过首帧内容再显示,不然会闪一下白。
            visible: self.ready && self.pushed.is_some(),
            loaded: true,
        }
    }

    pub fn sync(
        &mut self,
        id: window::Id,
        visible: bool,
        rect: LogicalRect,
        payload: Option<String>,
    ) -> Task<Event> {
        if !visible {
            if !self.live {
                return Task::none();
            }
            let generation = self.epoch.fetch_add(1, Ordering::SeqCst);
            self.live = false;
            self.ready = false;
            self.error = None;
            self.pushed = None;
            return self.host.destroy(id, generation, Event::Done);
        }

        if !self.live {
            self.live = true;
            self.ready = false;
            self.error = None;
            self.pushed = None;
            let generation = self.epoch.load(Ordering::SeqCst);
            let tx = self.tx.clone();
            return self.host.create(
                id,
                generation,
                native_child::Document {
                    scheme: "digger-todo-detail",
                    host: "localhost",
                    desired: self.desired(rect),
                },
                move |builder| {
                    builder
                        .with_custom_protocol("digger-todo-detail".into(), |_, request| {
                            match serve_detail(request.uri().path()) {
                                Some((mime, body)) => wry::http::Response::builder()
                                    .header("Content-Type", mime)
                                    .body(body.to_vec().into())
                                    .unwrap(),
                                None => wry::http::Response::builder()
                                    .status(404)
                                    .body(Vec::new().into())
                                    .unwrap(),
                            }
                        })
                        .with_ipc_handler(move |request| {
                            if let Some(event) = classify(request.body(), generation) {
                                let _ = tx.send(event);
                            }
                        })
                },
                Event::Built,
                Event::Done,
            );
        }

        if self.error.is_some() {
            return Task::none();
        }

        let script = payload
            .as_deref()
            .filter(|p| self.ready && self.pushed.as_deref() != Some(*p))
            .map(|p| {
                self.pushed = Some(p.to_owned());
                set_script(p)
            });
        let generation = self.epoch.load(Ordering::SeqCst);
        self.host.sync(
            id,
            generation,
            self.desired(rect),
            script,
            Event::Built,
            Event::Done,
        )
    }

    pub fn failed(&self) -> Option<String> {
        self.error.clone()
    }

    #[cfg(test)]
    pub(crate) fn is_live(&self) -> bool {
        self.live
    }

    #[cfg(test)]
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn last_pushed(&self) -> Option<String> {
        self.pushed.clone()
    }

    /// 测试用:下一次 sync 是否会推这份 payload(不消费)。
    #[cfg(test)]
    pub(crate) fn would_push(&self, payload: Option<&str>) -> bool {
        payload.is_some_and(|p| {
            self.ready && self.error.is_none() && self.pushed.as_deref() != Some(p)
        })
    }
}

/// 按 URI 的 path 部分取资源;只认详情主页,其余一律 404。
fn serve_detail(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path {
        "/" | "/index.html" => Some((
            "text/html; charset=utf-8",
            detail_web::DETAIL_HTML.as_bytes(),
        )),
        _ => None,
    }
}

/// 页面回传 → 事件。`cursor` 忽略;`close` 映射成 [`PageEvent::Close`];
/// 其余交 `parse_todo_event`。
fn classify(body: &str, generation: u64) -> Option<Event> {
    if body.starts_with(r#"{"kind":"cursor""#) {
        return None;
    }
    let kind = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(str::to_owned));
    if kind.as_deref() == Some("close") {
        return Some(Event::Page(generation, PageEvent::Close));
    }
    match parse_todo_event(body) {
        Ok(TodoWebviewEvent::Ready) => Some(Event::Ready(generation)),
        Ok(event) => Some(Event::Page(generation, PageEvent::Content(event))),
        Err(error) => {
            eprintln!("digger: 任务详情页面事件解析失败: {error}"); // cli-output
            None
        }
    }
}

/// 推送脚本:payload 编码成 JS 字符串字面量,页面里 `JSON.parse` 取回。
/// 额外转义 `</` 与 U+2028/U+2029,防止脚本上下文提前结束或换行。
fn set_script(payload: &str) -> String {
    let literal = serde_json::to_string(payload).unwrap_or_else(|_| "\"\"".into());
    let literal = literal
        .replace("</", "<\\/")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    format!("window.__dozerDetail && window.__dozerDetail.set({literal});")
}

/// 导航只放行本协议入口(严格 CSP 的一部分)。
pub fn allows_navigation(url: &str) -> bool {
    native_child::allows_navigation("digger-todo-detail", "localhost", url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> LogicalRect {
        LogicalRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        }
    }

    fn payload(text: &str) -> String {
        format!("{{\"id\":1,\"text\":\"{text}\"}}")
    }

    #[test]
    fn nothing_is_pushed_before_the_page_reports_ready() {
        let mut native = Native::new();
        let p = payload("一");
        let _ = native.sync(window::Id::unique(), true, rect(), Some(p.clone()));
        assert!(native.is_live());
        assert!(native.last_pushed().is_none(), "ready 之前不得推送");
        let generation = native.epoch();
        assert!(native.update(Event::Ready(generation)).is_none());
        let _ = native.sync(window::Id::unique(), true, rect(), Some(p.clone()));
        assert_eq!(native.last_pushed(), Some(p), "ready 后第一次 sync 推送");
    }

    #[test]
    fn the_same_payload_is_pushed_once() {
        let mut native = Native::new();
        let p = payload("一");
        let _ = native.sync(window::Id::unique(), true, rect(), Some(p.clone()));
        let generation = native.epoch();
        native.update(Event::Ready(generation));
        let _ = native.sync(window::Id::unique(), true, rect(), Some(p.clone()));
        assert_eq!(native.last_pushed(), Some(p.clone()));
        assert!(!native.would_push(Some(&p)), "相同 payload 不重推");
        let other = payload("二");
        assert!(native.would_push(Some(&other)), "新 payload 要重推");
    }

    #[test]
    fn stale_epoch_events_are_dropped() {
        let mut native = Native::new();
        let _ = native.sync(window::Id::unique(), true, rect(), Some(payload("一")));
        let old = native.epoch();
        let _ = native.sync(window::Id::unique(), false, rect(), None);
        assert!(!native.is_live());
        assert_eq!(native.epoch(), old + 1);
        assert!(native.update(Event::Ready(old)).is_none());
        assert!(
            native.update(Event::Page(old, PageEvent::Close)).is_none(),
            "旧 epoch 的关闭请求必须丢弃"
        );
        assert!(
            native
                .update(Event::Page(
                    old,
                    PageEvent::Content(TodoWebviewEvent::CloseFile)
                ))
                .is_none(),
            "旧 epoch 的页面事件必须丢弃"
        );
    }

    #[test]
    fn a_current_page_event_reaches_the_product() {
        let mut native = Native::new();
        let _ = native.sync(window::Id::unique(), true, rect(), Some(payload("一")));
        let generation = native.epoch();
        assert_eq!(
            native.update(Event::Page(
                generation,
                PageEvent::Content(TodoWebviewEvent::CloseFile)
            )),
            Some(PageEvent::Content(TodoWebviewEvent::CloseFile))
        );
        assert_eq!(
            native.update(Event::Page(generation, PageEvent::Close)),
            Some(PageEvent::Close)
        );
    }

    #[test]
    fn navigation_is_limited_to_the_detail_protocol() {
        assert!(allows_navigation("digger-todo-detail://localhost/"));
        assert!(allows_navigation(
            "digger-todo-detail://localhost/index.html"
        ));
        for bad in [
            "https://example.com",
            "digger-todo://localhost/host.html",
            "file:///etc/passwd",
            "digger-todo-detail://localhost.evil.com/",
        ] {
            assert!(!allows_navigation(bad), "{bad}");
        }
    }

    #[test]
    fn ipc_close_maps_to_a_close_page_event() {
        assert_eq!(
            classify(r#"{"kind":"close"}"#, 3),
            Some(Event::Page(3, PageEvent::Close))
        );
    }

    #[test]
    fn ipc_cursor_is_ignored_and_ready_maps_to_ready() {
        assert_eq!(classify(r#"{"kind":"cursor","value":"text"}"#, 3), None);
        assert_eq!(classify(r#"{"kind":"ready"}"#, 3), Some(Event::Ready(3)));
    }

    #[test]
    fn ipc_content_events_carry_the_parsed_event() {
        assert_eq!(
            classify(r#"{"kind":"close_file"}"#, 3),
            Some(Event::Page(
                3,
                PageEvent::Content(TodoWebviewEvent::CloseFile)
            ))
        );
        assert_eq!(
            classify(r#"{"kind":"open_commit","sha":"abc"}"#, 3),
            Some(Event::Page(
                3,
                PageEvent::Content(TodoWebviewEvent::OpenCommit { sha: "abc".into() })
            ))
        );
    }

    #[test]
    fn the_push_script_survives_hostile_payloads() {
        let hostile = "{\"text\":\"</script>\u{2028}他说:\\\"hi\\\"\"}";
        let script = set_script(hostile);
        assert!(!script.contains("</script>"));
        assert!(!script.contains('\u{2028}'));
        let inner = script
            .strip_prefix("window.__dozerDetail && window.__dozerDetail.set(")
            .and_then(|s| s.strip_suffix(");"))
            .unwrap();
        let decoded: String = serde_json::from_str(inner).unwrap();
        assert_eq!(decoded, hostile);
    }

    #[test]
    fn the_protocol_serves_only_the_detail_page() {
        let (mime, body) = serve_detail("/").expect("/ 必须被服务");
        assert_eq!(mime, "text/html; charset=utf-8");
        assert!(!body.is_empty());
        assert!(serve_detail("/index.html").is_some());
        for path in ["/nope", "/../todo-host.html", "/host.html"] {
            assert!(serve_detail(path).is_none(), "{path} 不得被服务");
        }
    }
}
