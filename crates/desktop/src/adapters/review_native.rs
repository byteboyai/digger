//! Review's single trusted native child. The shared executor alone owns wry handles.
use bytehost_core::LogicalRect;
pub use bytehost_desktop::native_child::Probe;
use bytehost_desktop::native_child::{self, Action, Host};
use dozer_panel_conversations::{
    assets::{ReviewTraceEvent, parse_review_trace_event, serve_review_trace},
    snapshot::ReviewWebviewSpec,
};
use iced::{Task, window};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
type Snapshot = Arc<Mutex<Option<String>>>;
#[derive(Clone, Debug)]
pub struct Desired {
    pub visible: bool,
    pub rect: LogicalRect,
    pub spec: Option<ReviewWebviewSpec>,
    pub project_id: Option<i64>,
}
#[derive(Clone, Debug)]
pub enum Event {
    /// 页面拿着键盘焦点时交还的缩放快捷键。
    Zoom(bytehost_webview::AppIpc),
    Built(u64, Result<(), String>),
    Loaded {
        generation: u64,
        nonce: u64,
        page_url: String,
    },
    Failed(u64, String),
    /// 页面里的按钮(加载更多、关联任务)。
    Request {
        generation: u64,
        nonce: u64,
        page_url: String,
        request: ReviewTraceEvent,
    },
    DocumentFailed {
        generation: u64,
        page_url: String,
        error: String,
    },
    Probed(u64, Probe),
    Done,
}
/// 库标记"页面该原地重取数据"时执行的脚本(换 URL 会把滚动位置弹回顶部)。
const REFRESH_SCRIPT: &str = "window.__dozerReviewRefresh && window.__dozerReviewRefresh()";
/// 页面发来的一条 IPC 消息。`None` = 地址里没有可核对的 nonce,丢掉。
pub(crate) fn page_event(body: &str, page_url: String, generation: u64) -> Option<Event> {
    match parse_review_trace_event(body) {
        Ok(envelope) => {
            let nonce = nonce(&page_url)?;
            Some(match envelope.payload {
                ReviewTraceEvent::DocumentLoaded => Event::Loaded {
                    generation,
                    nonce,
                    page_url,
                },
                request => Event::Request {
                    generation,
                    nonce,
                    page_url,
                    request,
                },
            })
        }
        Err(error) => Some(Event::DocumentFailed {
            generation,
            page_url,
            error: format!("审阅页面事件解析失败: {error}"),
        }),
    }
}
pub struct Live {
    project_id: i64,
    desired: native_child::Desired,
    generation: u64,
    nonce: u64,
    loaded: bool,
}
fn host_desired(d: &Desired, loaded: bool) -> Option<native_child::Desired> {
    if !d.visible {
        return None;
    }
    let spec = d.spec.as_ref()?;
    let pid = d.project_id?;
    Some(native_child::Desired {
        identity: format!("review:{pid}"),
        url: spec.url.clone(),
        rect: LogicalRect {
            x: d.rect.x.max(0.),
            y: d.rect.y.max(0.),
            width: d.rect.width.max(0.),
            height: d.rect.height.max(0.),
        },
        scale: f64::from(byteui::theme::icon_size::scale()),
        visible: true,
        loaded,
    })
}
pub(super) fn plan(current: Option<&Live>, desired: &Desired) -> Vec<Action> {
    let target = host_desired(
        desired,
        current.is_some_and(|c| {
            c.loaded
                && desired.project_id == Some(c.project_id)
                && desired
                    .spec
                    .as_ref()
                    .is_some_and(|s| s.url == c.desired.url)
        }),
    );
    native_child::plan(current.map(|c| &c.desired), target.as_ref())
}
pub fn allows_navigation(url: &str) -> bool {
    native_child::allows_navigation("digger-review", "review-trace", url)
}
// Read the raw query: permissive percent decoding and duplicate keys must never
// turn an unrelated page into the current document. Decimal u64 includes wrapped 0.
// Library document URLs are under 128 bytes; cap untrusted IPC URLs before parsing.
const MAX_PAGE_URL_BYTES: usize = 2048;
fn nonce(url: &str) -> Option<u64> {
    if url.len() > MAX_PAGE_URL_BYTES || !allows_navigation(url) || url.contains(['#', '%']) {
        return None;
    }
    let (_, query) = url.split_once('?')?;
    let mut found = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=')?;
        if key == "_r" {
            if found.is_some()
                || value.is_empty()
                || value.len() > 20
                || !value.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            found = Some(value.parse().ok()?);
        } else if key.contains('%') || value.contains('%') {
            return None;
        }
    }
    found
}
pub fn loaded_matches(page_url: &str, expected_nonce: u64) -> bool {
    nonce(page_url) == Some(expected_nonce)
}
/// A generation owns its own indirection. Unlink it before assigning the next
/// project's handle; never clear the old WorkspaceState's cached snapshot itself.
#[derive(Clone, Default)]
struct Serving(Arc<Mutex<Option<Snapshot>>>);
impl Serving {
    fn set(&self, snapshot: Option<Snapshot>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = snapshot;
    }
    fn serve(&self, path: &str) -> Result<(u16, &'static str, Vec<u8>), String> {
        let slot = self.0.lock().map_err(|e| e.to_string())?;
        let json = slot
            .as_ref()
            .map(|s| s.lock().map(|v| v.clone()).map_err(|e| e.to_string()))
            .transpose()?
            .flatten();
        let path = path.trim_start_matches('/');
        Ok(match serve_review_trace(path, json.as_deref()) {
            Some((mime, body)) => {
                // The pinned shared bundle still fetches a hard-coded Dozer
                // URL. Keep Digger's page/data on the same origin allowed by
                // its CSP, without modifying conversation JSON or the CSP.
                let body = if path == "review-trace.js" {
                    String::from_utf8(body)
                        .map_err(|e| format!("invalid review script: {e}"))?
                        .replace("dozer://review-trace/data.json", "data.json")
                        .into_bytes()
                } else {
                    body
                };
                (200, mime, body)
            }
            None => (404, "text/plain", vec![]),
        })
    }
}
pub struct ReviewNative {
    refresh_pending: bool,
    // Planned effects from every sync in one update_host turn; never live NSView evidence.
    #[cfg(test)]
    pub(crate) scheduled_actions: Vec<String>,
    #[cfg(test)]
    pub(crate) scheduled_target: Option<(LogicalRect, bool)>,
    last_probe: Option<Probe>,
    host: Host,
    epoch: Arc<AtomicU64>,
    live: Option<Live>,
    serving: Serving,
    error: Option<String>,
    tx: tokio::sync::mpsc::UnboundedSender<Event>,
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<Event>>,
}
impl Default for ReviewNative {
    fn default() -> Self {
        Self::new()
    }
}
impl ReviewNative {
    /// 同一审阅文档直接换样式，保留滚动位置和已验证的加载身份。
    pub fn sync_theme(&mut self, id: window::Id) -> Task<Event> {
        let Some(live) = self.live.as_ref() else {
            return Task::none();
        };
        self.host.sync(
            id,
            live.generation,
            live.desired.clone(),
            Some(crate::settings::theme::review_script()),
            |generation, result| match result {
                Ok(()) => Event::Done,
                Err(error) => Event::Failed(generation, error),
            },
            Event::Done,
        )
    }
    pub fn new() -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let epoch = Arc::new(AtomicU64::new(0));
        Self {
            #[cfg(test)]
            scheduled_actions: vec![],
            #[cfg(test)]
            scheduled_target: None,
            last_probe: None,
            host: Host::new(epoch.clone()),
            epoch,
            live: None,
            refresh_pending: false,
            serving: Serving::default(),
            error: None,
            tx,
            rx: Some(rx),
        }
    }
    pub fn take_receiver(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<Event>> {
        self.rx.take()
    }
    pub fn invalidate_project(&mut self, project_id: i64) {
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.project_id == project_id)
        {
            self.invalidate();
        }
    }
    pub fn invalidate(&mut self) {
        self.serving.set(None);
        self.last_probe = None;
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }
    #[cfg(test)]
    pub(crate) fn document_identity(&self) -> Option<(u64, u64, String)> {
        self.live
            .as_ref()
            .map(|live| (live.generation, live.nonce, live.desired.url.clone()))
    }
    pub fn failed(&self) -> Option<&str> {
        self.error.as_deref()
    }
    /// Read actual native state on the window thread, including after destruction.
    pub fn probe(&self, id: window::Id) -> Task<Event> {
        let generation = self.epoch.load(Ordering::SeqCst);
        self.host.probe(id, generation, move |probe| {
            Event::Probed(generation, probe)
        })
    }
    pub fn is_ready(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.loaded && live.generation == self.epoch.load(Ordering::SeqCst))
    }
    pub fn last_probe(&self) -> Option<Probe> {
        self.last_probe
    }
    /// 下一次同步时让当前页面原地重取数据。
    pub fn request_refresh(&mut self) {
        self.refresh_pending = true;
    }
    /// 当前页面发来的按钮请求;旧页面与旧一代的消息丢掉。
    pub fn accept_request(&self, event: &Event) -> Option<(i64, ReviewTraceEvent)> {
        let Event::Request {
            generation,
            nonce,
            page_url,
            request,
        } = event
        else {
            return None;
        };
        let live = self.live.as_ref()?;
        (live.generation == self.epoch.load(Ordering::SeqCst)
            && *generation == live.generation
            && *nonce == live.nonce
            && *page_url == live.desired.url
            && loaded_matches(page_url, live.nonce))
        .then(|| (live.project_id, request.clone()))
    }
    pub fn update(&mut self, event: Event) -> Option<i64> {
        if let Event::Probed(generation, probe) = event {
            if generation == self.epoch.load(Ordering::SeqCst) {
                self.last_probe = Some(probe);
            }
            return None;
        }
        let live = self.live.as_mut()?;
        if live.generation != self.epoch.load(Ordering::SeqCst) {
            return None;
        }
        match event {
            Event::Loaded {
                generation,
                nonce,
                page_url,
            } if generation == live.generation
                && nonce == live.nonce
                && page_url == live.desired.url
                && loaded_matches(&page_url, live.nonce) =>
            {
                live.loaded = true;
                self.error = None;
                Some(live.project_id)
            }
            Event::DocumentFailed {
                generation,
                page_url,
                error,
            } if generation == live.generation
                && page_url == live.desired.url
                && loaded_matches(&page_url, live.nonce) =>
            {
                live.loaded = false;
                eprintln!("digger: review: {error}");
                self.error = Some(error);
                None
            }
            Event::Built(g, Err(error)) | Event::Failed(g, error) if g == live.generation => {
                live.loaded = false;
                eprintln!("digger: review: {error}");
                self.error = Some(error);
                None
            }
            _ => None,
        }
    }
    pub fn sync(
        &mut self,
        id: window::Id,
        desired: Desired,
        snapshot: Option<Snapshot>,
    ) -> Task<Event> {
        let actions = if self
            .live
            .as_ref()
            .is_some_and(|l| l.generation != self.epoch.load(Ordering::SeqCst))
        {
            let mut a = vec![Action::Destroy];
            a.extend(plan(None, &desired));
            a
        } else {
            plan(self.live.as_ref(), &desired)
        };
        #[cfg(test)]
        {
            self.scheduled_actions
                .extend(actions.iter().map(|a| format!("{a:?}")));
            self.scheduled_target = host_desired(
                &desired,
                self.live.as_ref().is_some_and(|l| {
                    l.loaded
                        && desired.project_id == Some(l.project_id)
                        && desired
                            .spec
                            .as_ref()
                            .is_some_and(|s| s.url == l.desired.url)
                }) && !actions.contains(&Action::Destroy),
            )
            .map(|d| (d.rect, d.loaded));
        }
        let replace = actions.contains(&Action::Destroy);
        let mut tasks = Vec::new();
        if replace {
            self.serving.set(None);
            let old = self.live.take().unwrap();
            self.last_probe = None;
            self.epoch.fetch_add(1, Ordering::SeqCst);
            self.error = None;
            tasks.push(self.host.destroy(id, old.generation, Event::Done));
        }
        let Some(mut target) = host_desired(&desired, false) else {
            return Task::batch(tasks);
        };
        if self.live.is_none() {
            self.refresh_pending = false;
            self.serving = Serving::default();
            self.serving.set(snapshot);
            let serving = self.serving.clone();
            let tx = self.tx.clone();
            self.last_probe = None;
            let generation = self.epoch.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
            let Some(document_nonce) = nonce(&target.url) else {
                self.error = Some("审阅页面地址无效".into());
                eprintln!("digger: review: invalid document URL");
                return Task::batch(tasks);
            };
            self.live = Some(Live {
                project_id: desired.project_id.expect("validated host project"),
                desired: target.clone(),
                generation,
                nonce: document_nonce,
                loaded: false,
            });
            self.error = None;
            tasks.push(self.host.create(
                id,
                generation,
                native_child::Document {
                    scheme: "digger-review",
                    host: "review-trace",
                    desired: target,
                },
                move |builder| {
                    let errors = tx.clone();
                    let zoom = super::page_zoom::PageZoom::new();
                    builder
                        .with_initialization_script(crate::settings::theme::review_script())
                        .with_initialization_script(zoom.init_script())
                        .with_custom_protocol("digger-review".into(), move |_, request| {
                            let response = match serving.serve(request.uri().path()) {
                                Ok(r) => r,
                                Err(error) => {
                                    let _ = errors.send(Event::Failed(
                                        generation,
                                        format!("审阅资源读取失败: {error}"),
                                    ));
                                    (500, "text/plain", vec![])
                                }
                            };
                            wry::http::Response::builder()
                                .status(response.0)
                                .header("Content-Type", response.1)
                                .body(response.2.into())
                                .expect("fixed review response")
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
                            let url = request.uri().to_string();
                            if let Some(event) = page_event(request.body(), url, generation) {
                                let _ = tx.send(event);
                            }
                        })
                },
                Event::Built,
                Event::Done,
            ));
        } else if let Some(live) = self.live.as_mut() {
            self.serving.set(snapshot);
            if live.desired.url != target.url {
                live.loaded = false;
                live.nonce = nonce(&target.url).unwrap_or(0);
                self.error = None;
            }
            target.loaded = live.loaded;
            live.desired = target.clone();
            // 页面还没载入好时先留着,免得脚本落在上一页上。
            let script = (live.loaded && std::mem::take(&mut self.refresh_pending))
                .then(|| REFRESH_SCRIPT.to_owned());
            #[cfg(test)]
            if script.is_some() {
                self.scheduled_actions.push("Refresh".into());
            }
            // Even after an error, the shared host must receive loaded=false:
            // it parks a previously shown child so iced's error stays readable.
            // Its scheduled state makes subsequent syncs idle, while a validated
            // current Loaded can clear the error and reveal the page fallback.
            let page_url = target.url.clone();
            tasks.push(self.host.sync(
                id,
                live.generation,
                target,
                script,
                move |generation, result| match result {
                    Err(error) => Event::DocumentFailed {
                        generation,
                        page_url,
                        error,
                    },
                    Ok(()) => Event::Done,
                },
                Event::Done,
            ));
        }
        Task::batch(tasks)
    }
}
#[cfg(test)]
#[path = "review_native_tests.rs"]
mod tests;
