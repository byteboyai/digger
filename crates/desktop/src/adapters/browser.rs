//! 浏览器面板的项目级宿主:每个项目一份库 `State`(页签 / 地址栏 / 收藏夹缓存),库负责状态机与视图,
//! 这里只接 Digger 的消息、异步通道、地址栏焦点探针和右键菜单。
//!
//! 网页本身由原生子视图承载(`browser_native`,Task 7);这里不碰 wry。后退 / 前进 / 刷新只是记下来
//! ([`BrowserPanel::take_nav`]),由原生层取走执行。
use bytehost_desktop::web_child::ZoomShortcut;
use std::collections::HashMap;
use std::sync::Arc;

use bytehost_chrome::{BodyArea, Rect};
use bytehost_core::LogicalRect;
use bytehost_core::id::PanelId;
use bytehost_desktop::web_child::WebTabSpec;
use byteui::interaction::tab_bar::TabBarEvent;
use dozer_model::ProjectInfo;
use dozer_panel_browser::{FindRequest, Message, NavAction, State, addr_field_id, chrome_top_px};
use dozer_services::BookmarkService;
use iced::widget::{column, container, operation};
use iced::{Border, Element, Length, Task, window};

use super::browser_addr_menu::{AddrEdit, pasted_addr};
use super::browser_display::DiggerBrowserDisplay;
use super::browser_native::{self, BrowserNative, Desired, Outcome, Sidebar, webview_rect};
use super::browser_scope::{BrowserScope, HOME_URL};
use super::notice::NoticeBar;
use crate::product::Msg;

/// 收藏夹侧栏想要的像素宽度(v1 固定,分隔条不可拖,见 `browser_display`;与 Dozer 的默认值相同)。
/// 注意库的 `view` 要的是**像素宽度**:曾把占比 0.72 传进去,侧栏只有 0.72 像素,收藏夹一片空白。
const BOOKMARKS_WIDTH: f32 = 280.0;

/// 浏览器是单栏面板(没有配对规则),骨架给的 `mirrored` 恒为假:收藏夹在网页后面。
/// 视图与网页几何共用这一个值,免得两边对"侧栏在哪"各算各的。
const SIDEBAR_MIRRORED: bool = false;

/// 本帧同步原生层需要的输入(都是产品壳算好的)。
pub struct NativeInputs {
    pub shell: Option<bytehost_chrome::ShellModel>,
    /// 这份骨架里承载浏览器的面板(工作区 / 首页不同;原生 resize 回调按它取矩形)。
    pub panel: PanelId,
    /// 画 `shell` 用的尺寸参数;原生层缩放时必须用同一套重算。
    pub metrics: bytehost_chrome::ChromeMetrics,
    pub corner_radius: f32,
    /// 当前存活的范围(项目或首页);没有、或正在关闭时为 `None`(销毁全部网页)。
    pub scope: Option<BrowserScope>,
    /// 面板内容矩形;面板没被选中时为 `None`(停放)。
    pub content: Option<Rect>,
    /// 窗口没最小化、没在关闭。
    pub window_active: bool,
    /// 有 iced 浮层会被网页盖住。
    pub overlay_open: bool,
}

pub struct BrowserPanel {
    states: HashMap<BrowserScope, State>,
    service: Arc<dyn BookmarkService>,
    handle: Option<tokio::runtime::Handle>,
    tx: tokio::sync::mpsc::UnboundedSender<(BrowserScope, Message)>,
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<(BrowserScope, Message)>>,
    nav: Vec<(BrowserScope, NavAction)>,
    /// 页签栏(byteui `TabBar`)正在拖:产品据此在拖拽期间停放网页。
    tab_dragging: bool,
    display: DiggerBrowserDisplay,
    pub native: BrowserNative,
    find_tx: tokio::sync::mpsc::UnboundedSender<()>,
    find_rx: Option<tokio::sync::mpsc::UnboundedReceiver<()>>,
    zoom_tx: tokio::sync::mpsc::UnboundedSender<ZoomShortcut>,
    zoom_rx: Option<tokio::sync::mpsc::UnboundedReceiver<ZoomShortcut>>,
    /// 页面没响应 / 网址被挡这类一次性提示。显示在页签栏上方,所以占的高度要从网页矩形里扣掉。
    pub notice: NoticeBar,
    /// 页面打不开时的错误页(范围 + 文案),盖在网页区域上;网页同时被停放。
    page_error: Option<(BrowserScope, String)>,
    /// 主窗口 id;原生右键菜单经 `window::run` 借用这扇窗口。
    native_window: Option<window::Id>,
}

/// 地址栏真实焦点变化落到库状态上;返回「这一次要不要对地址栏做一次全选」。
///
/// 只在**变化**时写(探针每 16ms 来一次,没变就什么都不做);全选只在获得焦点那一次发,
/// 库把它做成一次性标志(消费即复位),所以同一次聚焦不会重复全选。
pub fn apply_addr_focus(state: &mut State, focused: bool) -> bool {
    if state.addr_focused() == focused {
        return false;
    }
    state.set_addr_focused(focused);
    focused && state.take_addr_select_all_pending()
}

/// 地址栏此刻屏幕上显示的那一份文本:编辑中是草稿,否则是当前页签网址。
fn displayed_addr(state: &State) -> String {
    if state.addr_focused() {
        state.addr_text().to_owned()
    } else {
        state
            .desired_webviews()
            .into_iter()
            .find(|spec| spec.visible)
            .map(|spec| spec.url)
            .unwrap_or_default()
    }
}

