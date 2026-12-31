//! 待办面板的 Digger 宿主适配层(S3b-1 Task 2)。
//!
//! 库 `dozer-panel-todo` 负责状态机、筛选、排序、视图与协议;这里只做产品侧:
//! 每项目一份 `WorkspaceState`、注入 `TodoService`、把异步结果按请求令牌路由、
//! 面板可见时的 1 秒轮询,以及库消息里少数"内核拦截"项的去向。
//!
//! 写失败没有 Toast(spec Q4):库把错误放进 outbox,产品排空后落 stderr,
//! 列表下一次刷新会纠正乐观更新。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dozer_model::AgentKind;
use dozer_panel_todo::{DetailMenu, Message, WorkspaceState};
use dozer_services::{Services, TodoService};
use iced::Element;

use crate::adapters::todo_detail::{DetailBackend, TodoDetailResult};
use crate::product::Msg;
use iced_widget::core::{Border, Padding};

/// 面板可见时的刷新节奏,与 Dozer `TODO_POLL_INTERVAL` 同值。
pub const POLL_INTERVAL: Duration = Duration::from_millis(1000);

/// 面板需要产品落地的少数动作;其余都由库自己改状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoEffect {
    /// 收起 / 展开列表栏(骨架的 PaneStore 记账)。
    ToggleListCollapse,
    /// 把任务引用粘进当前 agent 终端的输入框(不回车)。
    SendToAgent { todo_id: i64 },
    /// 详情弹窗的状态菜单:产品建原生菜单并弹出(Dozer `todo_ui.rs` 同款)。
    DetailStatusMenu,
    /// 详情弹窗的分类菜单:同上。
    DetailCategoryMenu,
    /// 详情弹窗的计划日期日历:产品开一个盖在弹窗上的日历小窗(再点则关)。
    CalendarToggle,
    /// 详情弹窗的「处理」:后端执行已由面板 spawn,产品只需要知道发生了。
    ProcessNow,
    /// 把详情弹窗里当前文件交给预览面板打开,带行号定位。
    OpenInPreview { path: PathBuf, line: Option<usize> },
    /// 在会话面板打开详情里列出的关联会话。
    OpenSession {
        conversation_id: String,
        agent: AgentKind,
    },
}

pub struct TodoPanel {
    // 字段对 `adapters::todo_detail` 开放:详情弹窗的取数编排住在那个模块里。
    pub(super) states: HashMap<i64, WorkspaceState>,
    pub(super) current: Option<i64>,
    pub(super) service: Arc<dyn TodoService>,
    pub(super) handle: Option<tokio::runtime::Handle>,
    pub(super) tx: tokio::sync::mpsc::UnboundedSender<Message>,
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<Message>>,
    /// 详情弹窗的执行后端(回合 / 执行状态 / 处理动作)。
    pub(super) detail: Arc<dyn DetailBackend>,
    pub(super) detail_tx: tokio::sync::mpsc::UnboundedSender<TodoDetailResult>,
    pub(super) detail_rx: Option<tokio::sync::mpsc::UnboundedReceiver<TodoDetailResult>>,
    /// 当前项目根目录(算详情链接用;`activate` / 打开弹窗时更新)。
    pub(super) project_dir: Option<PathBuf>,
    /// 在途的链接计算任务(todo_id, 句柄),`RefreshLinks` 去重用。
    pub(super) detail_links_task: Option<(i64, tokio::task::JoinHandle<()>)>,
    last_poll: Option<Instant>,
    pub native: crate::adapters::todo_native::Native,
    /// 详情弹窗的原生 webview 桥(payload 驱动,与列表版 `native` 同族)。
    pub detail_native: crate::adapters::todo_detail_native::Native,
}

