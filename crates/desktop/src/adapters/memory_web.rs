//! 记忆详情网页的 wry 子视图宿主。页面资源、协议与事件映射都在
//! `dozer_panel_project::memory_web`;这里只管建 / 挪 / 销毁与推送。结构照 `todo_native.rs`。

use bytehost_core::LogicalRect;
use bytehost_desktop::native_child::{self, Host};
use dozer_panel_project::memory_web::{self, PROTOCOL_VERSION, WebEvent};
use iced::{Task, window};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

const SCHEME: &str = "digger-memory";

#[derive(Debug, Clone)]
pub enum Event {
    Built(u64, Result<(), String>),
    Page(u64, WebEvent),
    /// 页面拿着键盘焦点时交还的缩放快捷键。
    Zoom(bytehost_webview::AppIpc),
    Done,
}

/// 页面是否就绪、上次送达的载荷。页面重建后必须整份重发。
#[derive(Debug, Default)]
struct Push {
    ready: bool,
    revision: u64,
    sent: Option<String>,
}

impl Push {
    fn reset(&mut self) {
        self.ready = false;
        self.sent = None;
    }

    fn script(&mut self, payload: Option<String>) -> Option<String> {
        let payload = payload.filter(|p| self.ready && self.sent.as_ref() != Some(p))?;
        self.revision += 1;
        let envelope = format!(
            r#"{{"protocol_version":{PROTOCOL_VERSION},"revision":{},"payload":{payload}}}"#,
            self.revision
        );
        self.sent = Some(payload);
        Some(super::todo_native::dispatch(&envelope))
    }
}

pub struct Native {
    push: Push,
    host: Host,
    epoch: Arc<AtomicU64>,
    live: bool,
    theme: &'static str,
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
            push: Push::default(),
            epoch,
            live: false,
            theme: crate::settings::theme::code(),
            error: None,
            tx,
            rx: Some(rx),
        }
    }

    pub fn take_receiver(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<Event>> {
        self.rx.take()
    }

    /// 返回需要落到面板状态上的页面事件;旧实例的回传一律丢弃。
    pub fn update(&mut self, event: Event) -> Option<WebEvent> {
        let current = self.epoch.load(Ordering::SeqCst);
        match event {
            Event::Built(g, Err(error)) if self.live && g == current => {
                eprintln!("digger: 记忆详情网页创建失败: {error}"); // cli-output
                self.push.reset();
                self.error = Some(error);
                None
            }
            Event::Page(g, event) if self.live && g == current => match event {
                WebEvent::Ready => {
                    self.push.reset();
                    self.push.ready = true;
                    None
                }
                WebEvent::Failed { reason } => {
                    eprintln!("digger: 记忆详情网页报错: {reason}"); // cli-output
                    None
                }
                event => Some(event),
            },
            _ => None,
        }
    }

    fn desired(&self, rect: LogicalRect, visible: bool) -> native_child::Desired {
        native_child::Desired {
            identity: "memory".into(),
            url: format!("{SCHEME}://localhost/host.html?theme={}", self.theme),
            rect,
            scale: f64::from(byteui::theme::icon_size::scale()),
            visible,
            loaded: true,
        }
    }

    fn destroy(&mut self, id: window::Id) -> Task<Event> {
        if !self.live {
            return Task::none();
        }
        let generation = self.epoch.fetch_add(1, Ordering::SeqCst);
        self.live = false;
        self.error = None;
        self.push.reset();
        self.host.destroy(id, generation, Event::Done)
    }

    /// `payload = None` 表示没有要用网页呈现的详情;`covered` 表示有浮层,只隐藏不销毁。
    pub fn sync(
        &mut self,
        id: window::Id,
        rect: Option<LogicalRect>,
        covered: bool,
        payload: Option<String>,
    ) -> Task<Event> {
        let (Some(rect), Some(payload)) = (rect, payload) else {
            return self.destroy(id);
        };
        let theme = crate::settings::theme::code();
        let rebuild = if self.live && self.theme != theme {
            self.destroy(id)
        } else {
            Task::none()
        };
        self.theme = theme;

        if !self.live {
            if covered {
                return rebuild;
            }
            self.live = true;
            self.push.reset();
            let generation = self.epoch.load(Ordering::SeqCst);
            let tx = self.tx.clone();
            let create = self.host.create(
                id,
                generation,
                native_child::Document {
                    scheme: SCHEME,
                    host: "localhost",
                    desired: self.desired(rect, true),
                },
                move |builder| {
                    let zoom = super::page_zoom::PageZoom::new();
                    builder
                        .with_initialization_script(zoom.init_script())
                        .with_custom_protocol(SCHEME.into(), |_, request| {
                            let path = request.uri().path().trim_start_matches('/');
                            match memory_web::serve_memory_content(path) {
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
                            match zoom.classify(request.body()) {
                                super::page_zoom::Ipc::Zoom(ipc) => {
                                    let _ = tx.send(Event::Zoom(ipc));
                                    return;
                                }
                                super::page_zoom::Ipc::Swallow => return,
                                super::page_zoom::Ipc::Page => {}
                            }
                            match memory_web::parse_event(request.body()) {
                                Ok(event) => {
                                    let _ = tx.send(Event::Page(generation, event));
                                }
                                Err(error) => {
                                    eprintln!("digger: 记忆页面事件解析失败: {error}"); // cli-output
                                }
                            }
                        })
                },
                Event::Built,
                Event::Done,
            );
            return rebuild.chain(create);
        }

        if self.error.is_some() {
            return Task::none();
        }
        let script = self.push.script(Some(payload));
        let generation = self.epoch.load(Ordering::SeqCst);
        self.host.sync(
            id,
            generation,
            self.desired(rect, !covered),
            script,
            Event::Built,
            Event::Done,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_only_when_ready_and_changed_and_again_after_a_rebuild() {
        let mut push = Push::default();
        let payload = || Some(r#"{"id":1}"#.to_string());
        assert!(push.script(payload()).is_none(), "未就绪不推");
        push.ready = true;
        assert!(push.script(payload()).unwrap().contains("revision"));
        assert!(push.script(payload()).is_none(), "没变化不重推");
        push.reset();
        push.ready = true;
        assert!(push.script(payload()).is_some(), "重建后必须重发");
    }

    #[test]
    fn events_from_a_dead_page_are_dropped_and_no_detail_means_no_page() {
        let mut native = Native::new();
        let id = window::Id::unique();
        let rect = LogicalRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let _ = native.sync(id, Some(rect), false, Some("{}".into()));
        assert!(native.live);
        let old = native.epoch.load(Ordering::SeqCst);
        let _ = native.sync(id, Some(rect), false, None);
        assert!(!native.live);
        assert!(
            native
                .update(Event::Page(old, WebEvent::EditCancel { id: 1 }))
                .is_none()
        );
    }

    #[test]
    fn the_page_assets_are_served() {
        for path in ["host.html", "memory-content.js", "memory-content.css"] {
            assert!(memory_web::serve_memory_content(path).is_some(), "{path}");
        }
    }
}