impl BrowserPanel {
    pub fn new(service: Arc<dyn BookmarkService>) -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (find_tx, find_rx) = tokio::sync::mpsc::unbounded_channel();
        let (zoom_tx, zoom_rx) = tokio::sync::mpsc::unbounded_channel();
        Self {
            states: HashMap::new(),
            service,
            handle: None,
            tx,
            rx: Some(rx),
            nav: vec![],
            tab_dragging: false,
            display: DiggerBrowserDisplay,
            native: BrowserNative::new(),
            find_tx,
            find_rx: Some(find_rx),
            zoom_tx,
            zoom_rx: Some(zoom_rx),
            notice: NoticeBar::default(),
            page_error: None,
            native_window: None,
        }
    }

    pub fn attach_handle(&mut self, handle: tokio::runtime::Handle) {
        self.handle = Some(handle);
    }

    pub fn take_receiver(
        &mut self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<(BrowserScope, Message)>> {
        self.rx.take()
    }

    pub fn state(&self, scope: BrowserScope) -> Option<&State> {
        self.states.get(&scope)
    }

    pub fn ensure_state(&mut self, project: &ProjectInfo) -> &mut State {
        self.states
            .entry(BrowserScope::Project(project.id))
            .or_default()
    }

    /// 首页全局浏览器:首次进入时懒建(初始网址 `HOME_URL`、只刷全局收藏夹),之后一直沿用。
    pub fn activate_home(&mut self) -> Task<Msg> {
        let scope = BrowserScope::Home;
        let fresh = !self.states.contains_key(&scope);
        self.states
            .entry(scope)
            .or_insert_with(|| State::with_initial_url(HOME_URL));
        if fresh && let Some(handle) = self.handle.as_ref() {
            let tx = self.tx.clone();
            dozer_panel_browser::request_bookmarks_refresh(
                &self.states[&scope].requests,
                None,
                &self.service,
                handle,
                move |m| {
                    let _ = tx.send((scope, m));
                },
            );
        }
        Task::none()
    }

    /// 面板第一次对这个项目可见:建状态并刷新收藏夹(全局 + 本项目)。
    pub fn activate(&mut self, project: &ProjectInfo) -> Task<Msg> {
        let scope = BrowserScope::Project(project.id);
        let fresh = !self.states.contains_key(&scope);
        self.ensure_state(project);
        if fresh && let Some(handle) = self.handle.as_ref() {
            let tx = self.tx.clone();
            dozer_panel_browser::request_bookmarks_refresh(
                &self.states[&scope].requests,
                Some(project.id),
                &self.service,
                handle,
                move |m| {
                    let _ = tx.send((scope, m));
                },
            );
        }
        Task::none()
    }

    pub fn close_project(&mut self, pid: i64) {
        let scope = BrowserScope::Project(pid);
        if self.page_error_text(scope).is_some() {
            self.page_error = None;
        }
        self.states.remove(&scope);
        self.nav.retain(|(id, _)| *id != scope);
    }

    pub fn dismiss_notice(&mut self) {
        self.notice.dismiss();
    }

    /// 这个范围当前的错误页文案(没有为 `None`)。
    pub fn page_error_text(&self, scope: BrowserScope) -> Option<&str> {
        self.page_error
            .as_ref()
            .and_then(|(id, text)| (*id == scope).then_some(text.as_str()))
    }

    pub fn dismiss_page_error(&mut self) {
        self.page_error = None;
    }

    /// 提示条占的高度(没有提示为 0)。网页矩形要整体下移这么多。
    pub fn notice_height(&self) -> f32 {
        if self.notice.is_some() {
            byteui::theme::geometry::preview_chrome_top_px()
        } else {
            0.
        }
    }

    /// 本帧期望的原生状态(纯函数,不碰窗口):几何、页签清单、停放条件都在这里算。
    fn desired(&self, inputs: &NativeInputs) -> Desired {
        let state = inputs.scope.and_then(|scope| self.states.get(&scope));
        let rect = match (state, inputs.content) {
            (Some(state), Some(content)) => {
                let sidebar = state.bookmarks_open().then_some(Sidebar {
                    preferred_width: BOOKMARKS_WIDTH,
                    mirrored: SIDEBAR_MIRRORED,
                });
                // 提示条在页签栏上方,查找条在地址栏下方:都要让网页再往下。
                let find_extra = if state.find_open() {
                    dozer_panel_browser::find_bar_extra_px(self.display_gap())
                } else {
                    0.
                };
                let r = webview_rect(
                    content,
                    self.display_padding(),
                    self.notice_height() + find_extra,
                    sidebar,
                );
                let r = crate::panel_surface::native_rect(r, content, inputs.corner_radius);
                LogicalRect {
                    x: f64::from(r.x),
                    y: f64::from(r.y),
                    width: f64::from(r.w),
                    height: f64::from(r.h),
                }
            }
            // 骨架对"没有可用矩形"的约定占位;原生层见到它就不显示子视图。
            _ => LogicalRect {
                x: 0.,
                y: 0.,
                width: 1.,
                height: 1.,
            },
        };
        Desired {
            resize_layout: inputs
                .shell
                .clone()
                .map(|shell| browser_native::ResizeLayout {
                    shell,
                    panel: inputs.panel.clone(),
                    metrics: inputs.metrics,
                    padding: self.display_padding(),
                    above: self.notice_height()
                        + state
                            .filter(|s| s.find_open())
                            .map(|_| dozer_panel_browser::find_bar_extra_px(self.display_gap()))
                            .unwrap_or(0.),
                    sidebar: state.filter(|s| s.bookmarks_open()).map(|_| Sidebar {
                        preferred_width: BOOKMARKS_WIDTH,
                        mirrored: SIDEBAR_MIRRORED,
                    }),
                    corner_radius: inputs.corner_radius,
                }),
            // 范围还没建状态(面板从没激活过)等同没有范围:不建池。
            scope: state.and(inputs.scope),
            shown: inputs.content.is_some() && inputs.window_active,
            // 错误页盖住网页区域,网页要停放(原生视图总在 iced 内容之上)。
            overlay_open: inputs.overlay_open
                || inputs
                    .scope
                    .is_some_and(|scope| self.page_error_text(scope).is_some()),
            rect,
            tabs: state
                .map(|s| {
                    s.desired_webviews()
                        .into_iter()
                        .map(|spec| WebTabSpec {
                            id: spec.id,
                            url: spec.url,
                            visible: spec.visible,
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// (每帧算出的网页矩形, 原生层缩放窗口时按 `ResizeLayout` 重算的矩形)。两者必须一致。
    #[cfg(test)]
    pub(crate) fn frame_and_live_rects(
        &self,
        inputs: &NativeInputs,
        width: f32,
        height: f32,
    ) -> (LogicalRect, Option<LogicalRect>) {
        let desired = self.desired(inputs);
        let live = desired
            .resize_layout
            .and_then(|layout| layout.rect(width, height));
        (desired.rect, live)
    }

    /// 取走排队的导航:只对"现在显示的范围"的激活页签执行,别的范围 / 没有页签的丢弃。
    fn nav_targets(&mut self, scope: Option<BrowserScope>) -> Vec<(usize, NavAction)> {
        let active = scope
            .and_then(|scope| self.states.get(&scope))
            .and_then(State::active_webview_id);
        self.take_nav()
            .into_iter()
            .filter_map(|(queued, action)| {
                (Some(queued) == scope)
                    .then_some(active)
                    .flatten()
                    .map(|tab| (tab, action))
            })
            .collect()
    }

    /// 让原生层收敛到库的页签清单,并执行排队的后退 / 前进 / 刷新。
    pub fn sync_native(&mut self, window: window::Id, inputs: NativeInputs) -> Task<Msg> {
        self.native_window = Some(window);
        let desired = self.desired(&inputs);
        let scope = desired.scope;
        let navs = self.nav_targets(scope);
        let finds = self.find_targets(scope);
        let mut tasks = vec![self.native.sync(window, desired)];
        for (tab, action) in navs {
            tasks.push(self.native.nav(window, tab, action));
        }
        for (tab, request) in finds {
            tasks.push(match request {
                FindRequest::Search { query, backwards } => {
                    self.native.find(window, tab, query, backwards)
                }
                FindRequest::Clear => self.native.clear_find(window, tab),
            });
        }
        let mut tasks = vec![Task::batch(tasks).map(Msg::BrowserNative)];
        // 查找条刚打开:把焦点给输入框(真输入框这一帧才出现,所以放到 Task 里,在视图更新之后执行)。
        if scope.is_some_and(|scope| {
            self.states
                .get_mut(&scope)
                .is_some_and(|s| s.take_find_focus_pending())
        }) {
            tasks.push(operation::focus(dozer_panel_browser::find_field_id()));
        }
        Task::batch(tasks)
    }

    /// 取走库里排队的查找动作:只对"现在显示的范围"的激活页签执行,别的范围 / 没有页签的丢弃。
    fn find_targets(&mut self, scope: Option<BrowserScope>) -> Vec<(usize, FindRequest)> {
        let Some(state) = scope.and_then(|scope| self.states.get_mut(&scope)) else {
            return Vec::new();
        };
        let requests = state.take_find_requests();
        let Some(tab) = state.active_webview_id() else {
            return Vec::new();
        };
        requests.into_iter().map(|r| (tab, r)).collect()
    }

    /// ⌘F:对当前显示的范围打开查找条。
    pub fn open_find(&mut self, scope: BrowserScope) {
        if let Some(state) = self.states.get_mut(&scope) {
            state.open_find_bar();
        }
    }

    /// 给 macOS 菜单项的回调用:⌘F 被按下时往这个通道里送一个信号(回调在 AppKit 里跑、拿不到 `&mut` 面板)。
    pub fn find_shortcut_sender(&self) -> tokio::sync::mpsc::UnboundedSender<()> {
        self.find_tx.clone()
    }

    pub fn take_find_shortcut_receiver(
        &mut self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<()>> {
        self.find_rx.take()
    }

    /// 同 `find_shortcut_sender`:菜单里的缩放快捷键(Ctrl+加 / 减 / 1)经这个通道交回更新循环。
    pub fn zoom_shortcut_sender(&self) -> tokio::sync::mpsc::UnboundedSender<ZoomShortcut> {
        self.zoom_tx.clone()
    }

    pub fn take_zoom_shortcut_receiver(
        &mut self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<ZoomShortcut>> {
        self.zoom_rx.take()
    }

    /// 处理原生层事件。库消息交给 `update`(`projects` 按项目 id 取项目信息),提示进提示条。
    pub fn update_native(
        &mut self,
        event: browser_native::Event,
        project_of: impl Fn(i64) -> Option<ProjectInfo>,
    ) -> Task<Msg> {
        match self.native.update(event) {
            Some(Outcome::Lib(scope, message)) => {
                // 页面加载成功:错误页没用了。
                if matches!(message, Message::Loaded(..)) && self.page_error_text(scope).is_some() {
                    self.page_error = None;
                }
                let project = scope.project_id().and_then(project_of);
                self.update(scope, message, project.as_ref())
            }
            Some(Outcome::PageError(scope, text)) => {
                eprintln!("digger: {text}");
                self.page_error = Some((scope, text));
                Task::none()
            }
            Some(Outcome::Notice(text)) => {
                self.notice.push(text);
                Task::none()
            }
            None => Task::none(),
        }
    }

    fn display_padding(&self) -> iced::Padding {
        use dozer_panel_browser::BrowserDisplay;
        self.display.region().padding
    }

    fn display_gap(&self) -> f32 {
        use dozer_panel_browser::BrowserDisplay;
        self.display.region().gap
    }

    /// 取走后退 / 前进 / 刷新请求,交给原生层对对应范围的激活页签执行。
    pub fn take_nav(&mut self) -> Vec<(BrowserScope, NavAction)> {
        std::mem::take(&mut self.nav)
    }

    /// 页签栏此刻是否在拖。
    pub fn tab_dragging(&self) -> bool {
        self.tab_dragging
    }

    /// 在别处收到松手:拖拽已由产品代次结束,把标志清掉。
    pub fn end_tab_drag(&mut self) {
        self.tab_dragging = false;
    }

    pub fn update(
        &mut self,
        scope: BrowserScope,
        msg: Message,
        project: Option<&ProjectInfo>,
    ) -> Task<Msg> {
        let mut inner = &msg;
        while let Message::AsyncResult(_, message) = inner {
            inner = message;
        }
        // 用户要去别处(打开网址、前进后退刷新、换页签、地址栏提交):错误页让位给新的页面。
        if matches!(
            inner,
            Message::OpenUrl(_)
                | Message::Nav(_)
                | Message::AddrSubmit
                | Message::AddrSuggestionAccept(_)
                | Message::SelectTab(_)
                | Message::CloseTab(_)
                | Message::TabBar(TabBarEvent::Select(_) | TabBarEvent::Close(_))
        ) && self.page_error_text(scope).is_some()
        {
            self.page_error = None;
        }
        match inner {
            // 库对这条消息什么也不做;右键菜单由宿主自己弹。
            Message::TextInputMenuOpen(_) => return self.open_addr_menu(scope),
            Message::Nav(action) => {
                if self.states.contains_key(&scope) {
                    self.nav.push((scope, *action));
                }
                return Task::none();
            }
            // 页签栏拖拽的开始 / 结束:只记标志(产品拖拽期间停放网页),消息仍交给库。
            Message::TabBar(TabBarEvent::DragStart) => self.tab_dragging = true,
            Message::TabBar(TabBarEvent::DragEnd) => self.tab_dragging = false,
            // v1 不做收藏夹分隔条拖拽(Digger 的壳没有对应通路)。页签的选中 / 关闭 / 换位
            // 都由库内 `Message::TabBar` 处理,宿主不拦截。
            Message::ColumnDragStart => return Task::none(),
            _ => {}
        }
        self.update_library(scope, msg, project)
    }

    fn update_library(
        &mut self,
        scope: BrowserScope,
        msg: Message,
        project: Option<&ProjectInfo>,
    ) -> Task<Msg> {
        // 结果自带的作用域优先于宿主信封上写的范围(首页结果的 token 没有项目,仍是 `Home`)。
        let scope = msg
            .result_project()
            .map(BrowserScope::Project)
            .unwrap_or(scope);
        // "项目不是当前项目就丢弃"的守卫只对项目范围生效;首页范围直接放行。
        if let BrowserScope::Project(pid) = scope
            && project.is_none_or(|p| p.id != pid)
        {
            return Task::none();
        }
        let (Some(state), Some(handle)) = (self.states.get_mut(&scope), self.handle.as_ref())
        else {
            return Task::none();
        };
        let tx = self.tx.clone();
        dozer_panel_browser::update(
            state,
            msg,
            scope.project_id(),
            &self.service,
            handle,
            move |m| {
                let _ = tx.send((scope, m));
            },
        );
        Task::none()
    }

    /// 每帧探针(16ms,面板可见时):推进悬停动画,并问 iced 地址栏是否持有真实焦点。
    pub fn focus_frame(&mut self, scope: BrowserScope) -> Task<Msg> {
        let Some(state) = self.states.get_mut(&scope) else {
            return Task::none();
        };
        state.advance_hover_anims();
        let token = state.requests.begin(scope.project_id(), "host-addr-focus");
        operation::is_focused(addr_field_id())
            .map(move |focused| Msg::BrowserAddrFocused(scope, token.clone(), focused))
    }

    pub fn on_addr_focused(
        &mut self,
        scope: BrowserScope,
        token: bytehost_core::request::RequestToken,
        focused: bool,
    ) -> Task<Msg> {
        let Some(state) = self.states.get_mut(&scope) else {
            return Task::none();
        };
        // 过期的探针结果(期间菜单动作已强制聚焦、或面板被隐藏)一律丢弃。
        if !state.requests.accepts(&token) {
            return Task::none();
        }
        if apply_addr_focus(state, focused) {
            operation::select_all(addr_field_id())
        } else {
            Task::none()
        }
    }

    /// 面板不可见 / 项目不是当前项目时,地址栏焦点不能留着(否则终端键盘转发会被一个看不见的输入框堵住)。
    pub fn reset_inactive_focus(&mut self, active: Option<BrowserScope>) {
        for (&scope, state) in &mut self.states {
            if Some(scope) != active {
                state.set_addr_focused(false);
                // 让还没送达的焦点查询作废。
                state.requests.begin(scope.project_id(), "host-addr-focus");
            }
        }
    }

    /// 强制把地址栏置为「正在编辑」(菜单动作要先聚焦,聚焦会把当前网址预填进草稿),
    /// 并作废在途的探针结果:否则一个在聚焦之前算出的 `false` 会把刚预填的草稿清掉。
    fn force_addr_focus(&mut self, scope: BrowserScope) {
        if let Some(state) = self.states.get_mut(&scope) {
            state.set_addr_focused(true);
            // 全选由菜单动作自己决定要不要做,不留给下一次聚焦。
            let _ = state.take_addr_select_all_pending();
            state.requests.begin(scope.project_id(), "host-addr-focus");
        }
    }

    /// 地址栏右键:在光标处弹原生菜单(macOS)。非 macOS 没有对应的 iced 浮层,保持空操作。
    fn open_addr_menu(&self, scope: BrowserScope) -> Task<Msg> {
        #[cfg(target_os = "macos")]
        {
            let Some(state) = self.states.get(&scope) else {
                return Task::none();
            };
            let at = crate::CURRENT_CURSOR.get();
            let items =
                super::browser_addr_menu::menu_items(scope, displayed_addr(state).is_empty());
            super::native_menu::show_task(self.native_window, items, (at.x, at.y), false)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = scope;
            Task::none()
        }
    }

    /// 执行菜单动作。整框语义:剪切 / 复制作用于整个显示文本,粘贴追加(没聚焦时替换),全选精确。
    pub fn addr_edit(
        &mut self,
        scope: BrowserScope,
        edit: AddrEdit,
        project: Option<&ProjectInfo>,
    ) -> Task<Msg> {
        let Some(state) = self.states.get(&scope) else {
            return Task::none();
        };
        let displayed = displayed_addr(state);
        let was_focused = state.addr_focused();
        let field = addr_field_id;
        match edit {
            AddrEdit::Copy => iced::clipboard::write(displayed),
            AddrEdit::Cut => {
                self.force_addr_focus(scope);
                let cleared = self.update(scope, Message::AddrInput(String::new()), project);
                Task::batch([
                    iced::clipboard::write(displayed),
                    cleared,
                    operation::focus(field()),
                ])
            }
            AddrEdit::SelectAll => {
                self.force_addr_focus(scope);
                Task::batch([operation::focus(field()), operation::select_all(field())])
            }
            AddrEdit::Paste => iced::clipboard::read()
                .map(move |text| Msg::BrowserAddrEdit(scope, AddrEdit::Pasted(text))),
            AddrEdit::Pasted(None) => Task::none(),
            AddrEdit::Pasted(Some(text)) => {
                self.force_addr_focus(scope);
                let next = pasted_addr(&displayed, &text, !was_focused);
                let updated = self.update(scope, Message::AddrInput(next), project);
                Task::batch([
                    updated,
                    operation::focus(field()),
                    operation::move_cursor_to_end(field()),
                ])
            }
        }
    }

    pub fn view<'a>(
        &'a self,
        scope: BrowserScope,
        project: Option<&ProjectInfo>,
        area: &BodyArea,
    ) -> Element<'a, Msg> {
        let empty = || {
            container(iced::widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        };
        // 项目范围没有项目信息(尚未读回注册表):和原来一样画空。
        if scope.project_id().is_some() && project.is_none() {
            return empty();
        }
        let Some(state) = self.states.get(&scope) else {
            return empty();
        };
        // 与原生网页摆位(`webview_rect`)算同一个宽度:内容宽扣内边距与分隔线。
        let padding = self.display_padding();
        let pair_w =
            (area.rect.w - padding.left - padding.right - browser_native::DIVIDER_WIDTH).max(0.);
        let page: Element<'a, Msg> = dozer_panel_browser::view(
            &self.display,
            state,
            scope.project_id(),
            browser_native::sidebar_width(pair_w, BOOKMARKS_WIDTH),
            Length::Fill,
            Border::default(),
            SIDEBAR_MIRRORED,
        )
        .map(move |message| Msg::Browser(scope, message));
        let page = match self.page_error_text(scope) {
            Some(text) => self.with_error_page(page, text, area),
            None => page,
        };
        match self.notice.view(Msg::BrowserNoticeDismiss) {
            Some(notice) => column![
                container(notice)
                    .width(Length::Fill)
                    .height(Length::Fixed(self.notice_height())),
                page
            ]
            .into(),
            None => page,
        }
    }
}

impl BrowserPanel {
    /// 错误页:盖在网页区域上(页签栏与地址栏照常露在上面,可以点刷新、前进后退、换地址)。
    /// 位置与原生网页的矩形一致:顶边是 `chrome_top_px`,左右下用面板的内边距。
    fn with_error_page<'a>(
        &self,
        page: Element<'a, Msg>,
        text: &'a str,
        _area: &BodyArea,
    ) -> Element<'a, Msg> {
        use iced::widget::{Space, button, stack, text as label};
        let tokens = byteui::theme::color::current();
        let padding = self.display_padding();
        let body = column![
            label("无法打开页面")
                .size(byteui::theme::font::subtitle())
                .color(tokens.red),
            label(text)
                .size(byteui::theme::font::caption())
                .color(tokens.dim),
            label("可以点上方的刷新重试,或输入别的网址。")
                .size(byteui::theme::font::caption())
                .color(tokens.dim),
            Space::new().height(Length::Fixed(8.)),
            button(label("关闭").size(byteui::theme::font::caption()))
                .padding([6, 14])
                .on_press(Msg::BrowserPageErrorDismiss),
        ]
        .spacing(8)
        .align_x(iced::Alignment::Center);
        let overlay = container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(move |_| container::Style {
                background: Some(tokens.bg.into()),
                ..container::Style::default()
            });
        let placed = container(overlay)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding {
                top: chrome_top_px() + self.notice_height(),
                ..padding
            });
        stack![page, placed].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dozer_model::{BookmarkInfo, BookmarkScope};
    use dozer_panel_browser::BrowserDisplay;
    use dozer_services::{BoxFuture, ServiceError};
    use std::cell::Cell;

    struct NoBookmarks;
    impl BookmarkService for NoBookmarks {
        fn list_browser_domains(
            &self,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Vec<String>, dozer_services::ServiceError>>
                    + Send,
            >,
        > {
            Box::pin(async { Ok(vec![]) })
        }
        fn list_browser_history(
            &self,
            _: i64,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Vec<String>, dozer_services::ServiceError>>
                    + Send,
            >,
        > {
            Box::pin(async { Ok(vec![]) })
        }
        fn record_browser_visit(
            &self,
            _: i64,
            _: String,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(), dozer_services::ServiceError>> + Send>,
        > {
            Box::pin(async { Ok(()) })
        }

        fn list_bookmarks(
            &self,
            _: Option<i64>,
        ) -> BoxFuture<'_, Result<Vec<BookmarkInfo>, ServiceError>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn add_bookmark(
            &self,
            _: BookmarkScope,
            _: Option<i64>,
            _: String,
            _: String,
        ) -> BoxFuture<'_, Result<(), ServiceError>> {
            Box::pin(async { Ok(()) })
        }
        fn remove_bookmark(&self, _: i64) -> BoxFuture<'_, Result<(), ServiceError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn project(id: i64) -> ProjectInfo {
        ProjectInfo {
            id,
            path: format!("/tmp/project-{id}"),
            name: format!("project {id}"),
            last_active_ms: 0,
            created_ms: 0,
            updated_ms: 0,
        }
    }

    fn panel() -> BrowserPanel {
        let mut panel = BrowserPanel::new(Arc::new(NoBookmarks));
        panel.attach_handle(tokio::runtime::Handle::current());
        panel
    }

    fn scope(id: i64) -> BrowserScope {
        BrowserScope::Project(id)
    }

    /// 地址栏焦点只在变化时写入库状态;获得焦点那一次请求一次全选,之后(即使探针还在报 true)不再请求。
    #[test]
    fn addr_focus_bridge_sets_state_once_per_change() {
        let mut state = State::default();
        assert!(!apply_addr_focus(&mut state, false), "没变化:什么都不做");
        assert!(!state.addr_focused());
        assert!(apply_addr_focus(&mut state, true), "获得焦点:请求全选");
        assert!(state.addr_focused());
        assert!(!apply_addr_focus(&mut state, true), "仍聚焦:不再变化");
        assert!(!apply_addr_focus(&mut state, false), "失焦不全选");
        assert!(!state.addr_focused());
        assert!(apply_addr_focus(&mut state, true), "再次聚焦又全选一次");
    }

    #[test]
    fn select_all_runs_once_after_focus_gain_and_not_again() {
        let mut state = State::default();
        assert!(apply_addr_focus(&mut state, true));
        // 全选标志已被消费:库里不再有待办的全选。
        assert!(!state.take_addr_select_all_pending());
        for _ in 0..3 {
            assert!(!apply_addr_focus(&mut state, true));
        }
    }

    /// 在途探针结果在菜单强制聚焦之后到达:必须被丢弃,不能把刚预填的草稿清掉。
    #[tokio::test]
    async fn a_probe_result_from_before_a_forced_focus_is_dropped() {
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        let stale = panel.states[&scope(1)]
            .requests
            .begin(Some(1), "host-addr-focus");
        panel.force_addr_focus(scope(1));
        assert!(panel.states[&scope(1)].addr_focused());
        let _ = panel.on_addr_focused(scope(1), stale, false);
        assert!(
            panel.states[&scope(1)].addr_focused(),
            "过期的 false 不得清掉强制聚焦"
        );
    }

    #[tokio::test]
    async fn the_address_bar_shows_the_url_until_focused_then_the_draft() {
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        let _ = panel.update(
            scope(1),
            Message::OpenUrl("https://a.com/".into()),
            Some(&p),
        );
        assert_eq!(displayed_addr(&panel.states[&scope(1)]), "https://a.com/");
        panel.force_addr_focus(scope(1));
        assert_eq!(displayed_addr(&panel.states[&scope(1)]), "https://a.com/");
        let _ = panel.update(scope(1), Message::AddrInput("https://b".into()), Some(&p));
        assert_eq!(displayed_addr(&panel.states[&scope(1)]), "https://b");
    }

    #[tokio::test]
    async fn navigation_buttons_are_queued_for_the_native_layer_and_not_applied() {
        let mut panel = panel();
        let (a, b) = (project(1), project(2));
        panel.ensure_state(&a);
        panel.ensure_state(&b);
        let _ = panel.update(scope(1), Message::Nav(NavAction::Back), Some(&a));
        let _ = panel.update(scope(2), Message::Nav(NavAction::Refresh), Some(&b));
        // 项目没建状态:不排队。
        let _ = panel.update(
            scope(3),
            Message::Nav(NavAction::Forward),
            Some(&project(3)),
        );
        assert_eq!(
            panel.take_nav(),
            vec![(scope(1), NavAction::Back), (scope(2), NavAction::Refresh)]
        );
        assert!(panel.take_nav().is_empty(), "取走即清空");
    }

    #[tokio::test]
    async fn closing_a_project_drops_its_state_and_queued_navigation() {
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        let _ = panel.update(scope(1), Message::Nav(NavAction::Back), Some(&p));
        panel.close_project(1);
        assert!(panel.state(scope(1)).is_none());
        assert!(panel.take_nav().is_empty());
    }

    #[tokio::test]
    async fn the_home_scope_keeps_its_own_state_and_survives_project_close() {
        let mut panel = panel();
        let _ = panel.activate(&project(1));
        let _ = panel.activate_home();
        assert!(panel.state(BrowserScope::Home).is_some());
        panel.close_project(1);
        assert!(panel.state(BrowserScope::Project(1)).is_none());
        assert!(
            panel.state(BrowserScope::Home).is_some(),
            "关项目不能动首页浏览器"
        );
    }

    #[tokio::test]
    async fn activating_home_twice_keeps_the_same_state() {
        let mut panel = panel();
        let _ = panel.activate_home();
        let before = panel.state(BrowserScope::Home).unwrap().tab_count();
        let _ = panel.activate_home();
        assert_eq!(panel.state(BrowserScope::Home).unwrap().tab_count(), before);
    }

    #[tokio::test]
    async fn a_message_for_a_project_that_is_not_open_is_ignored() {
        let mut panel = panel();
        let (open, closing) = (project(1), project(2));
        panel.ensure_state(&open);
        panel.ensure_state(&closing);
        // 项目 2 有状态但已经不是打开的项目(正在关闭):信封带着别的项目 / 没有项目,都不得改它。
        let _ = panel.update(
            scope(2),
            Message::OpenUrl("https://x.com/".into()),
            Some(&open),
        );
        let _ = panel.update(scope(2), Message::OpenUrl("https://y.com/".into()), None);
        assert_eq!(panel.states[&scope(2)].tab_count(), 1);
        assert_eq!(displayed_addr(&panel.states[&scope(2)]), "about:blank");
        assert_eq!(displayed_addr(&panel.states[&scope(1)]), "about:blank");
        // 同一条消息发给真正打开的项目 2 才生效。
        let _ = panel.update(
            scope(2),
            Message::OpenUrl("https://z.com/".into()),
            Some(&closing),
        );
        assert_eq!(panel.states[&scope(2)].tab_count(), 2);
    }

    fn inputs(scope: Option<BrowserScope>, content: Option<Rect>) -> NativeInputs {
        NativeInputs {
            shell: None,
            panel: crate::shell::browser_id(),
            metrics: bytehost_chrome::metrics_from_theme(),
            corner_radius: 0.,
            scope,
            content,
            window_active: true,
            overlay_open: false,
        }
    }

    fn content() -> Rect {
        Rect {
            x: 100.,
            y: 50.,
            w: 500.,
            h: 600.,
        }
    }

    #[tokio::test]
    async fn the_native_geometry_follows_the_notice_and_the_open_sidebar() {
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        let plain = panel.desired(&inputs(Some(scope(1)), Some(content())));
        assert!(plain.shown);
        panel.notice.push_quiet("页面没有响应");
        let with_notice = panel.desired(&inputs(Some(scope(1)), Some(content())));
        assert_eq!(
            with_notice.rect.y,
            plain.rect.y + f64::from(panel.notice_height())
        );
        assert!(panel.notice_height() > 0.);
        panel.dismiss_notice();
        let _ = panel.update(scope(1), Message::BookmarksToggle, Some(&p));
        let with_sidebar = panel.desired(&inputs(Some(scope(1)), Some(content())));
        assert!(with_sidebar.rect.width < plain.rect.width);
        assert_eq!(with_sidebar.rect.x, plain.rect.x, "侧栏在网页后面");
    }

    #[tokio::test]
    async fn nothing_is_shown_without_content_a_project_state_or_an_active_window() {
        let mut panel = panel();
        let p = project(1);
        // 项目没建状态:不建池。
        assert_eq!(
            panel
                .desired(&inputs(Some(scope(1)), Some(content())))
                .scope,
            None
        );
        panel.ensure_state(&p);
        // 面板没被选中(没有内容矩形):停放。
        let parked = panel.desired(&inputs(Some(scope(1)), None));
        assert_eq!(parked.scope, Some(scope(1)));
        assert!(!parked.shown);
        assert!(parked.rect.width <= 1. && parked.rect.height <= 1.);
        // 窗口最小化 / 关闭中。
        let mut minimized = inputs(Some(scope(1)), Some(content()));
        minimized.window_active = false;
        assert!(!panel.desired(&minimized).shown);
        // 没有当前项目:销毁。
        assert_eq!(panel.desired(&inputs(None, Some(content()))).scope, None);
    }

    #[tokio::test]
    async fn the_page_list_mirrors_the_librarys_tabs_with_only_the_active_one_visible() {
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        let _ = panel.update(
            scope(1),
            Message::OpenUrl("https://a.com/".into()),
            Some(&p),
        );
        let d = panel.desired(&inputs(Some(scope(1)), Some(content())));
        assert_eq!(d.tabs.len(), 2);
        assert_eq!(d.tabs.iter().filter(|t| t.visible).count(), 1);
        assert!(d.tabs.last().unwrap().visible, "新开的页签是激活的");
        assert_eq!(d.tabs.last().unwrap().url, "https://a.com/");
    }

    #[tokio::test]
    async fn queued_navigation_only_reaches_the_shown_projects_active_tab() {
        let mut panel = panel();
        let (a, b) = (project(1), project(2));
        panel.ensure_state(&a);
        panel.ensure_state(&b);
        let _ = panel.update(scope(1), Message::Nav(NavAction::Back), Some(&a));
        let _ = panel.update(scope(2), Message::Nav(NavAction::Refresh), Some(&b));
        let active = panel.states[&scope(1)].active_webview_id().unwrap();
        assert_eq!(
            panel.nav_targets(Some(scope(1))),
            vec![(active, NavAction::Back)]
        );
        // 项目 2 的刷新随这一轮被丢弃,不会等到它被显示时再突然执行。
        let _ = panel.update(scope(2), Message::Nav(NavAction::Forward), Some(&b));
        assert!(panel.nav_targets(None).is_empty());
        assert!(panel.take_nav().is_empty());
    }

    #[tokio::test]
    async fn native_events_route_to_the_project_that_owns_the_generation() {
        use bytehost_desktop::web_child::WebEvent;
        let mut panel = panel();
        let (a, b) = (project(1), project(2));
        panel.ensure_state(&a);
        panel.ensure_state(&b);
        // 当前显示项目 2:迟到的项目 1 事件(旧一代)不得改任何状态。
        let _ = panel
            .native
            .prepare(&panel.desired(&inputs(Some(scope(1)), Some(content()))));
        let old = panel.native.generation_for_tests();
        let _ = panel
            .native
            .prepare(&panel.desired(&inputs(Some(scope(2)), Some(content()))));
        let tab = panel.states[&scope(2)].active_webview_id().unwrap();
        let lookup = |pid| (pid == 2).then(|| project(2));
        let _ = panel.update_native(
            browser_native::Event::Web(WebEvent::PageLoaded {
                generation: old,
                id: tab,
                url: "https://stale.com/".into(),
            }),
            lookup,
        );
        assert_eq!(displayed_addr(&panel.states[&scope(2)]), "about:blank");
        let now = panel.native.generation_for_tests();
        let _ = panel.update_native(
            browser_native::Event::Web(WebEvent::PageLoaded {
                generation: now,
                id: tab,
                url: "https://fresh.com/".into(),
            }),
            lookup,
        );
        assert_eq!(
            displayed_addr(&panel.states[&scope(2)]),
            "https://fresh.com/"
        );
        // 导航无响应:进提示条,不改页签。
        let _ = panel.update_native(
            browser_native::Event::Web(WebEvent::NavigationStalled {
                generation: now,
                id: tab,
                url: "https://slow.com/".into(),
            }),
            lookup,
        );
        // 打不开页面:进内容区的错误页(不是页签栏上方的提示条),不改页签。
        assert!(panel.notice.text().is_none());
        assert!(
            panel
                .page_error_text(scope(2))
                .unwrap()
                .contains("slow.com")
        );
        assert_eq!(
            displayed_addr(&panel.states[&scope(2)]),
            "https://fresh.com/"
        );
    }

    /// 错误页盖住网页区域:原生网页停放(同打开浮层),别的项目不受影响;换页签、导航、页面加载成功或手动关闭都会撤掉它。
    #[tokio::test]
    async fn a_page_error_parks_the_page_and_clears_on_navigation() {
        use bytehost_desktop::web_child::WebEvent;
        let mut panel = panel();
        let p = project(2);
        panel.ensure_state(&p);
        panel.ensure_state(&project(1));
        // 原生层要先"有活项目"才会翻译事件(同上一个测试)。
        let _ = panel
            .native
            .prepare(&panel.desired(&inputs(Some(scope(2)), Some(content()))));
        let lookup = |_| Some(project(2));
        let tab = panel.states[&scope(2)].active_webview_id().unwrap();
        let _ = panel.update_native(
            browser_native::Event::Web(WebEvent::NavigationStalled {
                generation: panel.native.generation_for_tests(),
                id: tab,
                url: "https://slow.com/".into(),
            }),
            lookup,
        );
        // 这一帧的期望状态里网页被停放。
        let shown = panel.desired(&inputs(Some(scope(2)), Some(content())));
        assert!(shown.overlay_open, "错误页盖住网页:停放");
        let other = panel.desired(&inputs(Some(scope(1)), Some(content())));
        assert!(!other.overlay_open, "别的项目的网页不受影响");
        // 每种会导航的消息都撤掉错误页。
        for message in [
            Message::OpenUrl("https://a.com/".into()),
            Message::Nav(NavAction::Refresh),
            Message::AddrSubmit,
            Message::SelectTab(0),
            Message::CloseTab(0),
            Message::AddrSuggestionAccept("https://b.com/".into()),
        ] {
            panel.page_error = Some((scope(2), "x".into()));
            let _ = panel.update(scope(2), message, Some(&p));
            assert!(panel.page_error_text(scope(2)).is_none());
        }
        // 页面加载成功也撤掉;手动关闭也撤掉。
        panel.page_error = Some((scope(2), "x".into()));
        let _ = panel.update_native(
            browser_native::Event::Web(WebEvent::PageLoaded {
                generation: panel.native.generation_for_tests(),
                id: tab,
                url: "https://ok.com/".into(),
            }),
            lookup,
        );
        assert!(panel.page_error_text(scope(2)).is_none());
        panel.page_error = Some((scope(2), "x".into()));
        panel.dismiss_page_error();
        assert!(panel.page_error_text(scope(2)).is_none());
        // 与项目无关的消息(悬停等)不撤。
        panel.page_error = Some((scope(2), "x".into()));
        let _ = panel.update(scope(2), Message::BookmarksToggle, Some(&p));
        assert!(panel.page_error_text(scope(2)).is_some());
    }

    /// 错误页真的画在内容区里,带文案和「关闭」;点「关闭」发出关闭消息;没有错误时不出现。
    #[tokio::test]
    async fn the_page_error_is_drawn_in_the_content_area_with_a_close_button() {
        use crate::adapters::scale_widget_checks::{area, click, layout};
        let mut panel = panel();
        let p = project(2);
        panel.ensure_state(&p);
        let width = 800.;
        let texts = |panel: &BrowserPanel| {
            let mut view = panel.view(scope(2), Some(&p), &area(width, false));
            layout(&mut view, width).2.0.into_iter().collect::<Vec<_>>()
        };
        assert!(
            !texts(&panel)
                .iter()
                .any(|(t, _)| t.contains("无法打开页面")),
            "没有错误时不画错误页"
        );
        panel.page_error = Some((scope(2), "页面没有响应,无法打开:https://slow.com/".into()));
        let drawn = texts(&panel);
        let find = |needle: &str| drawn.iter().find(|(t, _)| t.contains(needle));
        assert!(find("无法打开页面").is_some());
        assert!(find("slow.com").is_some(), "错误原因在内容区里");
        let (_, close) = find("关闭").expect("有关闭按钮");
        let chrome = f32::from(chrome_top_px() as u16);
        assert!(close.y > chrome, "错误页在页签栏与地址栏下面,不遮住它们");
        let mut view = panel.view(scope(2), Some(&p), &area(width, false));
        let messages = click(
            &mut view,
            iced::Point::new(close.x + close.width / 2., close.y + close.height / 2.),
            width,
        );
        assert!(
            messages
                .iter()
                .any(|m| matches!(m, Msg::BrowserPageErrorDismiss)),
            "点关闭发出关闭消息"
        );
    }

    /// 只有收藏夹侧栏展开时才会向宿主要分隔条。
    #[tokio::test]
    async fn bookmarks_divider_only_built_when_open() {
        struct Counting(Cell<usize>);
        impl BrowserDisplay for Counting {
            fn region(&self) -> dozer_panel_browser::BrowserRegion {
                DiggerBrowserDisplay.region()
            }
            fn locale(&self) -> &str {
                "zh-CN"
            }
            fn line_height_factor(&self) -> f32 {
                1.2
            }
            fn tab_divider<'a, M: 'a>(&self) -> Element<'a, M, iced::Theme, iced::Renderer> {
                DiggerBrowserDisplay.tab_divider()
            }
            fn bookmarks_divider<'a, M: Clone + 'a>(
                &self,
                on_drag: M,
            ) -> Element<'a, M, iced::Theme, iced::Renderer> {
                self.0.set(self.0.get() + 1);
                DiggerBrowserDisplay.bookmarks_divider(on_drag)
            }
        }
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        let display = Counting(Cell::new(0));
        let build = |panel: &BrowserPanel| {
            let _ = dozer_panel_browser::view(
                &display,
                &panel.states[&scope(1)],
                Some(1),
                BOOKMARKS_WIDTH,
                Length::Fill,
                Border::default(),
                false,
            );
        };
        build(&panel);
        assert_eq!(display.0.get(), 0, "侧栏关着:不要分隔条");
        let _ = panel.update(scope(1), Message::BookmarksToggle, Some(&p));
        build(&panel);
        assert_eq!(display.0.get(), 1, "侧栏展开:恰好一条");
    }

    /// 查找条打开时网页整体下移同样的高度(查找行 + 留白 + gap),关掉就回到原位。
    #[tokio::test]
    async fn the_native_geometry_makes_room_for_the_find_bar() {
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        let closed = panel.desired(&inputs(Some(scope(1)), Some(content())));
        let _ = panel.update(scope(1), Message::FindOpen, Some(&p));
        let open = panel.desired(&inputs(Some(scope(1)), Some(content())));
        let extra = f64::from(dozer_panel_browser::find_bar_extra_px(panel.display_gap()));
        assert!(extra > 0.);
        assert_eq!(open.rect.y, closed.rect.y + extra);
        assert_eq!(open.rect.height, closed.rect.height - extra);
        assert_eq!(open.rect.x, closed.rect.x);
        assert_eq!(open.rect.width, closed.rect.width);
        let _ = panel.update(scope(1), Message::FindClose, Some(&p));
        assert_eq!(
            panel.desired(&inputs(Some(scope(1)), Some(content()))).rect,
            closed.rect
        );
    }

    /// 查找请求只对"现在显示的项目"的激活页签执行;别的项目的请求留在它自己的发件箱里,不丢也不串。
    #[tokio::test]
    async fn find_requests_reach_only_the_shown_projects_active_tab() {
        let mut panel = panel();
        let (a, b) = (project(1), project(2));
        panel.ensure_state(&a);
        panel.ensure_state(&b);
        for (pid, p) in [(1, &a), (2, &b)] {
            let _ = panel.update(scope(pid), Message::FindOpen, Some(p));
            let _ = panel.update(scope(pid), Message::FindInput(format!("q{pid}")), Some(p));
        }
        let active = panel.states[&scope(1)].active_webview_id().unwrap();
        let got = panel.find_targets(Some(scope(1)));
        assert_eq!(
            got,
            vec![(
                active,
                FindRequest::Search {
                    query: "q1".into(),
                    backwards: false
                }
            )]
        );
        assert!(panel.find_targets(Some(scope(1))).is_empty(), "取走即清空");
        assert!(
            !panel
                .states
                .get_mut(&scope(2))
                .unwrap()
                .take_find_requests()
                .is_empty(),
            "项目 2 的请求还在它自己的发件箱里"
        );
        assert!(panel.find_targets(None).is_empty());
    }

    /// 打开查找条要请输入框拿焦点;`sync_native` 取走这个一次性标志(变成一个 Task)。
    #[tokio::test]
    async fn opening_the_bar_hands_the_focus_request_to_the_next_sync_exactly_once() {
        let mut panel = panel();
        let p = project(1);
        panel.ensure_state(&p);
        panel.open_find(scope(1));
        assert!(panel.states[&scope(1)].find_open());
        let window = iced::window::Id::unique();
        let _ = panel.sync_native(window, inputs(Some(scope(1)), Some(content())));
        assert!(
            !panel
                .states
                .get_mut(&scope(1))
                .unwrap()
                .take_find_focus_pending(),
            "sync_native 已经取走了焦点请求"
        );
        // 再同步一次:没有新的请求,不会重复聚焦。
        let _ = panel.sync_native(window, inputs(Some(scope(1)), Some(content())));
        assert!(
            !panel
                .states
                .get_mut(&scope(1))
                .unwrap()
                .take_find_focus_pending()
        );
    }

    /// ⌘F 的回调只往通道里送信号(AppKit 里拿不到 `&mut` 面板);信号能被收到。
    #[tokio::test]
    async fn the_find_shortcut_signal_reaches_the_receiver() {
        let mut panel = panel();
        let mut rx = panel.take_find_shortcut_receiver().expect("receiver");
        assert!(panel.take_find_shortcut_receiver().is_none(), "只能取一次");
        panel.find_shortcut_sender().send(()).unwrap();
        assert_eq!(rx.recv().await, Some(()));
    }
}