impl TodoPanel {
    pub fn new(service: Arc<dyn TodoService>, detail: Arc<dyn DetailBackend>) -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (detail_tx, detail_rx) = tokio::sync::mpsc::unbounded_channel();
        Self {
            states: HashMap::new(),
            current: None,
            service,
            handle: None,
            tx,
            rx: Some(rx),
            detail,
            detail_tx,
            detail_rx: Some(detail_rx),
            project_dir: None,
            detail_links_task: None,
            last_poll: None,
            native: crate::adapters::todo_native::Native::new(),
            detail_native: crate::adapters::todo_detail_native::Native::new(),
        }
    }

    pub fn attach_handle(&mut self, handle: tokio::runtime::Handle) {
        self.handle = Some(handle);
    }

    pub fn take_receiver(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<Message>> {
        self.rx.take()
    }

    /// 详情结果的接收端(`boot.rs` 挂成 `Msg::TodoDetail`)。
    pub fn take_detail_receiver(
        &mut self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<TodoDetailResult>> {
        self.detail_rx.take()
    }

    /// 切当前项目(不丢别的项目的状态)。
    pub fn set_project(&mut self, project_id: Option<i64>) {
        if self.current != project_id {
            if let Some(old) = self.current
                && let Some(state) = self.states.get_mut(&old)
            {
                // 切走后旧项目的在途结果作废:即便稍后切回来,也不能被上一轮
                // 的迟到 Loaded 覆盖。
                state.requests.invalidate("todos");
                state.requests.invalidate("categories");
                // 弹窗属于具体项目,切走就关(Dozer 切工作区同口径);
                // close_detail 会顺带 abort 盯梢任务。
                state.close_detail();
            }
            self.project_dir = None;
        }
        self.current = project_id;
        self.native.set_project(project_id);
        if let Some(id) = project_id {
            self.states.entry(id).or_default();
        }
    }

    pub fn current_project(&self) -> Option<i64> {
        self.current
    }

    /// 取某个项目的状态(测试与产品视图用)。
    pub fn state(&self, project_id: i64) -> Option<&WorkspaceState> {
        self.states.get(&project_id)
    }

    pub fn current_state(&self) -> Option<&WorkspaceState> {
        self.current.and_then(|id| self.states.get(&id))
    }

    /// 面板切入:拉一次列表与分类树。没有当前项目或没有运行时句柄时什么都不做。
    pub fn activate(&mut self, project_path: Option<PathBuf>) {
        // 记住项目根目录,详情弹窗算链接、开文件都要用;`None` 时沿用旧值。
        if project_path.is_some() {
            self.project_dir = project_path.clone();
        }
        let (Some(project_id), Some(handle)) = (self.current, self.handle.clone()) else {
            return;
        };
        let services = self.services();
        let state = self.states.entry(project_id).or_default();
        let tx = self.tx.clone();
        let ctx = dozer_panel_host::ActivationCtx {
            project_id,
            project_path,
            io: dozer_panel_host::PanelIo::new(services, handle, move |message| {
                let _ = tx.send(message);
            }),
        };
        dozer_panel_todo::on_activate(state, &ctx);
    }

    /// 处理一条库消息,返回需要产品落地的效果。
    pub fn update(&mut self, msg: Message) -> Vec<TodoEffect> {
        self.update_with_alive(msg, &|_, _| false)
    }

    /// 同 [`Self::update`],但额外接受"会话是否活着"的判断:详情弹窗改状态后
    /// 要不要跳到组内下一条,取决于任务此刻的展示状态(有进行中会话算进行中)。
    /// 纯逻辑路径(`update`)一律按"没活着"处理。
    pub fn update_with_alive(
        &mut self,
        msg: Message,
        session_alive: &dyn Fn(i64, &str) -> bool,
    ) -> Vec<TodoEffect> {
        // 库的少数变体由内核拦截,产品给出明确去向。
        match &msg {
            Message::ToggleListCollapse => return vec![TodoEffect::ToggleListCollapse],
            // 「处理」:不走库的乐观插回合分支(Dozer 内核同款拦截),直接 spawn
            // 后端执行,结果经详情通道回来后由 `apply_detail` 落状态。
            Message::DetailReplySubmit => {
                return if self.process_detail() {
                    vec![TodoEffect::ProcessNow]
                } else {
                    Vec::new()
                };
            }
            // 发送给 Agent:先关弹窗(与 Dozer 内核一致),再让产品粘任务引用。
            Message::DetailSendToAgent(id) => {
                let id = *id;
                self.update_with_alive(Message::DetailClose, session_alive);
                return vec![TodoEffect::SendToAgent { todo_id: id }];
            }
            // 弹窗里的菜单入口由产品建原生菜单弹出;日历由产品开一个盖在弹窗
            // 上的日历窗口(与 Dozer `todo_detail_overlay` 同口径)。
            Message::DetailMenuToggle(menu) => {
                return match menu {
                    DetailMenu::Status => vec![TodoEffect::DetailStatusMenu],
                    DetailMenu::Category => vec![TodoEffect::DetailCategoryMenu],
                    DetailMenu::Calendar => vec![TodoEffect::CalendarToggle],
                };
            }
            Message::TextInputMenuOpen(_)
            | Message::CategoryContextMenuOpen(_)
            | Message::CategoryRowPress(_)
            | Message::Hover(_, _) => return Vec::new(),
            _ => {}
        }

        // 详情弹窗改状态后跳到组内下一条(与「下一条」同序、不循环)。判断必须
        // 在库 update 之前:库会乐观地把展示状态改掉。
        let advance = match &msg {
            Message::DetailSetStatus(target) => self
                .current_state()
                .and_then(|state| {
                    let idx = state.detail_open_idx()?;
                    let item = state.items().get(idx)?;
                    let alive = item
                        .dispatch_session_id
                        .as_deref()
                        .is_some_and(|sid| session_alive(item.project_id, sid));
                    Some(state.detail_advances_after_status(*target, alive))
                })
                .unwrap_or(false),
            _ => false,
        };

        // 详情导航:先让库切任务,切成了再补拉数据(Dozer `todo_detail_navigate`)。
        let navigating = matches!(msg, Message::DetailNavigate(_));
        let navigate_from = if navigating {
            self.current_state().and_then(|s| s.detail_open_id())
        } else {
            None
        };

        let project_id = match msg.result_project() {
            Some(pid) if Some(pid) != self.current => {
                // Review Focus 2:上一个项目的在途结果不能写进当前项目,也不能
                // 悄悄写回已切走的旧项目(请求令牌随切项目作废)。
                return Vec::new();
            }
            Some(pid) => pid,
            None => {
                let Some(pid) = self.current else {
                    return Vec::new();
                };
                pid
            }
        };

        let state = self.states.entry(project_id).or_default();
        let Some(handle) = self.handle.clone() else {
            // 尚未进入 iced 运行时(纯逻辑测试):只吸收纯状态结果,不发请求。
            match msg {
                Message::Loaded(items) => state.items = items,
                Message::CategoriesLoaded(categories) => state.categories = categories,
                Message::LoadFailed(_, _)
                | Message::Mutated(_)
                | Message::CategoryMutated(_)
                | Message::AsyncResult(..) => {}
                _ => {}
            }
            return Vec::new();
        };
        let service = Arc::clone(&self.service);
        let tx = self.tx.clone();
        dozer_panel_todo::update(state, msg, project_id, &service, &handle, move |message| {
            let _ = tx.send(message);
        });
        if navigating {
            self.refetch_after_navigate(navigate_from);
        }
        // `Loaded` 可能带着"待开弹窗"的请求(`open_detail_by_id` 记下的)。
        self.open_pending(project_id);
        if advance {
            // `DetailNavigate` 不会再算 advance,递归只有一层。
            return self.update_with_alive(Message::DetailNavigate(1), session_alive);
        }
        Vec::new()
    }

    /// 面板可见时的定时刷新。自限速,只刷新当前项目。
    pub fn poll(&mut self, now: Instant) {
        let (Some(project_id), Some(handle)) = (self.current, self.handle.clone()) else {
            return;
        };
        if self
            .last_poll
            .is_some_and(|last| now.duration_since(last) < POLL_INTERVAL)
        {
            return;
        }
        self.last_poll = Some(now);
        let state = self.states.entry(project_id).or_default();
        let tx = self.tx.clone();
        let emit = move |message| {
            let _ = tx.send(message);
        };
        dozer_panel_todo::request_todos_refresh(
            &state.requests,
            project_id,
            &self.service,
            &handle,
            emit.clone(),
        );
        dozer_panel_todo::request_categories_refresh(
            &state.requests,
            project_id,
            &self.service,
            &handle,
            emit,
        );
    }

    /// 页面事件 → 库的 `route_event` → 同一条 `Message` / 指派 / 详情路口。
    pub fn handle_webview_event(
        &mut self,
        event: dozer_panel_todo::TodoWebviewEvent,
    ) -> Vec<TodoEffect> {
        use dozer_panel_todo::Routed;
        let Some(project_id) = self.current else {
            return Vec::new();
        };
        let items = match self.states.get(&project_id) {
            Some(state) => state.items().to_vec(),
            None => return Vec::new(),
        };
        match dozer_panel_todo::route_event(&items, event) {
            Some(Routed::Message(message)) => self.update(message),
            Some(Routed::SendToAgent { id }) => vec![TodoEffect::SendToAgent { todo_id: id }],
            Some(Routed::OpenDetail { idx, group }) => {
                let Some(dir) = self.project_dir.clone() else {
                    return Vec::new();
                };
                self.open_detail(idx, group, &dir);
                Vec::new()
            }
            Some(Routed::RefreshLinks) => {
                self.refresh_detail_links();
                Vec::new()
            }
            // 以下都只由详情弹窗里的网页发出(Dozer `todo_execution.rs` 同款)。
            Some(Routed::OpenFile { path, line }) => {
                self.open_detail_file(path, line);
                Vec::new()
            }
            Some(Routed::CheckPaths { paths }) => {
                self.check_detail_paths(paths);
                Vec::new()
            }
            Some(Routed::CloseFile) => {
                self.update(Message::DetailCloseFile);
                Vec::new()
            }
            Some(Routed::OpenInPreview) => self.open_detail_in_preview(),
            Some(Routed::OpenSession {
                conversation_id,
                agent,
            }) => self.open_detail_session(conversation_id, agent),
            // Digger 没有 Git Log 面板:提交引用不可打开(链接已 restrict 掉)。
            Some(Routed::OpenCommit { .. }) | None => Vec::new(),
        }
    }

    /// 排空库的提示发件箱(产品落 stderr;没有 Toast 机制)。
    pub fn take_notices(&mut self) -> Vec<(String, String)> {
        let Some(state) = self.current.and_then(|id| self.states.get_mut(&id)) else {
            return Vec::new();
        };
        state
            .take_outbox()
            .into_iter()
            .map(|n| (format!("{:?}", n.level), n.text.fallback))
            .collect()
    }

    /// 排空只写日志的诊断(如 `diggerd` 不可用时的静默读失败)。
    pub fn take_diagnostics(&mut self) -> Vec<String> {
        let Some(state) = self.current.and_then(|id| self.states.get_mut(&id)) else {
            return Vec::new();
        };
        state.take_diagnostics()
    }

    /// 两栏视图(左分类树 | 右内容)。没有当前项目时给一块空态。
    pub fn panes(&self, collapsed: bool) -> (Element<'_, Msg>, Element<'_, Msg>) {
        let Some(state) = self.current_state() else {
            let empty: Element<'_, Msg> = iced::widget::text("请先打开一个 Project").into();
            return (empty, iced::widget::text("").into());
        };
        let display = TodoDisplay { collapsed };
        let (list, content) = dozer_panel_todo::view::view(
            &display,
            state,
            self.native.failed(),
            dozer_panel_todo::view::TodoPaneGeometry {
                sidebar_width: iced::Length::Fill,
                sidebar_outer: Border::default(),
                content_width: iced::Length::Fill,
                content_outer: Border::default(),
            },
        );
        (list.map(Msg::Todo), content.map(Msg::Todo))
    }

    pub fn list_view(&self, collapsed: bool) -> Element<'_, Msg> {
        self.panes(collapsed).0
    }

    pub fn content_view(&self, collapsed: bool) -> Element<'_, Msg> {
        self.panes(collapsed).1
    }

    pub fn sync_native(
        &mut self,
        window: iced::window::Id,
        visible: bool,
        rect: bytehost_core::LogicalRect,
    ) -> iced::Task<crate::adapters::todo_native::Event> {
        let empty = WorkspaceState::default();
        let state = self
            .current
            .and_then(|id| self.states.get(&id))
            .unwrap_or(&empty);
        self.native.sync(window, visible, rect, state)
    }

    /// 给库构造服务束:只有 `todo` 是真实的,其余全是 `UnavailableService`。
    fn services(&self) -> Services {
        use crate::adapters::project::UnavailableService;
        let unavailable =
            |reason: &str| -> Arc<UnavailableService> { Arc::new(UnavailableService::new(reason)) };
        Services {
            usage: unavailable("Todo 面板不用用量服务"),
            todo: Arc::clone(&self.service),
            project: unavailable("Todo 面板不用项目服务"),
            transcript: unavailable("Todo 面板不用转录服务"),
            memory: unavailable("Todo 面板不用记忆服务"),
            group_chat: unavailable("Todo 面板不用群聊服务"),
            conversation: unavailable("Todo 面板不用会话服务"),
            summary: unavailable("Todo 面板不用总结服务"),
            codehealth: unavailable("Todo 面板不用健康服务"),
            context: unavailable("Todo 面板不用上下文服务"),
            bookmark: unavailable("Todo 面板不用书签服务"),
            locale: unavailable("Todo 面板不用语言服务"),
            daemon: unavailable("Todo 面板不用 daemon 服务"),
            session: unavailable("Todo 面板不用 session 服务"),
        }
    }
}

/// 待办的展示适配:面板头、折叠按钮、分隔线与内边距。悬停动画在 Digger
/// 一期不做(与 Usage 的显式最小口径一致),返回 0。
pub(crate) struct TodoDisplay {
    collapsed: bool,
}

impl dozer_panel_todo::adapter::PanelDisplay for TodoDisplay {
    fn locale(&self) -> &str {
        crate::settings::language::code()
    }

    fn hover_progress(&self, _slot: bytehost_desktop::HoverSlot) -> f32 {
        0.0
    }

    fn list_collapsed(&self) -> bool {
        self.collapsed
    }

    fn list_collapse_button<'a, M: Clone + 'a>(
        &self,
        collapsed: bool,
        tooltip_collapse: String,
        tooltip_expand: String,
        on_select: M,
        _on_hover: impl Fn(bool) -> M + 'a,
    ) -> Element<'a, M, iced_widget::Theme, iced_renderer::Renderer> {
        use byteui::interaction::icons::{self, IconKind};
        use iced::widget::{button, container, text, tooltip};
        let (icon, tip) = if collapsed {
            (IconKind::PanelRightOpen, tooltip_expand)
        } else {
            (IconKind::PanelRightClose, tooltip_collapse)
        };
        tooltip(
            button(icons::view(
                icon,
                byteui::theme::icon_size::row(),
                byteui::theme::color::current().dim,
            ))
            .on_press(on_select)
            .style(crate::adapters::collapse_button_style()),
            container(text(tip).size(byteui::theme::font::body()))
                .padding(6)
                .style(container::rounded_box),
            tooltip::Position::Bottom,
        )
        .into()
    }

    fn panel_head<'a, M: 'a>(
        &self,
        icon: byteui::interaction::icons::IconKind,
        title: String,
    ) -> Element<'a, M, iced_widget::Theme, iced_renderer::Renderer> {
        byteui::layout::panel_heading::PanelHeading::new(icon, title).into_element()
    }

    fn header_padding(&self) -> Padding {
        Padding::new(8.0 * byteui::theme::icon_size::scale())
    }

    fn tab_divider<'a, M: 'a>(
        &self,
    ) -> Element<'a, M, iced_widget::Theme, iced_renderer::Renderer> {
        byteui::layout::divider::horizontal()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::adapters::todo_detail::{DetailBackend, DetailData, TodoDetailResult};
    use dozer_model::{
        AgentKind, CategoryInfo, RuntimeCapabilities, TaskExecutionInfo, TaskExecutionStatus,
        TodoInfo, TodoStoredStatus, TurnRecord,
    };
    use dozer_services::{BoxFuture, ServiceError, ServiceErrorKind};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Default)]
    struct FakeData {
        items: HashMap<i64, Vec<TodoInfo>>,
        categories: HashMap<i64, Vec<CategoryInfo>>,
        next_id: i64,
    }

    pub(crate) struct FakeTodo {
        data: Mutex<FakeData>,
        fail: Mutex<Option<ServiceErrorKind>>,
        list_calls: AtomicUsize,
        category_calls: AtomicUsize,
        mutations: Mutex<Vec<String>>,
        /// 直接让下一次读失败。
        down: AtomicBool,
    }

    impl FakeTodo {
        pub(crate) fn new() -> Self {
            Self {
                data: Mutex::new(FakeData {
                    next_id: 1,
                    ..Default::default()
                }),
                fail: Mutex::new(None),
                list_calls: AtomicUsize::new(0),
                category_calls: AtomicUsize::new(0),
                mutations: Mutex::new(Vec::new()),
                down: AtomicBool::new(false),
            }
        }

        pub(crate) fn seed(&self, project_id: i64, items: Vec<TodoInfo>) {
            self.data.lock().unwrap().items.insert(project_id, items);
        }

        fn record(&self, call: impl Into<String>) {
            self.mutations.lock().unwrap().push(call.into());
        }

        pub(crate) fn category_calls(&self) -> usize {
            self.category_calls.load(Ordering::SeqCst)
        }

        /// 跨模块的产品层测试读不到私有字段,用这个方法断言写入调用。
        pub(crate) fn mutation_recorded(&self, needle: &str) -> bool {
            self.mutations
                .lock()
                .unwrap()
                .iter()
                .any(|m| m.contains(needle))
        }

        fn error(&self) -> Option<ServiceError> {
            if self.down.load(Ordering::SeqCst) {
                return Some(ServiceError::new(
                    ServiceErrorKind::Unavailable,
                    "daemon 不可用",
                ));
            }
            self.fail
                .lock()
                .unwrap()
                .map(|kind| ServiceError::new(kind, "fake failure"))
        }
    }

    pub(crate) fn todo(id: i64, project_id: i64, text: &str) -> TodoInfo {
        TodoInfo {
            id,
            project_id,
            text: text.into(),
            done: false,
            paused: false,
            rank: 0,
            created_ms: 0,
            completed_at_ms: None,
            plan_date: None,
            dispatch_session_id: None,
            dispatch_at_ms: None,
            category_id: None,
            assigned_agent: None,
            created_by: None,
            updated_by: None,
            work_state: None,
            note: None,
        }
    }

    impl TodoService for FakeTodo {
        fn list_todos(
            &self,
            project_id: i64,
        ) -> BoxFuture<'_, Result<Vec<TodoInfo>, ServiceError>> {
            self.list_calls.fetch_add(1, Ordering::SeqCst);
            let result = match self.error() {
                Some(e) => Err(e),
                None => Ok(self
                    .data
                    .lock()
                    .unwrap()
                    .items
                    .get(&project_id)
                    .cloned()
                    .unwrap_or_default()),
            };
            Box::pin(async move { result })
        }

        fn list_categories(
            &self,
            project_id: i64,
        ) -> BoxFuture<'_, Result<Vec<CategoryInfo>, ServiceError>> {
            self.category_calls.fetch_add(1, Ordering::SeqCst);
            let result = match self.error() {
                Some(e) => Err(e),
                None => Ok(self
                    .data
                    .lock()
                    .unwrap()
                    .categories
                    .get(&project_id)
                    .cloned()
                    .unwrap_or_default()),
            };
            Box::pin(async move { result })
        }

        fn add_todo(
            &self,
            project_id: i64,
            text: String,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("add:{project_id}:{text}"));
            let mut data = self.data.lock().unwrap();
            let id = data.next_id;
            data.next_id += 1;
            data.items
                .entry(project_id)
                .or_default()
                .push(todo(id, project_id, &text));
            Box::pin(async { Ok(()) })
        }

        fn toggle_todo(&self, id: i64, done: bool) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("toggle:{id}:{done}"));
            Box::pin(async { Ok(()) })
        }

        fn edit_todo_text(&self, id: i64, text: String) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("edit:{id}:{text}"));
            Box::pin(async { Ok(()) })
        }

        fn delete_todo(&self, id: i64) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("delete:{id}"));
            let result = self.error().map_or(Ok(()), Err);
            Box::pin(async move { result })
        }
        fn reorder_todo(
            &self,
            id: i64,
            after_id: Option<i64>,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("reorder:{id}:{after_id:?}"));
            Box::pin(async { Ok(()) })
        }

        fn set_todo_plan_date(
            &self,
            id: i64,
            plan_date: Option<String>,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("plan:{id}:{plan_date:?}"));
            Box::pin(async { Ok(()) })
        }

        fn set_todo_status(
            &self,
            id: i64,
            status: TodoStoredStatus,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("status:{id}:{status:?}"));
            Box::pin(async { Ok(()) })
        }

        fn set_todo_category(
            &self,
            id: i64,
            category_id: Option<i64>,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("category:{id}:{category_id:?}"));
            Box::pin(async { Ok(()) })
        }

        fn add_category(
            &self,
            project_id: i64,
            parent_id: Option<i64>,
            name: String,
        ) -> BoxFuture<'_, Result<CategoryInfo, ServiceError>> {
            self.record(format!("add_cat:{project_id}:{parent_id:?}:{name}"));
            Box::pin(async {
                Ok(CategoryInfo {
                    id: 1,
                    project_id: 1,
                    parent_id: None,
                    name: "新分类".into(),
                    rank: 0,
                    created_ms: 0,
                    auto_poll_enabled: false,
                })
            })
        }

        fn rename_category(
            &self,
            id: i64,
            name: String,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("rename_cat:{id}:{name}"));
            Box::pin(async { Ok(()) })
        }

        fn delete_category(&self, id: i64) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("delete_cat:{id}"));
            Box::pin(async { Ok(()) })
        }

        fn reparent_category(
            &self,
            id: i64,
            new_parent_id: Option<i64>,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("reparent_cat:{id}:{new_parent_id:?}"));
            Box::pin(async { Ok(()) })
        }

        fn move_category_sibling(
            &self,
            id: i64,
            direction: dozer_model::CategoryMoveDirection,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            self.record(format!("move_cat:{id}:{direction:?}"));
            Box::pin(async { Ok(()) })
        }
    }

    /// 详情弹窗的执行后端替身。默认 capabilities 全 false(执行分支整体
    /// 跳过);`with_execution_state` 模拟支持任务执行状态 API 的守护进程。
    struct FakeBackend {
        turns: Vec<TurnRecord>,
        calls: Mutex<Vec<String>>,
        execution_state: bool,
    }

    impl FakeBackend {
        fn new(turns: Vec<TurnRecord>) -> Arc<Self> {
            Arc::new(Self {
                turns,
                calls: Mutex::new(Vec::new()),
                execution_state: false,
            })
        }

        fn with_execution_state(turns: Vec<TurnRecord>) -> Arc<Self> {
            Arc::new(Self {
                turns,
                calls: Mutex::new(Vec::new()),
                execution_state: true,
            })
        }

        fn record(&self, call: impl Into<String>) {
            self.calls.lock().unwrap().push(call.into());
        }

        fn called(&self, needle: &str) -> bool {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.contains(needle))
        }
    }

    impl DetailBackend for FakeBackend {
        fn runtime_capabilities(&self) -> BoxFuture<'static, Result<RuntimeCapabilities, String>> {
            let caps = RuntimeCapabilities {
                task_execution_state: self.execution_state,
                ..Default::default()
            };
            self.record("capabilities");
            Box::pin(async move { Ok(caps) })
        }

        fn get_execution(
            &self,
            todo_id: i64,
        ) -> BoxFuture<'static, Result<Option<TaskExecutionInfo>, String>> {
            self.record(format!("get_execution:{todo_id}"));
            Box::pin(async { Ok(None) })
        }

        fn get_turns(&self, todo_id: i64) -> BoxFuture<'static, Result<Vec<TurnRecord>, String>> {
            self.record(format!("get_turns:{todo_id}"));
            let turns = self.turns.clone();
            Box::pin(async move { Ok(turns) })
        }

        fn start_execution(
            &self,
            todo_id: i64,
            human_reply: Option<String>,
            idempotency_key: Option<String>,
        ) -> BoxFuture<'static, Result<TaskExecutionInfo, String>> {
            self.record(format!(
                "start_execution:{todo_id}:{human_reply:?}:{idempotency_key:?}"
            ));
            Box::pin(async move {
                Ok(TaskExecutionInfo {
                    attempt_id: "attempt".into(),
                    todo_id,
                    input_generation: 0,
                    idempotency_key,
                    // Succeeded 让轮询循环立刻退出,测试不用等 500ms 间隔。
                    status: TaskExecutionStatus::Succeeded,
                    error_kind: None,
                    error_message: None,
                    started_ms: None,
                    finished_ms: None,
                    conversation_id: None,
                    created_ms: 0,
                })
            })
        }

        fn process_now(
            &self,
            todo_id: i64,
            human_reply: Option<String>,
        ) -> BoxFuture<'static, Result<(), String>> {
            self.record(format!("process_now:{todo_id}:{human_reply:?}"));
            Box::pin(async { Ok(()) })
        }
    }

    /// 有当前项目、但什么都没载入过的面板(从没显示过待办面板)。
    pub(crate) fn unloaded_panel(
        fake: Arc<FakeTodo>,
        rt: &tokio::runtime::Runtime,
        project_id: i64,
    ) -> TodoPanel {
        let mut p = TodoPanel::new(fake, FakeBackend::new(Vec::new()));
        p.attach_handle(rt.handle().clone());
        p.set_project(Some(project_id));
        p
    }

    fn panel(fake: Arc<FakeTodo>) -> (TodoPanel, tokio::runtime::Runtime) {
        panel_with_backend(fake, FakeBackend::new(Vec::new()))
    }

    fn panel_with_backend(
        fake: Arc<FakeTodo>,
        backend: Arc<FakeBackend>,
    ) -> (TodoPanel, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let service: Arc<dyn TodoService> = fake;
        let mut p = TodoPanel::new(service, backend);
        p.attach_handle(rt.handle().clone());
        (p, rt)
    }

    fn drain_messages(p: &mut TodoPanel) {
        let messages = {
            let Some(rx) = p.rx.as_mut() else { return };
            let mut messages = Vec::new();
            while let Ok(msg) = rx.try_recv() {
                messages.push(msg);
            }
            messages
        };
        for msg in messages {
            p.update(msg);
        }
        let results = {
            let Some(rx) = p.detail_rx.as_mut() else {
                return;
            };
            let mut results = Vec::new();
            while let Ok(result) = rx.try_recv() {
                results.push(result);
            }
            results
        };
        for result in results {
            p.apply_detail(result);
        }
    }

    pub(crate) fn drain(p: &mut TodoPanel, rt: &tokio::runtime::Runtime) {
        // 让 spawn 的任务先跑完再取结果。
        rt.block_on(async { tokio::task::yield_now().await });
        drain_messages(p);
    }

    /// 详情拉取涉及 spawn_blocking(算链接)和链式 spawn(列表到位后才开弹窗、
    /// 开完才拉回合),单次 yield 不够,用真实时间多推几轮。
    fn drain_detail(p: &mut TodoPanel, rt: &tokio::runtime::Runtime) {
        for _ in 0..3 {
            rt.block_on(async { tokio::time::sleep(Duration::from_millis(50)).await });
            drain_messages(p);
        }
    }

    /// 详情链接要一个项目目录;非仓库目录 `collect` 会容忍并给空链接。
    fn detail_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("digger-todo-detail-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // —— 产品层测试(product/tests/todo_popup.rs)也用的夹具 ——

    pub(crate) use todo as todo_item;

    /// 项目 7、列表就绪、详情弹窗已打开(idx 0,整组)的面板。
    pub(crate) fn detail_panel(items: Vec<TodoInfo>) -> (TodoPanel, tokio::runtime::Runtime) {
        let (p, rt, _fake) = detail_panel_with_fake(items);
        (p, rt)
    }

    /// 同 [`detail_panel`],但把服务替身也交出来,供断言落库调用。
    pub(crate) fn detail_panel_with_fake(
        items: Vec<TodoInfo>,
    ) -> (TodoPanel, tokio::runtime::Runtime, Arc<FakeTodo>) {
        let group: Vec<i64> = items.iter().map(|t| t.id).collect();
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, items);
        let (mut p, rt) = panel_with_backend(fake.clone(), FakeBackend::new(Vec::new()));
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        p.open_detail(0, group, &detail_dir("product"));
        drain_detail(&mut p, &rt);
        assert!(
            p.state(7).is_some_and(|s| s.detail_popup_open()),
            "夹具:详情弹窗必须已打开"
        );
        (p, rt, fake)
    }

    /// 走正常消息路径把详情弹窗切到文件视图(`DetailFileLoaded` 要 seq 配对)。
    pub(crate) fn show_detail_file(
        p: &mut TodoPanel,
        project_id: i64,
        view: dozer_panel_todo::DetailFileView,
    ) {
        let seq = p
            .states
            .get_mut(&project_id)
            .expect("夹具:项目状态存在")
            .begin_detail_file();
        p.update(Message::DetailFileLoaded(project_id, seq, view));
        assert!(
            p.state(project_id).is_some_and(|s| s.detail_file.is_some()),
            "夹具:文件视图应已打开"
        );
    }

    #[test]
    fn activate_loads_todos_and_categories_for_the_current_project() {
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![todo(1, 7, "买牛奶"), todo(2, 7, "写报告")]);
        let (mut p, rt) = panel(fake);
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        let state = p.state(7).expect("state");
        assert_eq!(state.items().len(), 2);
    }

    #[test]
    fn results_for_a_previous_project_are_dropped() {
        let fake = Arc::new(FakeTodo::new());
        fake.seed(1, vec![todo(1, 1, "A 的任务")]);
        fake.seed(2, vec![todo(2, 2, "B 的任务")]);
        let (mut p, rt) = panel(fake);
        p.set_project(Some(1));
        p.activate(None);
        // A 的结果还没取走就切到 B。
        p.set_project(Some(2));
        drain(&mut p, &rt);
        assert!(
            p.state(2).unwrap().items().is_empty(),
            "B 不能被 A 的结果污染"
        );
        p.set_project(Some(1));
        assert!(p.state(1).unwrap().items().is_empty(), "A 的在途结果应作废");
    }

    #[test]
    fn unavailable_reads_keep_the_last_list_and_stay_silent() {
        let fake = Arc::new(FakeTodo::new());
        fake.seed(
            7,
            vec![todo(1, 7, "一"), todo(2, 7, "二"), todo(3, 7, "三")],
        );
        let (mut p, rt) = panel(fake.clone());
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        assert_eq!(p.state(7).unwrap().items().len(), 3);

        fake.down.store(true, Ordering::SeqCst);
        p.update(Message::LoadFailed(
            ServiceErrorKind::Unavailable,
            "down".into(),
        ));
        assert_eq!(p.state(7).unwrap().items().len(), 3);
        assert!(p.take_notices().is_empty());

        fake.down.store(false, Ordering::SeqCst);
        p.activate(None);
        drain(&mut p, &rt);
        assert_eq!(p.state(7).unwrap().items().len(), 3);
    }

    #[test]
    fn non_unavailable_read_failures_produce_a_notice() {
        let (mut p, _rt) = panel(Arc::new(FakeTodo::new()));
        p.set_project(Some(7));
        p.update(Message::LoadFailed(
            ServiceErrorKind::Rejected,
            "boom".into(),
        ));
        let notices = p.take_notices();
        assert_eq!(notices.len(), 1);
        assert!(!notices[0].1.is_empty());
    }

    #[test]
    fn states_are_kept_per_project() {
        let (mut p, _rt) = panel(Arc::new(FakeTodo::new()));
        p.set_project(Some(7));
        p.states.get_mut(&7).unwrap().items = vec![todo(1, 7, "7 的任务")];
        p.set_project(Some(8));
        assert!(p.state(8).unwrap().items().is_empty());
        p.set_project(Some(7));
        assert_eq!(p.state(7).unwrap().items().len(), 1);
    }

    #[test]
    fn poll_is_rate_limited_and_only_refreshes_the_current_project() {
        let fake = Arc::new(FakeTodo::new());
        let (mut p, rt) = panel(fake.clone());
        p.set_project(Some(7));
        let t0 = Instant::now();
        p.poll(t0);
        p.poll(t0 + Duration::from_millis(200));
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(50)).await });
        assert_eq!(fake.list_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fake.category_calls.load(Ordering::SeqCst), 1);
        p.poll(t0 + POLL_INTERVAL);
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(50)).await });
        assert_eq!(fake.list_calls.load(Ordering::SeqCst), 2);

        p.set_project(None);
        p.poll(t0 + POLL_INTERVAL * 3);
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(50)).await });
        assert_eq!(fake.list_calls.load(Ordering::SeqCst), 2, "没有项目不轮询");
    }

    #[test]
    fn every_library_message_has_an_explicit_disposition() {
        enum D {
            Effect,
            Ignored,
            Handled,
        }
        fn disposition(m: &Message) -> D {
            match m {
                // 拦截后产生宿主效果:面板收起、「处理」后台执行、发给
                // Agent、状态 / 分类原生菜单。
                Message::ToggleListCollapse
                | Message::DetailReplySubmit
                | Message::DetailSendToAgent(..)
                | Message::DetailMenuToggle(..) => D::Effect,
                Message::TextInputMenuOpen(_)
                | Message::CategoryContextMenuOpen(_)
                | Message::CategoryRowPress(_)
                | Message::Hover(_, _) => D::Ignored,
                Message::AsyncResult(..)
                | Message::Toggle(_)
                | Message::StatusPick(..)
                | Message::CalendarPick(..)
                | Message::ClearListRequest
                | Message::ClearListCancel
                | Message::ClearListConfirm
                | Message::Loaded(_)
                | Message::Mutated(_)
                | Message::CategoriesLoaded(_)
                | Message::LoadFailed(..)
                | Message::CategoryMutated(_)
                | Message::CategoryToggleExpand(_)
                | Message::CategorySelect(_)
                | Message::SelectView(_)
                | Message::CategoryNewChild(_)
                | Message::CategoryNewSibling(_)
                | Message::CategoryDelete(_)
                | Message::CategoryRenameStart(_)
                | Message::CategoryRenameEdit(_)
                | Message::CategoryRenameSubmit
                | Message::CategoryMoveSibling(..)
                | Message::CategoryDragOver(_)
                | Message::CategoryDragRelease(_)
                | Message::AddTask(_)
                | Message::EditText(..)
                | Message::ReorderTo { .. }
                | Message::SetCategory(..)
                | Message::ContentRetry
                | Message::DetailClose
                | Message::DetailReplyInput(_)
                | Message::DetailNavigate(..)
                | Message::DetailCloseFile
                | Message::DetailFileLoaded(..)
                | Message::DetailLinksLoaded(..)
                | Message::DetailPathsChecked(..)
                | Message::DetailEditDirty(..)
                | Message::DetailDeleteRequest
                | Message::DetailDeleteCancel
                | Message::DetailDeleteConfirm
                | Message::DetailSetStatus(..)
                | Message::DetailSetCategory(..)
                | Message::DetailSetDate(..)
                | Message::SourceSelect(..)
                | Message::StatusSelect(..)
                | Message::AddFailed(..)
                | Message::UiState { .. } => D::Handled,
            }
        }
        // 编译期穷尽性就是本测试的目的:库新增变体会让上面的 match 编译失败。
        assert!(matches!(
            disposition(&Message::ToggleListCollapse),
            D::Effect
        ));
    }

    fn page_panel() -> (TodoPanel, tokio::runtime::Runtime, Arc<FakeTodo>) {
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![todo(1, 7, "一"), todo(2, 7, "二")]);
        let (mut p, rt) = panel(fake.clone());
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        (p, rt, fake)
    }

    #[test]
    fn page_events_become_the_same_messages_as_dozer() {
        use dozer_panel_todo::{SetStatusTarget, TodoWebviewEvent as Ev};

        let (mut p, rt, fake) = page_panel();
        for (event, expected) in [
            (
                Ev::Add {
                    text: "新任务".into(),
                    category_id: None,
                    plan_date: None,
                },
                "add:7:新任务",
            ),
            (Ev::Toggle { id: 1 }, "toggle:1:true"),
            (
                Ev::EditText {
                    id: 2,
                    text: "改".into(),
                },
                "edit:2:改",
            ),
            (
                Ev::Reorder {
                    id: 2,
                    after_id: None,
                },
                "reorder:2:None",
            ),
            (
                Ev::SetStatus {
                    id: 1,
                    state: SetStatusTarget::Done,
                },
                "status:1:Done",
            ),
            (
                Ev::SetPlanDate {
                    id: 1,
                    date: "2026-08-10".into(),
                },
                "plan:1:Some(\"2026-08-10\")",
            ),
            (
                Ev::SetCategory {
                    id: 1,
                    category_id: Some(9),
                },
                "category:1:Some(9)",
            ),
        ] {
            assert!(p.handle_webview_event(event).is_empty(), "no host effect");
            drain(&mut p, &rt);
            assert!(
                fake.mutations.lock().unwrap().iter().any(|m| m == expected),
                "missing {expected}; got {:?}",
                fake.mutations.lock().unwrap()
            );
        }
    }

    #[test]
    fn an_event_for_a_task_that_no_longer_exists_is_ignored() {
        use dozer_panel_todo::TodoWebviewEvent as Ev;
        let (mut p, rt, fake) = page_panel();
        let before = fake.mutations.lock().unwrap().len();
        for event in [
            Ev::Toggle { id: 99 },
            Ev::EditText {
                id: 99,
                text: "x".into(),
            },
        ] {
            assert!(p.handle_webview_event(event).is_empty());
            drain(&mut p, &rt);
        }
        assert_eq!(fake.mutations.lock().unwrap().len(), before);
    }

    #[test]
    fn events_for_optimistic_placeholder_ids_are_ignored() {
        use dozer_panel_todo::TodoWebviewEvent as Ev;
        let (mut p, rt, fake) = page_panel();
        let before = fake.mutations.lock().unwrap().len();
        assert!(p.handle_webview_event(Ev::Toggle { id: -1 }).is_empty());
        drain(&mut p, &rt);
        assert_eq!(fake.mutations.lock().unwrap().len(), before);
    }

    #[test]
    fn opening_a_task_fetches_turns_and_links() {
        let mut item = todo(1, 7, "跑过 agent 的任务");
        item.assigned_agent = Some(AgentKind::Claude);
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![item]);
        let turn = TurnRecord {
            role: "ai".into(),
            content: "做完了".into(),
            ..Default::default()
        };
        let backend = FakeBackend::new(vec![turn]);
        let (mut p, rt) = panel_with_backend(fake, backend.clone());
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);

        p.open_detail(0, vec![1], &detail_dir("links"));
        drain_detail(&mut p, &rt);

        let state = p.state(7).unwrap();
        assert!(state.detail_popup_open());
        assert_eq!(state.detail_open_id(), Some(1));
        assert_eq!(state.detail_turns().len(), 1);
        assert_eq!(state.detail_turns()[0].content, "做完了");
        assert!(state.detail_links.is_some(), "非仓库目录也要算出链接");
        assert!(backend.called("get_turns:1"));
        assert!(
            !backend.called("get_execution"),
            "capabilities 说没有执行状态时不查执行"
        );
    }

    #[test]
    fn a_late_result_for_another_task_or_nonce_is_dropped() {
        let mut item = todo(1, 7, "跑过 agent 的任务");
        item.assigned_agent = Some(AgentKind::Claude);
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![item]);
        let turn = TurnRecord {
            role: "ai".into(),
            content: "做完了".into(),
            ..Default::default()
        };
        let (mut p, rt) = panel_with_backend(fake, FakeBackend::new(vec![turn]));
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        p.open_detail(0, vec![1], &detail_dir("late"));
        drain_detail(&mut p, &rt);
        let nonce = p.state(7).unwrap().detail_nonce;

        // 另一个任务的迟到结果:nonce 对但 id 不对。
        p.apply_detail(TodoDetailResult {
            project_id: 7,
            todo_id: 99,
            nonce,
            kind: DetailData::Turns(vec![TurnRecord {
                role: "ai".into(),
                content: "幽灵".into(),
                ..Default::default()
            }]),
        });
        // 同一任务但弹窗已换代(nonce 过期)的结果。
        p.apply_detail(TodoDetailResult {
            project_id: 7,
            todo_id: 1,
            nonce: nonce.wrapping_add(1),
            kind: DetailData::Turns(vec![TurnRecord {
                role: "ai".into(),
                content: "幽灵".into(),
                ..Default::default()
            }]),
        });

        let state = p.state(7).unwrap();
        assert_eq!(state.detail_turns().len(), 1);
        assert_eq!(state.detail_turns()[0].content, "做完了");
    }

    #[test]
    fn switching_project_closes_the_popup() {
        let mut item = todo(1, 7, "跑过 agent 的任务");
        item.assigned_agent = Some(AgentKind::Claude);
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![item]);
        let turn = TurnRecord {
            role: "ai".into(),
            content: "做完了".into(),
            ..Default::default()
        };
        let (mut p, rt) = panel_with_backend(fake, FakeBackend::new(vec![turn]));
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        p.open_detail(0, vec![1], &detail_dir("switch"));
        drain_detail(&mut p, &rt);
        assert!(p.state(7).unwrap().detail_popup_open());
        let nonce = p.state(7).unwrap().detail_nonce;

        p.set_project(Some(8));
        assert!(
            !p.state(7).unwrap().detail_popup_open(),
            "切项目要关掉旧项目的弹窗"
        );

        // 旧项目的迟到结果:current 已经不是 7,必须丢弃。
        p.apply_detail(TodoDetailResult {
            project_id: 7,
            todo_id: 1,
            nonce,
            kind: DetailData::Turns(vec![TurnRecord {
                role: "ai".into(),
                content: "幽灵".into(),
                ..Default::default()
            }]),
        });
        // close_detail 已清空回合并换了 nonce,幽灵结果不得写回。
        assert!(p.state(7).unwrap().detail_turns().is_empty());
    }

    #[test]
    fn a_task_that_never_ran_fetches_no_turns() {
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![todo(1, 7, "没跑过的任务")]);
        let backend = FakeBackend::new(Vec::new());
        let (mut p, rt) = panel_with_backend(fake, backend.clone());
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);

        p.open_detail(0, vec![1], &detail_dir("never-ran"));
        drain_detail(&mut p, &rt);

        let state = p.state(7).unwrap();
        assert!(state.detail_popup_open());
        assert!(
            !backend.called("get_turns"),
            "没有 agent 也没有派发会话时不拉回合"
        );
        assert!(state.detail_links.is_some(), "链接照常计算");
    }

    #[test]
    fn opening_by_id_before_the_list_loads_opens_once_it_arrives() {
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![todo(1, 7, "一"), todo(2, 7, "二")]);
        let (mut p, rt) = panel_with_backend(fake, FakeBackend::new(Vec::new()));
        p.set_project(Some(7));
        // 不 activate:列表还没加载,记下待开任务并触发一次刷新。
        p.open_detail_by_id(2, &detail_dir("by-id"));
        assert!(!p.detail_open(), "列表没到之前弹窗不开");
        drain_detail(&mut p, &rt);
        let state = p.state(7).unwrap();
        assert_eq!(state.detail_open_id(), Some(2), "列表到位后补开弹窗");
    }

    #[test]
    fn open_detail_from_the_page_event_opens_the_popup() {
        use dozer_panel_todo::TodoWebviewEvent as Ev;
        let (mut p, rt, fake) = page_panel();
        p.project_dir = Some(detail_dir("page-event"));
        assert!(
            p.handle_webview_event(Ev::OpenDetail { id: 1, group: None })
                .is_empty(),
            "打开弹窗不产生宿主效果"
        );
        drain_detail(&mut p, &rt);
        let state = p.state(7).unwrap();
        assert!(state.detail_popup_open());
        assert_eq!(state.detail_open_id(), Some(1));
        assert!(fake.mutations.lock().unwrap().is_empty());
    }

    #[test]
    fn setting_a_status_advances_to_the_next_task_in_the_group() {
        use dozer_panel_todo::TodoState;
        let (mut p, rt) = detail_panel(vec![todo_item(1, 7, "一"), todo_item(2, 7, "二")]);
        // 条件用库的判定:目标状态与当前显示态不同、无草稿、组内有下一条。
        assert!(
            p.state(7)
                .unwrap()
                .detail_advances_after_status(TodoState::InProgress, false)
        );
        assert!(
            p.update(Message::DetailSetStatus(TodoState::InProgress))
                .is_empty()
        );
        drain(&mut p, &rt);
        assert_eq!(
            p.state(7).unwrap().detail_open_id(),
            Some(2),
            "设完状态跳到组内下一条"
        );
        // 组内最后一条没有下一条:设完不动。
        assert!(
            p.update(Message::DetailSetStatus(TodoState::Done))
                .is_empty()
        );
        drain(&mut p, &rt);
        assert_eq!(p.state(7).unwrap().detail_open_id(), Some(2));
    }

    #[test]
    fn processing_uses_the_execution_api_when_the_daemon_supports_it_and_falls_back_otherwise() {
        let mut item = todo_item(1, 7, "跑过 agent 的任务");
        item.assigned_agent = Some(AgentKind::Claude);

        // 守护进程支持执行状态:start_execution + 每次点击一个幂等键,轮到终态为止。
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![item.clone()]);
        let backend = FakeBackend::with_execution_state(Vec::new());
        let (mut p, rt) = panel_with_backend(fake, backend.clone());
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        p.open_detail(0, vec![1], &detail_dir("process-exec"));
        drain_detail(&mut p, &rt);

        p.update(Message::DetailReplyInput("继续".into()));
        assert_eq!(
            p.update(Message::DetailReplySubmit),
            vec![TodoEffect::ProcessNow]
        );
        {
            let state = p.state(7).unwrap();
            assert!(state.detail_processing, "点击后置处理中");
            assert!(state.detail_reply_draft().is_empty(), "草稿被清空");
            assert!(state.detail_execution_error.is_none());
        }
        drain_detail(&mut p, &rt);
        assert!(
            backend.called("start_execution:1:Some(\"继续\"):Some("),
            "带幂等键:一次点击一个键,超时不重放"
        );
        assert!(
            !backend.called("process_now"),
            "守护进程支持执行 API 时不走旧路径"
        );
        assert!(
            !p.state(7).unwrap().detail_processing,
            "执行到终态后清掉处理中"
        );

        // 守护进程不支持:退回 process_now;处理中由回来的权威回合列表清掉。
        let fake = Arc::new(FakeTodo::new());
        fake.seed(7, vec![item]);
        let backend = FakeBackend::new(Vec::new());
        let (mut p, rt) = panel_with_backend(fake, backend.clone());
        p.set_project(Some(7));
        p.activate(None);
        drain(&mut p, &rt);
        p.open_detail(0, vec![1], &detail_dir("process-fallback"));
        drain_detail(&mut p, &rt);

        p.update(Message::DetailReplyInput("继续".into()));
        assert_eq!(
            p.update(Message::DetailReplySubmit),
            vec![TodoEffect::ProcessNow]
        );
        assert!(p.state(7).unwrap().detail_processing);
        drain_detail(&mut p, &rt);
        assert!(backend.called("process_now:1:Some(\"继续\")"));
        assert!(!backend.called("start_execution"));
        assert!(
            !p.state(7).unwrap().detail_processing,
            "权威回合列表回来后清掉处理中"
        );
    }

    #[test]
    fn open_in_preview_keeps_the_line() {
        use dozer_panel_todo::TodoWebviewEvent as Ev;
        let (mut p, _rt) = detail_panel(vec![todo_item(1, 7, "任务")]);
        show_detail_file(
            &mut p,
            7,
            dozer_panel_todo::DetailFileView {
                abs_path: "/repo/a.rs".into(),
                rel_path: "a.rs".into(),
                line: Some(42),
                text: Some("fn main() {}".into()),
                notice: None,
                kind: "code",
            },
        );
        assert_eq!(
            p.handle_webview_event(Ev::OpenInPreview),
            vec![TodoEffect::OpenInPreview {
                path: PathBuf::from("/repo/a.rs"),
                line: Some(42),
            }],
            "跳到预览面板带行号定位"
        );
        assert!(!p.detail_open(), "跳转前关弹窗");
    }

    #[test]
    fn opening_a_listed_session_switches_to_conversations() {
        use dozer_panel_todo::TodoWebviewEvent as Ev;
        use dozer_panel_todo::links::{DetailLinks, LinkedSession};
        let (mut p, _rt) = detail_panel(vec![todo_item(1, 7, "任务")]);
        p.update(Message::DetailLinksLoaded(
            7,
            1,
            DetailLinks {
                sessions: vec![LinkedSession {
                    agent: "claude".into(),
                    started_ms: 0,
                    ended_ms: None,
                    conversation_id: Some("cid".into()),
                }],
                ..Default::default()
            },
        ));
        // 没列出的 id:忽略,弹窗保持打开。
        assert!(
            p.handle_webview_event(Ev::OpenSession {
                conversation_id: "nope".into(),
                agent: "claude".into(),
            })
            .is_empty()
        );
        assert!(p.detail_open());
        assert_eq!(
            p.handle_webview_event(Ev::OpenSession {
                conversation_id: "cid".into(),
                agent: "claude".into(),
            }),
            vec![TodoEffect::OpenSession {
                conversation_id: "cid".into(),
                agent: AgentKind::Claude,
            }]
        );
        assert!(!p.detail_open(), "跳转前关弹窗");
    }
}
