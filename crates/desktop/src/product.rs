//! Digger 产品壳:在共享 bytehost 宿主上启动的产品组合根。
//!
//! 窗口结构(顶栏 / 左右图标栏 / 左右面板区 / 分隔线 / 放大态 / 布局持久化)来自共享骨架 `bytehost-chrome`,与 Dozer 的
//! 窗口结构同源;本文件只做产品侧的事:注册面板、实现 `ShellHost`、把骨架消息接到各面板的切入动作和原生 webview 的
//! 同步上。拥有自己的数据根、主题、布局落盘与退出,**不复制** Dozer 的 `App`/`Workspace`。
//!
//! 范围(S1):以**无 Project** 状态启动;顶栏的项目页签行保留结构、内容留空,"＋"置灰;**不伪造**任何写入能力。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use bytehost_chrome::persist::SCHEMA_VERSION;
use bytehost_chrome::{
    BodyArea, Divider, El, Loaded, PairRects, PanelMeta, PanelRules, Rect, ShellHost, ShellModel,
    ShellMsg, Side, TopBarSlots, metrics_from_theme, pair_view,
};
use bytehost_core::registry::PanelCatalog;
use bytehost_core::{LogicalRect, PanelId, PanelMeta as CatalogEntry};
use bytehost_desktop::{HostMessage, Product, route_lifecycle};
use byteui::interaction::icons::{self, IconKind};
use byteui::theme::{color, font, icon_size};
use dozer_panel_preview::ViewerPanel;

use iced::widget::{button, column, container, row, text};
use iced::{Element, Length, Size, Subscription, Task, window};
use iced_widget::core::Border;

use crate::{paths, shell};

mod agent;
mod boot;
mod home;
mod home_view;
mod modal_window;
mod panels;
mod preview;
mod routing;
mod settings;
mod subscriptions;
mod windowing;
mod zoom;

pub use agent::agent_key_message;
pub use boot::{boot, default_window_size_for_boot};
pub use subscriptions::subscription;

use agent::*;
use home::*;
use panels::*;
use preview::*;
pub(crate) use routing::*;
use windowing::*;

/// 产品消息。**不进入**宿主 enum(宿主只认 `HostMessage<M>`)。
#[derive(Clone)]
pub enum Msg {
    WindowReady(window::Id, Size),
    /// Iced has no minimized event. Query the owning OS window, never infer it from focus.
    WindowStateRefresh(window::Id),
    WindowAnimationFocus(window::Id, bool),
    SettingsButtonHover(bool),
    /// 鼠标进入 / 离开顶栏 home 图标 + 标题:顶栏是原生拖窗区,可交互控件悬停时要放行按下。
    HomeButtonHover(bool),
    WindowStateSample {
        id: window::Id,
        request: u64,
        minimized: Option<bool>,
        size: Option<Size>,
    },
    /// 窗口骨架的消息(点图标、拖分隔线、窗口缩放……),由 `bytehost-chrome` 的 `ShellModel` 处理。
    Shell(ShellMsg),
    /// 首页骨架的消息(只有点图标 / 悬停 / 尺寸;`home_lift` 已过滤掉其余)。
    HomeShell(ShellMsg),
    /// 点顶栏 home 图标 + 标题:进入首页。
    GoHome,
    /// 首页自己的交互(搜索 / 分页 / 打开项目卡片)。
    Home(home::HomeMsg),
    /// Rail hover produced by the UI (programmatic shell moves remain explicit).
    RailDragHover {
        side: Side,
        index: usize,
    },
    /// Agent 面板壳(守护进程可用性)的消息。
    AgentShell(crate::adapters::agent::AgentShellMsg),
    /// Agent 面板的库消息,带项目 id(S6d-2):路由只投给该项目的状态。
    Agent(i64, dozer_panel_agent::update::Message),
    /// 某项目在 `diggerd` 里的存活会话恢复完成(接收端不可 `Clone`,只取一次)。
    AgentRestored(i64, crate::adapters::agent::RestoredResult),
    /// 关闭 Agent 面板顶部的错误提示。
    AgentNoticeDismiss,
    /// 关闭 Agent 选择器浮层(点空白 / Esc),不创建会话。
    AgentPickerClose,
    /// 键盘事件(订阅只在 `Status::Ignored` 时产出;是否进终端由焦点决定)。
    AgentKey(iced::keyboard::Event),
    /// 任意鼠标按下(窗口坐标):决定终端是否获得焦点。
    AgentPointer(iced::Point),
    /// 拖入文件(S6d-2 Task 5):写 shell 转义后的路径到活动会话。
    AgentDrop(PathBuf),
    /// 剪贴板读取结果(⌘V)。`project_id` 是发起时的项目。
    AgentPaste(i64, String),
    /// 输入法预编辑文本(提交/清空由 Input 与焦点逻辑负责)。
    AgentPreedit(i64, Option<String>),
    /// 输入法提交的文本(走 `AgentPanel::commit_ime`,负责清预编辑)。
    AgentImeCommit(i64, String),
    /// 光标移动(窗口坐标):悬停命中与拖拽阈值。
    AgentCursor(iced::Point),
    /// 光标离开窗口:清悬停与拖拽。
    AgentCursorLeft,
    /// 预览页签条部件的悬停进入 / 离开(驱动悬停高亮、× 与 2 秒标题气泡)。
    PreviewHover(
        ViewerPanel,
        dozer_panel_preview::display::PreviewHover,
        bool,
    ),
    /// 光标移到第 `index` 个页签上(拖拽换位用,不经库的消息)。
    /// 鼠标松开:结束页签拖拽。
    AgentPointerRelease,
    /// 关闭溢出下拉(点空白)。
    AgentOverflowDismiss,
    /// Esc:关最上层覆盖层(确认框 → 选择器 → 溢出菜单)。
    AgentEscape,
    /// 「应用」面板的消息(Task 14)。
    Apps(crate::apps::Message),
    /// 「用量」面板的库消息(Task 20)。
    /// 本地交互(筛选、折叠悬停等),不经作用域身份检查。
    Usage(dozer_panel_usage::Message),
    /// 后台取数结果:带 scope / epoch,必须先通过作用域身份检查。
    UsageResult(crate::adapters::usage::UsageResult),
    NativeUsage(crate::adapters::usage_native::Event),
    /// 「待办」面板的库消息(S3b-1)。
    Todo(dozer_panel_todo::Message),
    /// 任务详情弹窗的后台取数结果(回合 / 执行状态),项目+nonce 校验后落地。
    TodoDetail(crate::adapters::todo_detail::TodoDetailResult),
    Conversations(i64, dozer_panel_conversations::Message),
    /// 群聊面板的消息(项目 id 在库 Message 内部)。
    GroupChat(dozer_panel_group_chat::Message),
    GroupChatNoticeDismiss,
    GroupChatTick,
    /// 聊天页加载失败后点「重试」。
    GroupChatRetry,
    /// 群聊原生页面的回传(IPC、构建结果、探针)。
    GroupChatNative(crate::adapters::group_chat_native::Event),
    ConversationsImport(i64, crate::adapters::conversations_import::ImportEvent),
    /// 会话搜索框右键菜单的动作(整框语义,见 `conversations_search_menu`)。
    ConversationsSearchEdit(i64, crate::adapters::conversations_search_menu::SearchEdit),
    ConversationsNoticeDismiss,
    ReviewNative(crate::adapters::review_native::Event),
    /// 待办原生 webview 的回传。
    NativeTodo(crate::adapters::todo_native::Event),
    /// 详情弹窗正文 webview 的回传。
    NativeTodoDetail(crate::adapters::todo_detail_native::Event),
    NativeMemory(crate::adapters::memory_web::Event),
    /// 待办面板可见时的 1 秒轮询。
    TodoPoll,
    /// 「文件」面板的库消息(共享 `dozer-panel-files` 库)。
    Files(dozer_panel_files::Message),
    /// 共享 GitRuntime 的事件(监听批次 / 已校验快照)。
    GitRuntime(dozer_git_runtime::RuntimeEvent),
    /// 非 Git 目录的旧式监听(只树刷新)。
    FilesFsChanged(crate::adapters::files::FsChange),
    /// runtime 异步订阅完成,返回当前项目的 token。
    GitSubscribed(i64, u64, dozer_git_runtime::SubscriptionToken),
    /// Files 后台目录读取结果。
    FilesTreeRefresh(i64, u64, u64, Vec<dozer_panel_files::fs::DirSnapshot>),
    /// 关掉「文件」面板的右键菜单 / 移动卡片 / 删除确认(点空白 / Esc)。
    FilesMenuDismiss,
    /// 「编辑器」面板的消息(ADR-013)。
    Markdown(crate::markdown::Message),
    EditWritingFile(i64, PathBuf),
    /// 项目页签与注册表(顶栏页签行)。
    Projects(crate::projects::Message),
    /// 每帧焦点探针:`view` 刚渲染完(库的 `text_input` 焦点态已写回),`id` 是渲染时聚焦的项目。
    ProjectFocusFrame(i64),
    ConversationSearchFocusFrame(i64),
    ConversationSearchFocused(i64, bytehost_core::request::RequestToken, bool),
    /// 浏览器面板的库消息(范围是发起时的范围,迟到的异步结果靠它丢弃)。
    Browser(
        crate::adapters::browser_scope::BrowserScope,
        dozer_panel_browser::Message,
    ),
    /// 地址栏右键菜单的动作(整框语义,见 `browser_addr_menu`)。
    BrowserAddrEdit(
        crate::adapters::browser_scope::BrowserScope,
        crate::adapters::browser_addr_menu::AddrEdit,
    ),
    /// 浏览器面板可见时的 16ms 探针:推进悬停动画并问地址栏是否持有真实焦点。
    BrowserFocusFrame(crate::adapters::browser_scope::BrowserScope),
    BrowserAddrFocused(
        crate::adapters::browser_scope::BrowserScope,
        bytehost_core::request::RequestToken,
        bool,
    ),
    /// 浏览器网页子视图池的回传(页面加载 / 标题 / 新窗口请求 / 导航无响应)。
    BrowserNative(crate::adapters::browser_native::Event),
    BrowserNoticeDismiss,
    /// 内容区的"无法打开页面"错误页:关闭。
    BrowserPageErrorDismiss,
    /// 应用主菜单里的「Find…」(⌘F)被触发(菜单项只在浏览器的 webview 有焦点时启用):打开当前项目的浏览器查找条。
    BrowserFindShortcut,
    BrowserZoomShortcut(bytehost_desktop::web_child::ZoomShortcut),
    /// 「项目」面板的库消息(共享 `dozer-panel-project` 库)。
    /// 库消息不带项目 id;路由到哪个项目见 `ProjectPanel::resolve_project`。
    Project(dozer_panel_project::Message),
    /// 预览面板的库消息(S5b-2 P4):`Files` / `Project` 各自一份状态。
    /// `project_id` 是**发起时**的项目(G-C2):迟到的 `SaveFinished` /
    /// `Profiled` / `WindowIndex` 靠它丢弃,不按此刻聚焦的项目再猜一次。
    /// `epoch` 是**发起时**的会话代次:A → B → A 之后 A 上一轮的迟到消息
    /// 项目 id 又对上了,靠代次整批丢掉(页签 id 会重新编号,不拦会误伤)。
    Preview(
        dozer_panel_preview::ViewerPanel,
        i64,
        u64,
        dozer_panel_preview::Message,
    ),
    /// 预览原生页面的回传(库已分类的 host IPC / 建页失败)。
    PreviewEvent(crate::adapters::preview_native::Event),
    /// Agent 下行预览命令的轮询结果(`diggerd` → GUI)。
    PreviewCommandsFetched(PreviewCommands),
    /// 一次「删除项目」后台结果:(项目 id, 是否已从注册表移除, 文件系统步骤的错误)。
    ProjectDeleteDone {
        project_id: i64,
        deregistered: bool,
        errors: Vec<String>,
    },
    /// 一次「选择文档链接文件/目录」的返回(库的 `Pick` 由宿主落地)。
    ProjectLinkPicked(dozer_panel_project::links::LinkTarget, Option<PathBuf>),
    /// 面板上按下鼠标:编辑框此刻若还在编辑态,就是失焦了(iced 不报焦点事件,
    /// 只能由"点别处"触发落盘)。
    ProjectPointerDown,
    /// 面板生命周期自检的推进(仅 `DIGGER_LIFECYCLE_SELFTEST` 设置时出现)。
    Lifecycle(crate::lifecycle_selftest::Phase),
    Tick,
    /// 左键按下 / 松开(全局事件):树内拖拽靠它收尾和自愈。
    LeftButton(bool),
    /// 修饰键变化(全局事件):树内单击的 Shift / Cmd 多选读它。
    Modifiers(iced::keyboard::Modifiers),
    /// Ctrl+加 / Ctrl+减 / Ctrl+1:整个界面缩放(见 `zoom`)。
    Zoom(zoom::ZoomAction),
    /// 双击顶栏空白处:缩放窗口(系统标题栏没了,这个手势要自己补)。
    ZoomToggle,
    ShutdownFinished(Result<(), String>),
    ForceExit,
    /// 系统关闭请求:带窗口 ID,主窗与设置窗走不同生命周期。
    CloseRequested(window::Id),
    /// 原生窗口已经销毁(iced 的 Closed 事件),用于确认实例真正释放。
    WindowClosed(window::Id),
    /// 设置窗口的键盘事件(Esc)。只有非主窗会收到。
    SettingsEscape(window::Id),
    /// 设置窗口的产品消息。
    Settings(crate::settings::Message),
    /// 模态对话框窗口:创建完成 / 绑定结果 / 第一帧已画 / 显示结果(带窗口 id,迟到的旧窗口结果会被丢弃)。
    ModalCreated(window::Id),
    ModalBound(window::Id, Result<(), String>),
    ModalFirstFrame(window::Id),
    ModalPresented(window::Id, Result<bool, String>),
    /// 模态窗口里的光标位置:弹窗的菜单(状态 / 分类)用它做锚点。
    /// 主窗口的 `last_cursor` 收不到次窗口事件,单独存一份(带窗口 id,过期窗口的位置会被丢弃)。
    ModalCursor(window::Id, iced::Point),
    /// 计划日期日历窗口:创建完成 / 绑定结果 / 第一帧已画 / 显示结果(同模态窗口一套流程)。
    CalendarCreated(window::Id),
    CalendarBound(window::Id, Result<(), String>),
    CalendarFirstFrame(window::Id),
    CalendarPresented(window::Id, Result<bool, String>),
    /// 日历内部的消息(切月 / 选日期)。
    TodoCalendar(crate::adapters::todo_date_picker::CalMsg),
    /// 点日历窗口空白处:关日历。
    TodoCalendarClose,
    Exit,
}

/// Digger 产品壳状态。刻意保持最小:不持有任何 Domain/持久化状态,只有 UI 交互态 + 布局 + 主题。
/// 轮询结果:项目 id + 该项目的待处理命令。
type PreviewCommands = (i64, Vec<dozer_model::PreviewCommand>);

pub struct ProductShell {
    pending_writing_transition: Option<(u64, Box<Msg>)>,
    writing_transition_seq: u64,
    writing_transition_permit: bool,
    window: Option<window::Id>,
    window_minimized: bool,
    animation_focused: bool,
    window_state_request: u64,
    /// 只有测试读它。
    #[cfg(test)]
    catalog: PanelCatalog,
    /// 窗口骨架状态(布局、选中、收起、放大、尺寸……)。
    shell: ShellModel,
    /// 首页是第二个固定骨架:只在启动时建一次,布局不落盘。
    home_shell: ShellModel,
    /// 当前显示哪一页(工作区 / 首页);不落盘。
    page: Page,
    /// 首页导航态(左栏视图、搜索词、分页);每次进入首页重置。
    #[allow(dead_code)] // Task 3 起有字段,占位结构先留着。
    home: HomeState,
    shell_path: PathBuf,
    /// 非 `None` 表示全局 `shell.json` 是**不支持的高版本**写的:内存默认布局仅用于显示,**禁止回写**该文件。
    /// 只在启动读全局文件时设定,换项目不会清掉它。
    shell_save_blocked: Option<String>,
    /// 同上,针对**当前项目**自己的布局文件;换项目时重新判定。
    project_shell_blocked: Option<String>,
    /// 「应用」面板的组合根(状态机 + 执行器 + 内嵌应用服务)。
    apps: crate::apps::AppsState,
    /// 设置窗口(共享导航状态 + 主题偏好显示状态)。
    settings: crate::settings::State,
    /// 模态对话框的独立窗口(见 `modal_window`)。
    modal: modal_window::ModalWindow,
    /// 任务详情弹窗的计划日期日历窗口(挂在弹窗窗口上,见 `modal_window`)。
    calendar: modal_window::CalendarWindow,
    settings_button_hovered: bool,
    home_button_hovered: bool,
    /// 「用量」面板适配(共享 `dozer-panel-usage` 库 + 注入的真实用量服务)。
    usage: crate::adapters::usage::UsagePanel,
    /// 「待办」面板适配(S3b-1):按项目状态 + `diggerd` 的 TodoService。
    todo: crate::adapters::todo::TodoPanel,
    memory_web: crate::adapters::memory_web::Native,
    conversations: crate::adapters::conversations::ConversationsPanel,
    browser: crate::adapters::browser::BrowserPanel,
    group_chat: crate::adapters::group_chat::GroupChatPanel,
    /// 「编辑器」面板:自包含的第一方面板(文本与协议在 `digger-editor`,这里只有宿主适配)。
    markdown: crate::markdown::MarkdownPanel,
    /// 编辑器 / 生命周期 / 用量自检都是内存夹具:它们没有项目,而首页会把工作区的原生 webview
    /// 停放起来(隐藏的 webview 不跑动画帧,读到的显示状态也不真实)。这类会话不自动进首页。
    writing_fixture: bool,
    /// 项目注册表与已开页签(Project 是 host 层共享业务,ADR-014)。
    projects: crate::projects::ProjectsState,
    /// 「项目」面板适配(共享 `dozer-panel-project` 库 + 注入的项目/记忆服务)。
    project: crate::adapters::project::ProjectPanel,
    /// 「文件」面板适配(共享 `dozer-panel-files` 库;四项能力 Digger 一期全关)。
    files: crate::adapters::files::FilesPanel,
    /// 进程内共享 GitRuntime 与当前项目订阅。
    git_runtime: Option<dozer_git_runtime::GitRuntime>,
    git_token: Option<dozer_git_runtime::SubscriptionToken>,
    git_project: Option<i64>,
    git_request: u64,
    git_tx: tokio::sync::mpsc::UnboundedSender<Msg>,
    git_rx: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<Msg>>>,
    agent: crate::adapters::agent::AgentPanel,
    /// 终端字体与尺寸(S6d-1 `fonts::terminal_style`):壳持有,Agent 展示适配与
    /// 网格换算都借它,免得每帧泄漏一份。
    term_style: dozer_panel_term::style::TermStyle,
    /// 预览状态层(S5b-2 P4):Files / Project 两个面板各一份库状态 + 原生宿主。
    /// 在 `boot` 里装上;纯逻辑测试可以不要(没有预览就没有页签可开)。
    preview: Option<crate::adapters::preview::PreviewHub>,
    /// S6e-3a:预览上下文推送 + 命令轮询的 UDS 桥(在 `boot` 里装上)。
    preview_bridge: Option<crate::adapters::preview_bridge::PreviewBridge>,
    /// 轮询器读的当前项目 id(≤0 跳过);项目切换时写入。
    preview_project: Arc<AtomicI64>,
    /// 轮询器只启动一次。
    preview_poller_started: Arc<AtomicBool>,
    /// 轮询结果回投通道(只能取一次,`boot` 接成 iced 流)。
    preview_cmds_tx: tokio::sync::mpsc::UnboundedSender<PreviewCommands>,
    preview_cmds_rx:
        std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<PreviewCommands>>>,
    /// N1b:两个预览面板(Files / Project)各一份展示上下文,`view(&self)` 每帧
    /// 原地更新。库的 `view::pane` 要求它活到返回的 `Element` 一样久;以前每帧
    /// `Box::leak` 一份新的(60fps 下无界增长),现在由壳持有,地址稳定。
    preview_displays:
        [std::cell::Cell<crate::adapters::preview_display::PreviewDisplay<'static>>; 2],
    /// 「删除项目」结果回流:库的后台任务在线程池里跑,结果经这里转成产品消息。
    delete_tx: tokio::sync::mpsc::UnboundedSender<Msg>,
    /// 上面那条通道的接收端,`boot` 里取一次接成 iced 流(`None` = 已取走)。
    delete_rx: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<Msg>>>,
    /// 生命周期自检的驱动(只在环境变量设置时有)。
    lifecycle: Option<crate::lifecycle_selftest::Driver>,
    /// [应用, 用量] 面板上一次是否可见:变为可见时触发各自的切入动作;应用面板变为不可见时关掉正在显示的应用。
    /// 与 [`shell::all_panels`] 同序。
    visible_before: Vec<bool>,
    /// 产品未接业务服务时的启动说明,显示在信息面板。
    boot_note: String,
    closing: bool,
    /// 左键此刻是否物理按住(`Msg::LeftButton` 维护)。
    left_down: bool,
    /// 当前修饰键(`Msg::Modifiers` 维护)。
    modifiers: iced::keyboard::Modifiers,
    /// 最近一次光标位置(`ShellMsg::CursorMoved`):鼠标事件本身不带坐标,
    /// 终端焦点判断用它。
    last_cursor: iced::Point,
    /// 模态窗口里最近一次光标位置(窗口 id + 坐标),菜单锚点用;见 `Msg::ModalCursor`。
    modal_cursor: Option<(window::Id, iced::Point)>,
    /// Agent 终端页签栏(byteui `TabBar`)正在拖(库经 `AgentHostEvent::TabDragging` 报来)。
    /// 预览与浏览器的拖拽标志在各自适配器里,合起来见 [`ProductShell::tab_bar_dragging`]。
    agent_tab_dragging: bool,
    /// 页签栏拖拽代次:在别处(原生网页上)收到松手时递增,页签栏据此结束拖拽。
    tab_drag_epoch: u64,
    /// 预览页签条里此刻被悬停的部件与进入时刻(Files 与 Project 两个面板共用一份)。
    preview_hover: crate::adapters::hover::HoverTracker<(
        ViewerPanel,
        dozer_panel_preview::display::PreviewHover,
    )>,
    shutdown_started: bool,
    shutdown_error: Option<String>,
    /// Backends can finish before the window has handled every acknowledgement.
    shutdown_result: Option<Result<(), String>>,
    /// 测试用:记录收到的生命周期回调,验证 Surface 事件恰好路由一次(复盘发现 6)。
    #[cfg(test)]
    surface_callbacks: Vec<bytehost_desktop::SurfaceSlot>,
}

impl ProductShell {
    /// 构造:注册产品面板目录、读布局(缺省用默认布局),不打开任何 Project。
    pub fn new() -> Self {
        Self::with_shell_path(paths::shell_path())
    }

    pub(crate) fn with_shell_path(shell_path: PathBuf) -> Self {
        let mut catalog = PanelCatalog::new();
        for (id, title) in [
            (shell::usage_id(), "用量"),
            (shell::project_id(), "项目"),
            (shell::files_id(), "文件"),
            (shell::todo_id(), "待办"),
            (shell::agent_id(), "Agent"),
            (shell::group_chat_id(), "群聊"),
            (shell::conversations_id(), "会话"),
            (shell::browser_id(), "浏览器"),
        ] {
            catalog
                .register(CatalogEntry {
                    id,
                    title: title.into(),
                    surfaces: vec![],
                })
                .expect("首次注册产品面板");
        }
        catalog
            .register(CatalogEntry::single_surface(shell::markdown_id(), "写字台"))
            .expect("首次注册 digger.markdown");

        // 启动时读全局布局(项目布局只在切到项目页签时换上,见 `Msg::Projects`)。
        let loaded = shell::load(&shell_path);
        let shell_save_blocked = match &loaded {
            Loaded::Newer { found, .. } => Some(format!(
                "布局 schema 版本 {found} 高于本宿主支持的 {SCHEMA_VERSION},已用默认布局显示且**不覆盖原文件**"
            )),
            _ => None,
        };
        let mut model = loaded.into_model();
        // 首页骨架的初始窗口尺寸跟工作区一致;之后 `Resized` 同时喂给两个模型。
        let home_shell = home::new_home_shell(model.window());

        // 用量面板(Task 20 之后改接守护进程):数据来自 diggerd 的 transcripts 存储
        // (GetUsageSummary),与 Dozer 同口径;查询作用域 = 当前项目路径,在打开/切换
        // 项目时经 `on_current_project_changed` 更新。未打开 Project 时面板保持空态。
        let boot_note = "尚未打开 Project。".to_string();
        let daemon_client = dozer_client::Client::new(digger_paths::product().socket_path());
        let usage = crate::adapters::usage::UsagePanel::new(Arc::new(daemon_client.clone()));
        let apps = crate::apps::AppsState::new();
        let todo_client = dozer_client::Client::new(digger_paths::product().socket_path());
        let conversation_todos = Arc::new(todo_client.clone());
        let todo = crate::adapters::todo::TodoPanel::new(
            Arc::new(todo_client.clone()),
            Arc::new(todo_client),
        );
        let (conversation, summary, transcript) =
            crate::daemon::Daemon::new().conversation_services();
        let copy_cleanup = transcript.clone();
        let conversations = crate::adapters::conversations::ConversationsPanel::new(
            conversation,
            summary,
            transcript,
        )
        .with_todos(conversation_todos);
        let browser = crate::adapters::browser::BrowserPanel::new(Arc::new(
            dozer_client::Client::new(digger_paths::product().socket_path()),
        ));
        let group_chat = crate::adapters::group_chat::GroupChatPanel::new(
            crate::daemon::Daemon::new().services(),
        );
        let markdown = crate::markdown::MarkdownPanel::new();
        // 项目数据与布局同在一个数据目录里:生产是产品数据根,测试是各自的临时目录。
        let data_dir = shell_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(paths::config_dir);
        let projects = if data_dir == paths::config_dir() {
            // 生产:注册表就是 diggerd 用的那个文件,并迁入旧 projects.db。
            crate::projects::ProjectsState::open_with(
                &data_dir,
                &digger_paths::projects_db_path(),
                &digger_paths::legacy_projects_db_path(),
            )
        } else {
            crate::projects::ProjectsState::open_in(&data_dir)
        };
        let mut project = crate::adapters::project::ProjectPanel::new(projects.project_host());
        project.attach_copy_cleanup(copy_cleanup);
        let files = crate::adapters::files::FilesPanel::new(
            data_dir.join(dozer_panel_files::external_apps::CONFIG_FILE),
        );
        let (git_tx, git_rx) = tokio::sync::mpsc::unbounded_channel();
        let git_rx = std::sync::Mutex::new(Some(git_rx));
        let (delete_tx, delete_rx) = tokio::sync::mpsc::unbounded_channel();
        let delete_rx = std::sync::Mutex::new(Some(delete_rx));
        let (preview_cmds_tx, preview_cmds_rx) = tokio::sync::mpsc::unbounded_channel();
        let preview_cmds_rx = std::sync::Mutex::new(Some(preview_cmds_rx));
        let lifecycle = crate::lifecycle_selftest::Driver::from_env();
        // 先显示场景对应的页面,再由 driver 等待它的 ready。
        let writing_fixture = markdown.is_fixture();
        if markdown.is_selftest() {
            shell::update(&mut model, ShellMsg::ShowPanel(shell::markdown_id()));
        }
        if let Some(driver) = &lifecycle {
            driver.prepare_shell(&mut model);
        }

        let mut shell = Self {
            pending_writing_transition: None,
            writing_transition_seq: 0,
            writing_transition_permit: false,
            window: None,
            window_minimized: false,
            animation_focused: true,
            window_state_request: 0,
            #[cfg(test)]
            catalog,
            shell: model,
            home_shell,
            page: Page::Workspace,
            home: HomeState::default(),
            shell_path,
            shell_save_blocked,
            project_shell_blocked: None,
            apps,
            settings: crate::settings::State::new(),
            modal: modal_window::ModalWindow::default(),
            calendar: modal_window::CalendarWindow::default(),
            settings_button_hovered: false,
            home_button_hovered: false,
            usage,
            todo,
            memory_web: crate::adapters::memory_web::Native::new(),
            markdown,
            writing_fixture,
            projects,
            project,
            files,
            git_runtime: None,
            git_token: None,
            git_project: None,
            git_request: 0,
            git_tx,
            git_rx,
            agent: crate::adapters::agent::AgentPanel::new(),
            conversations,
            browser,
            group_chat,
            term_style: crate::fonts::terminal_style(),
            preview: None,
            preview_bridge: None,
            preview_project: Arc::new(AtomicI64::new(0)),
            preview_poller_started: Arc::new(AtomicBool::new(false)),
            preview_cmds_tx,
            preview_cmds_rx,
            preview_displays: [
                std::cell::Cell::new(preview_display(0, 0, 0)),
                std::cell::Cell::new(preview_display(0, 0, 0)),
            ],
            delete_tx,
            delete_rx,
            lifecycle,
            visible_before: Vec::new(),
            boot_note,
            closing: false,
            left_down: false,
            modifiers: iced::keyboard::Modifiers::default(),
            last_cursor: iced::Point::new(0.0, 0.0),
            modal_cursor: None,
            agent_tab_dragging: false,
            tab_drag_epoch: 0,
            preview_hover: crate::adapters::hover::HoverTracker::new(),
            shutdown_started: false,
            shutdown_error: None,
            shutdown_result: None,
            #[cfg(test)]
            surface_callbacks: Vec::new(),
        };
        // 构造时就记下此刻谁可见:否则第一条消息会把本来就看得见的面板当成"刚变可见",重复触发切入动作
        // (启动时本来就可见的面板由 `boot` 显式触发一次,不靠这里)。
        shell.visible_before = visible_panels(&shell);
        shell
    }

    /// 面板此刻是否真的呈现在用户眼前:它是所在栏的选中面板、所在区没收起、也没被另一侧的放大态盖住。
    pub(crate) fn panel_visible(&self, panel: &PanelId) -> bool {
        // 首页盖住整个窗口:工作区没有任何面板"呈现在用户眼前"。
        if self.page == Page::Home {
            return false;
        }
        let Some(side) = self.shell.side_of(panel) else {
            return false;
        };
        self.shell.selected(side) == panel
            && !self.shell.collapsed(side)
            && self.shell.maximized().is_none_or(|m| m == side)
    }

    /// 配对面板的第一块此刻是否被收起(骨架的 `PaneStore` 记账)。
    fn pane_collapsed(&self, panel: &PanelId) -> bool {
        self.shell.panes().get(panel).is_some_and(|d| d.collapsed)
    }

    /// 浏览器用到的原生菜单快捷键。wry 的子视图不处理 `performKeyEquivalent:`(探针实测),没有主菜单里的
    /// Edit 菜单,网页里 ⌘A/⌘C/⌘V/⌘X 全不能用;⌘F 与缩放(网页有焦点时 iced 收不到按键)也走菜单,且只在
    /// 浏览器页签有焦点时启用。回调在 AppKit 里跑,拿不到 `&mut` 面板,只往通道里送信号。
    /// 在主窗口就绪时调(应用已启动完,菜单不会再被 winit 的默认菜单整个换掉)。幂等、仅主线程。
    pub(super) fn install_browser_menus(&self) {
        #[cfg(target_os = "macos")]
        {
            bytehost_desktop::web_child::install_standard_edit_menu();
            let find = self.browser.find_shortcut_sender();
            bytehost_desktop::web_child::install_find_shortcut(move || {
                let _ = find.send(());
            });
            let zoom = self.browser.zoom_shortcut_sender();
            bytehost_desktop::web_child::install_zoom_shortcuts(move |shortcut| {
                let _ = zoom.send(shortcut);
            });
        }
    }

    /// 面板刚被切入(或启动时本来就可见):触发各自的"切入时动作"。
    fn on_visible(&mut self, panel: &PanelId) -> Task<Msg> {
        if *panel == shell::usage_id() {
            // 进入「用量」面板:触发一次取数(库的 on_activate,Task 20)。
            self.usage.activate();
        }
        if *panel == shell::conversations_id() {
            return self.activate_conversations_panel();
        }
        if *panel == shell::group_chat_id() {
            return self.activate_group_chat_panel();
        }
        if *panel == shell::browser_id() {
            return match self.projects.current_project().cloned() {
                Some(project) => self.browser.activate(&project),
                None => Task::none(),
            };
        }
        if *panel == shell::todo_id() {
            self.activate_todo_panel();
        }
        if *panel == shell::project_id() {
            // 进入「项目」面板:当前项目的信息/文档/记忆一次拉齐(库的 on_activate)。
            self.activate_project_panel();
        }
        if *panel == shell::files_id() {
            // 进入「文件」面板:把树根挂到当前项目并拉一次 git 文件状态。
            self.activate_files_panel();
        }
        if *panel == shell::agent_id() {
            // 首次可见才恢复/新建该项目的会话(D1 懒启动)。
            if let Some(project) = self.projects.current_project().cloned() {
                let grid = self.current_agent_grid().unwrap_or((80, 24));
                return self.agent.ensure_started(&project, grid);
            }
        }
        Task::none()
    }

    /// 最小化中、或尺寸不可用的 `Resized`:工作区与首页两个骨架都不该收到。
    pub(super) fn resize_rejected(&self, msg: &ShellMsg) -> bool {
        matches!(msg, ShellMsg::Resized { w, h }
            if self.window_minimized || !w.is_finite() || !h.is_finite() || *w <= 0. || *h <= 0.)
    }

    fn on_shell(&mut self, msg: ShellMsg) -> Task<Msg> {
        if self.closing {
            return Task::none();
        }
        // Keep normal geometry during minimize animation, and reject unusable
        // dimensions even before the OS confirms minimization. All size sources
        // (mapped events, WindowReady, samples) pass this boundary before the shared
        // model or persistence. Msg::Shell still queries the OS after rejection;
        // a restore sample clears minimized state before applying its dimensions.
        if self.resize_rejected(&msg) {
            return Task::none();
        }
        if let ShellMsg::Resized { w, h } = &msg {
            // 首页骨架与工作区同窗:尺寸一起走,首页布局在切回来时就是对的大小。
            let _ = shell::update(&mut self.home_shell, ShellMsg::Resized { w: *w, h: *h });
        }
        if let ShellMsg::CursorMoved { x, y } = msg {
            // 文件树的拖拽幽灵胶囊要跟着光标走(展示语义读这两个值)。
            let size = (self.shell.window().0, self.shell.window().1);
            self.files.set_window_probe(size, (x, y));
            self.last_cursor = iced::Point::new(x, y);
            // 树内拖拽:越过距离 + 按住时长两道阈值才算真拖拽(否则只是单击)。
            self.files.maybe_confirm_tree_drag(self.left_down);
        }
        let out = shell::update(&mut self.shell, msg);
        publish_panes(self.shell.panes());
        if out.persist {
            self.save_shell();
        }
        let mut tasks = Vec::new();
        // "切入时动作"挂在"从看不见变成看得见"上,而不只是"被切入":展开收起的区、退出放大态、跨栏搬走对侧面板后
        // 本栏退回的面板,都没有 `switched_in`,但用户眼前出现了这个面板。动作本身幂等,与 `switched_in` 重叠无害。
        let visible_now = visible_panels(self);
        let mut entered: Vec<PanelId> = out.switched_in.into_iter().collect();
        for (panel, (now, was)) in shell::all_panels()
            .into_iter()
            .zip(visible_now.iter().copied().zip(self.visible_before.clone()))
        {
            if now && !was && !entered.contains(&panel) {
                entered.push(panel);
            }
        }
        for panel in entered {
            tasks.push(self.on_visible(&panel));
        }
        // 应用面板从可见变成不可见(切走 / 收起 / 被放大盖住):关掉正在显示的应用,别留一个看不见的 webview 盖在别处。
        if self.agent.picker.is_some() && !self.panel_visible(&shell::agent_id()) {
            self.agent.picker = None;
        }
        // 预览面板失焦(切到别的面板 / 收起):上下文此刻不再变化,立即刷新一次,
        // 别让 Agent 在上一次 250ms 防抖窗口里读到旧选区。
        let preview_was = preview_panel_visible(&self.visible_before);
        let preview_now = preview_panel_visible(&visible_now);
        if preview_was && !preview_now {
            self.sync_preview_context(true);
        }
        self.visible_before = visible_now;
        Task::batch(tasks)
    }
}

/// 生命周期自检要读的东西。
impl ProductShell {
    pub fn window_id(&self) -> Option<window::Id> {
        self.window
    }

    pub fn view_window(&self, id: window::Id) -> Element<'_, Msg> {
        if self.settings.window == Some(id) {
            self.settings_overlay_view()
        } else if self.is_modal_window(id) {
            self.modal_window_view(id)
        } else if self.is_calendar_window(id) {
            self.calendar_window_view(id)
        } else if self.window.is_some_and(|main| main != id) {
            iced::widget::Space::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        } else {
            crate::adapters::shell_pointer::ShellPointer::new(Product::view(self)).into()
        }
    }

    /// 这个原生窗口是不是设置窗。
    pub fn is_settings_window(&self, id: window::Id) -> bool {
        self.settings.owns_window(id)
    }

    pub fn window_size(&self) -> (f32, f32) {
        self.shell.window()
    }

    pub fn markdown_ready(&self) -> bool {
        self.markdown.is_ready()
    }

    pub fn markdown_last_probe(&self) -> Option<crate::markdown::Probe> {
        self.markdown.last_probe()
    }

    pub fn markdown_probe(&self, id: window::Id) -> Task<Msg> {
        self.markdown.probe(id).map(Msg::Markdown)
    }

    /// 取走「删除项目」结果的接收端(只能取一次;`boot` 用它接成 iced 流)。
    pub fn take_delete_receiver(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<Msg>> {
        self.delete_rx.lock().ok().and_then(|mut r| r.take())
    }
}

impl ShellHost<Msg> for ProductShell {
    fn lift(msg: ShellMsg) -> Msg {
        match msg {
            ShellMsg::RailDragMove { side, index } => Msg::RailDragHover { side, index },
            other => Msg::Shell(other),
        }
    }

    fn meta(&self, panel: &PanelId) -> Option<PanelMeta> {
        if self.page == Page::Home {
            return shell::home_meta(panel);
        }
        shell::meta(panel)
    }

    fn rules(&self, panel: &PanelId) -> Option<PanelRules> {
        // 首页三个面板全部锁定:没有配对(不能收起 / 拖宽),也不参与放大。
        if self.page == Page::Home {
            return None;
        }
        shell::rules(panel)
    }

    fn body<'a>(&'a self, panel: &PanelId, area: &BodyArea) -> El<'a, Msg> {
        if self.page == Page::Home {
            let content: El<'a, Msg> = match panel.as_str() {
                "digger.home_projects" => home_view::home_projects_view(self),
                "digger.home_recents" => home_view::home_recents_view(self),
                "digger.home_browser" => self.browser.view(
                    crate::adapters::browser_scope::BrowserScope::Home,
                    None,
                    area,
                ),
                _ => column![].into(),
            };
            // 首页没有放大态:只补面板区的圆角裁切(与工作区同一条外观路径)。
            return crate::panel_surface::wrap(content, false, false);
        }
        let maximized = crate::panel_surface::is_maximized(&self.shell, area.side);
        let adjusted =
            crate::panel_surface::area(*area, maximized, shell::pair_rects(&self.shell, area.side));
        let area = &adjusted;
        let content = match panel.as_str() {
            "digger.usage" => self.usage_view(area),
            "digger.todo" => self.todo_view(area),
            "digger.markdown" => self.markdown_view(),
            "digger.project" => self.project_view(area),
            "digger.files" => self.files_view(area),
            "digger.agent" => self.agent_view(area),
            "digger.conversations" => self.conversations_view(area),
            "digger.group_chat" => self.group_chat.view(self.projects.current_project(), area),
            "digger.browser" => match self.projects.current_project() {
                Some(project) => self.browser.view(
                    crate::adapters::browser_scope::BrowserScope::Project(project.id),
                    Some(project),
                    area,
                ),
                None => column![].into(),
            },
            _ => column![].into(),
        };
        crate::panel_surface::wrap(
            content,
            maximized,
            self.shell.active_zone() == Some(area.side),
        )
    }

    fn top_bar<'a>(&'a self) -> TopBarSlots<'a, Msg> {
        top_bar_slots(
            &self.projects,
            self.settings_button_hovered,
            self.home_button_hovered,
            self.page == Page::Home,
        )
    }

    fn footbar<'a>(&'a self) -> El<'a, Msg> {
        // 底栏:高度与 Dozer 一致;右下角是图标 + 应用名 + 版本号(版本取 crate 版本,与 Cargo.toml 同步)。
        // 底栏背景是奶油色:图标与名称用深色 `bg`、版本号用 `red`,配色同 Dozer 的 footbar。
        let tokens = color::current();
        let size = font::caption_sm();
        let icon = iced::widget::svg(iced::widget::svg::Handle::from_memory(include_bytes!(
            "../assets/icons/square-slash.svg"
        )))
        .width(Length::Fixed(icon_size::row()))
        .height(Length::Fixed(icon_size::row()))
        .style(move |_, _| iced::widget::svg::Style {
            color: Some(tokens.bg),
        });
        container(
            row![
                icon,
                text("Digger AI Creator").size(size).color(tokens.bg),
                text(app_version_label()).size(size).color(tokens.red),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding([0, 12])
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Center)
        .into()
    }

    fn on_top_bar_double_click(&self) -> Msg {
        Msg::ZoomToggle
    }
}

/// 底栏右下角的版本号文案,如 `v0.1.8`。
fn app_version_label() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// 某面板在骨架 `PaneStore` 里是否被收起(配对面板专有;无条目视为未收起)。
/// 单独成自由函数是为了让 `PanelDisplay` 适配器不必拿到 `ProductShell`——
/// 它只读**当前窗口**的布局,与 `ProductShell::pane_collapsed` 同源。
pub(crate) fn pane_collapsed_of(panel: &PanelId) -> bool {
    CURRENT_PANES.with(|p| {
        p.borrow()
            .as_ref()
            .is_some_and(|s| s.get(panel).is_some_and(|d| d.collapsed))
    })
}

// 给 `PanelDisplay` 适配器取分栏状态的绕法(同 `main.rs` 的 `CURRENT_WINDOW`):
// 库的展示 trait 没有参数能传 `PaneStore`,适配器又是 `&self` 的零状态对象。产品
// 每帧 `view` 前用 [`publish_panes`] 覆盖一份快照,适配器只读。约束是**只读、
// 每帧覆盖、不跨帧累积**:换项目 / 卸面板时要能把快照清掉,不残留上一帧的收起态。
thread_local! {
    /// 当前窗口骨架的 `PaneStore` 快照(每帧 `view` 前由 `layout()` 刷新)。
    static CURRENT_PANES: std::cell::RefCell<Option<bytehost_desktop::PaneStore>> =
        const { std::cell::RefCell::new(None) };
}

/// 预览原生页面的同步任务:建 / 挪 / 销毁在窗口线程里一次完成,有脚本时紧接着注入。
///
/// N1:`window::run(..)` 返回的 `Task` 必须**作为返回值交给 iced 运行时**。把它在 `async` 块里
/// `let _ =` 构造后丢掉(此前的写法)不会发出任何窗口动作,页面永远建不出来。注入用 `chain`
/// 排在同步之后,保证新建的句柄已经存在。
impl Default for ProductShell {
    fn default() -> Self {
        Self::new()
    }
}

impl Product<Msg> for ProductShell {
    fn update(&mut self, msg: HostMessage<Msg>) -> Task<Msg> {
        let HostMessage::Product(m) = msg else {
            // Surface 事件**不在这里**再分发给生命周期:那由外层入口 [`update_host`] 单次调用
            // `route_lifecycle` 完成(复盘发现 6:在此调用会让 `route_lifecycle` → `update` 形成无限递归)。
            return Task::none();
        };
        // Project selection and shutdown must not mutate product state until the
        // active page has flushed and its latest draft is durable.
        let changes_writing_context = match &m {
            Msg::Projects(crate::projects::Message::Opened(Ok(Some(info)))) => {
                self.projects.current_project_id() != Some(info.id)
            }
            Msg::Projects(crate::projects::Message::Activate(id)) => {
                self.projects.current_project_id() != Some(*id)
            }
            Msg::Projects(crate::projects::Message::Close(id)) => {
                self.projects.current_project_id() == Some(*id)
            }
            Msg::Projects(crate::projects::Message::Listed(Ok(list))) => self
                .projects
                .current_project_id()
                .is_some_and(|id| !list.projects.iter().any(|p| p.id == id)),
            Msg::Project(dozer_panel_project::Message::DeleteProjectConfirm) => true,
            Msg::Exit => true,
            _ => false,
        };
        if changes_writing_context
            && !self.writing_transition_permit
            && self.markdown.needs_transition_barrier()
        {
            if self.pending_writing_transition.is_some() {
                return Task::none();
            }
            self.writing_transition_seq = self
                .writing_transition_seq
                .checked_add(1)
                .expect("writing transition exhausted");
            let token = self.writing_transition_seq;
            self.pending_writing_transition = Some((token, Box::new(m)));
            let task = self
                .markdown
                .update(crate::markdown::Message::HostTransition(token))
                .map(Msg::Markdown);
            return if self.markdown.has_transition_choice() {
                Task::batch([
                    task,
                    self.on_shell(ShellMsg::ShowPanel(shell::markdown_id())),
                ])
            } else {
                task
            };
        }
        match m {
            Msg::RailDragHover { side, index } => {
                let active = self.shell.rail_drag().is_some_and(|drag| {
                    self.shell.rail_drag_confirmed()
                        || drag.pending_cross.is_some()
                        || drag.source_index != drag.origin_index
                });
                if active {
                    self.on_shell(ShellMsg::RailDragMove { side, index })
                } else {
                    Task::none()
                }
            }
            Msg::WindowReady(id, size) => self.on_window_ready(id, size),
            Msg::SettingsButtonHover(hovered) => {
                self.settings_button_hovered = hovered;
                Task::none()
            }
            Msg::HomeButtonHover(hovered) => {
                self.home_button_hovered = hovered;
                Task::none()
            }
            Msg::WindowAnimationFocus(id, focused) => self.on_window_animation_focus(id, focused),
            Msg::WindowStateRefresh(id) => self.on_window_state_refresh(id),
            Msg::WindowStateSample {
                id,
                request,
                minimized,
                size,
            } => self.on_window_state_sample(id, request, minimized, size),
            Msg::Shell(m) => {
                let resized = matches!(m, ShellMsg::Resized { .. });
                let task = if self.page == Page::Home {
                    self.on_home_shell(m)
                } else {
                    self.on_shell(m)
                };
                if resized {
                    Task::batch([
                        task,
                        self.query_window_state(),
                        self.sync_settings_overlay(),
                        self.sync_modal_overlay(),
                    ])
                } else {
                    task
                }
            }
            Msg::HomeShell(m) => self.on_home_shell(m),
            Msg::GoHome if self.page == Page::Home => Task::none(),
            Msg::GoHome => self.enter_home(),
            Msg::Home(m) => self.on_home(m),
            Msg::AgentShell(m) => self.on_agent_shell(m),
            Msg::Agent(pid, m) => self.on_agent(pid, m),
            Msg::AgentRestored(pid, payload) => self.on_agent_restored(pid, payload),
            Msg::AgentNoticeDismiss => {
                self.agent.dismiss_notice();
                Task::none()
            }
            Msg::AgentPickerClose => {
                self.agent.close_picker();
                Task::none()
            }
            Msg::AgentKey(event) => self.on_agent_key(event),
            Msg::AgentPointer(point) => {
                self.agent.on_pointer(point);
                Task::none()
            }
            Msg::AgentDrop(path) => {
                let visible = self.panel_visible(&shell::agent_id());
                let project = self.projects.current_project();
                self.agent.on_drop(&path, visible, project)
            }
            Msg::AgentPaste(pid, text) => self.on_agent_paste(pid, text),
            Msg::AgentPreedit(pid, preedit) => {
                let current = self.projects.current_project_id();
                self.agent.set_preedit(pid, preedit, current);
                Task::none()
            }
            Msg::AgentImeCommit(pid, text) => self.on_agent_ime_commit(pid, text),
            Msg::AgentCursor(point) => {
                self.last_cursor = point;
                self.agent.set_cursor(point);
                Task::none()
            }
            Msg::AgentCursorLeft => self.on_agent_cursor_left(),
            Msg::PreviewHover(panel, hover, entered) => {
                self.preview_hover
                    .on_hover((panel, hover), entered, std::time::Instant::now());
                Task::none()
            }
            Msg::AgentPointerRelease => {
                // 页签栏自己收不到的松手(落在原生网页上等):用代次让它结束拖拽。
                if self.tab_bar_dragging() {
                    self.end_tab_drag();
                }
                Task::none()
            }
            Msg::AgentOverflowDismiss => {
                self.dismiss_agent_overflow();
                Task::none()
            }
            Msg::AgentEscape => self.on_agent_escape(),
            Msg::Zoom(action) => {
                zoom::apply(action, &paths::ui_scale_path());
                Task::none()
            }
            Msg::ZoomToggle => self
                .window
                .map(window::toggle_maximize)
                .unwrap_or_else(Task::none),
            Msg::Apps(message) => self.on_apps(message),
            Msg::Usage(m) => self.on_usage(m),
            Msg::UsageResult(result) => self.on_usage_result(result),
            Msg::Tick => self.on_tick(),
            Msg::NativeUsage(crate::adapters::usage_native::Event::Zoom(ipc)) => {
                zoom::task_of_ipc(ipc)
            }
            Msg::NativeUsage(event) => {
                self.usage.native.update(event);
                Task::none()
            }
            Msg::Conversations(pid, message) => self.on_conversations(pid, message),
            Msg::ConversationsSearchEdit(pid, edit) => self.on_conversations_search_edit(pid, edit),
            Msg::ConversationsImport(pid, event) => self.on_conversations_import(pid, event),
            Msg::ReviewNative(crate::adapters::review_native::Event::Zoom(ipc)) => {
                zoom::task_of_ipc(ipc)
            }
            Msg::ReviewNative(event) => {
                let project = self.projects.current_project();
                let task = self.conversations.update_native(event, project);
                // 网页里的动作(点相关任务)也会产生宿主请求。
                Task::batch([task, self.run_conversation_requests()])
            }
            Msg::ConversationsNoticeDismiss => {
                self.conversations.dismiss_notice();
                Task::none()
            }
            Msg::GroupChat(message) => self.on_group_chat(message),
            Msg::GroupChatNoticeDismiss => {
                self.group_chat.dismiss_notice();
                Task::none()
            }
            Msg::GroupChatRetry => {
                self.group_chat.retry_page();
                Task::none()
            }
            Msg::GroupChatNative(event) => self.on_group_chat_native(event),
            Msg::GroupChatTick => self.on_group_chat_tick(),
            Msg::Todo(message) => self.on_todo(message),
            Msg::TodoDetail(result) => self.on_todo_detail(result),
            Msg::NativeTodo(crate::adapters::todo_native::Event::Zoom(ipc)) => {
                zoom::task_of_ipc(ipc)
            }
            Msg::NativeTodo(event) => self.on_native_todo(event),
            Msg::NativeTodoDetail(event) => self.on_native_todo_detail(event),
            Msg::NativeMemory(crate::adapters::memory_web::Event::Zoom(ipc)) => {
                zoom::task_of_ipc(ipc)
            }
            Msg::NativeMemory(event) => self.on_native_memory(event),
            Msg::TodoPoll => {
                self.todo.poll(std::time::Instant::now());
                Task::none()
            }
            Msg::Files(m) => self.on_files_message(m),
            Msg::LeftButton(down) => self.on_left_button(down),
            Msg::Modifiers(modifiers) => {
                self.modifiers = modifiers;
                Task::none()
            }
            Msg::FilesMenuDismiss => {
                let project_id = self.projects.current_project_id();
                self.files.dismiss(project_id)
            }
            Msg::FilesFsChanged(change) => self.on_files_fs_changed(change),
            Msg::GitRuntime(event) => {
                self.on_git_runtime(event);
                Task::none()
            }
            Msg::GitSubscribed(project_id, request, token) => {
                self.on_git_subscribed(project_id, request, token)
            }
            Msg::FilesTreeRefresh(project_id, owner, generation, snapshots) => {
                self.on_files_tree_refresh(project_id, owner, generation, snapshots)
            }
            Msg::Markdown(message) => self.on_markdown(message),
            Msg::EditWritingFile(pid, path) => self.on_edit_writing_file(pid, path),
            Msg::Projects(m) => self.on_projects(m),
            Msg::ConversationSearchFocusFrame(pid) => self.on_conversation_search_focus_frame(pid),
            Msg::ConversationSearchFocused(pid, token, focused) => {
                self.on_conversation_search_focused(pid, token, focused)
            }
            Msg::Browser(scope, message) => self.on_browser(scope, message),
            Msg::BrowserNative(event) => self.on_browser_native(event),
            Msg::BrowserFindShortcut => self.on_browser_find_shortcut(),
            Msg::BrowserZoomShortcut(shortcut) => {
                Task::done(Msg::Zoom(zoom::action_of_shortcut(shortcut)))
            }
            Msg::BrowserNoticeDismiss => {
                self.browser.dismiss_notice();
                self.sync_native()
            }
            Msg::BrowserPageErrorDismiss => {
                self.browser.dismiss_page_error();
                self.sync_native()
            }
            Msg::BrowserAddrEdit(scope, edit) => self.on_browser_addr_edit(scope, edit),
            Msg::BrowserFocusFrame(scope) => self.on_browser_focus_frame(scope),
            Msg::BrowserAddrFocused(scope, token, focused) => {
                self.on_browser_addr_focused(scope, token, focused)
            }
            Msg::ProjectFocusFrame(id) => self.on_project_focus_frame(id),
            Msg::Project(m) => self.on_project(m),
            Msg::ProjectLinkPicked(target, picked) => self.on_project_link_picked(target, picked),
            Msg::ProjectPointerDown => self.on_project_pointer_down(),
            Msg::ProjectDeleteDone {
                project_id,
                deregistered,
                errors,
            } => self.on_project_delete_done(project_id, deregistered, errors),
            Msg::PreviewEvent(event) => self.on_preview_event(event),
            Msg::PreviewCommandsFetched(message) => self.on_preview_commands_fetched(message),
            Msg::Preview(panel, project_id, epoch, message) => {
                self.on_preview(panel, project_id, epoch, message)
            }
            Msg::Lifecycle(phase) => self.on_lifecycle(phase),
            Msg::ShutdownFinished(result) => {
                self.shutdown_result = Some(result);
                self.finish_shutdown_if_safe()
            }
            Msg::ForceExit => iced::exit(),
            Msg::CloseRequested(id) => self.on_close_requested(id),
            Msg::WindowClosed(id) => self.on_window_closed(id),
            Msg::SettingsEscape(id) => self.on_settings_escape(id),
            Msg::ModalCreated(id) => self.on_modal_created(id),
            Msg::ModalBound(id, result) => self.on_modal_bound(id, result),
            Msg::ModalFirstFrame(id) => self.on_modal_first_frame(id),
            Msg::ModalPresented(id, result) => self.on_modal_presented(id, result),
            Msg::ModalCursor(id, position) => {
                self.modal_cursor = Some((id, position));
                Task::none()
            }
            Msg::CalendarCreated(id) => self.on_calendar_created(id),
            Msg::CalendarBound(id, result) => self.on_calendar_bound(id, result),
            Msg::CalendarFirstFrame(id) => self.on_calendar_first_frame(id),
            Msg::CalendarPresented(id, result) => self.on_calendar_presented(id, result),
            Msg::TodoCalendar(msg) => self.on_todo_calendar(msg),
            Msg::TodoCalendarClose => {
                self.calendar.state = None;
                Task::none()
            }
            Msg::Settings(msg) => self.update_settings(msg),
            Msg::Exit => self.begin_exit(),
        }
    }

    fn view(&self) -> Element<'_, Msg> {
        byteui::feedback::math_curve::with_animation_paused(
            self.window_minimized || !self.animation_focused || self.closing,
            || {
                use iced::widget::button;

                // 展示适配器(`PanelDisplay`)拿不到 `&ProductShell`,每帧把分栏状态与窗口尺寸交给它。
                publish_panes(self.shell.panes());
                crate::CURRENT_WINDOW.with(|w| w.set(Some(self.shell.window())));
                crate::CURRENT_CURSOR.set(self.last_cursor);
                let agent_blocked = self.agent_keys_blocked();
                crate::AGENT_KEYS_BLOCKED
                    .store(agent_blocked, std::sync::atomic::Ordering::Relaxed);

                if self.closing {
                    let mut body = column![text("正在关闭 Digger AI Creator…")]
                        .spacing(16)
                        .padding(20);
                    if let Some(error) = &self.shutdown_error {
                        body = body
                            .push(text(error))
                            .push(button("强制退出").on_press(Msg::ForceExit));
                    }
                    if self.apps.store_dirty() {
                        body = body.push(
                            button("重试保存清理台账")
                                .on_press(Msg::Apps(crate::apps::Message::FlushCleanups)),
                        );
                    }
                    // 设置 overlay 需要全局透明清屏;主窗口的关闭占位页必须自己铺底色,
                    // 否则会透出桌面。
                    return iced::widget::container(body)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .style(|_theme: &iced::Theme| iced::widget::container::Style {
                            background: Some(color::current().bg.into()),
                            ..iced::widget::container::Style::default()
                        })
                        .into();
                }
                // 名称编辑框的"失焦保存"钩子:库的 `text_input` 焦点态只能借 Operation 在渲染时读到,
                // Digger 没有逐帧原生循环,于是每帧派一个一次性消息,由 `update` 在两帧之间读回
                // (同 Dozer 的 `CaptureNameEditFocus`,只是搭在 "消息→重绘→消息" 的循环上)。
                // 产品壳自己就是 `ShellHost`:首页与工作区只是换一份 `ShellModel`,
                // 面板语义按 `self.page` 分支(`lift` 由 `Msg::Shell` 的处理器再过滤)。
                let body: Element<'_, Msg> = if self.page == Page::Home {
                    bytehost_chrome::view(&self.home_shell, self, &home::home_metrics())
                } else {
                    bytehost_chrome::view(&self.shell, self, &metrics_from_theme())
                };
                // 「修复项目」进度卡:进行中盖住整个窗口(不可关闭),全部完成后库才放行 `ScaffoldPopupClose`。
                // Dozer 用独立原生窗口承载,Digger 用同一窗口里的整窗覆盖层——卡片本体是库的同一份。
                let card: Option<Element<'_, Msg>> = self
                    .project
                    .focused_project()
                    .and_then(|id| self.project.scaffold_card(id))
                    .map(|card| {
                        container(card)
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .center(Length::Fill)
                            .padding(24)
                            .into()
                    });
                let body = match card {
                    Some(card) => iced::widget::stack![body, card].into(),
                    None => body,
                };
                // 「文件」面板的对话框(删除确认 / 移动重命名):居中卡片 + 半透明遮罩,
                // 压在右键菜单之下、正文之上。
                let body = if !modal_window::enabled() && self.panel_visible(&shell::files_id()) {
                    let dialog = self.files.delete_confirm().map(|spec| {
                        let spec = byteui::feedback::dialog::ConfirmDialog {
                            icon: spec.icon,
                            title: spec.title,
                            description: spec.description,
                            cancel_label: spec.cancel_label,
                            cancel_msg: Msg::Files(spec.cancel_msg),
                            confirm_label: spec.confirm_label,
                            confirm_msg: Msg::Files(spec.confirm_msg),
                            close_msg: None,
                            confirm_color: spec.confirm_color,
                            content_spacing: spec.content_spacing,
                        };
                        centered_modal(
                            byteui::feedback::dialog::confirm(spec),
                            Msg::FilesMenuDismiss,
                            self.shell.window().0,
                        )
                    });
                    let move_card = self.files.move_card().map(|card| {
                        centered_modal(card, Msg::FilesMenuDismiss, self.shell.window().0)
                    });
                    match dialog.or(move_card) {
                        Some(card) => iced::widget::stack![body, card].into(),
                        None => body,
                    }
                } else {
                    body
                };
                // 「文件」面板的右键菜单:盖在最上层,点空白或 Esc 关闭。
                let body: Element<'_, Msg> = match self.files.menu() {
                    Some(menu)
                        if files_menu_is_rendered(
                            self.panel_visible(&shell::files_id()),
                            self.panel_visible(&shell::project_id()),
                        ) =>
                    {
                        let window = (self.shell.window().0, self.shell.window().1);
                        iced::widget::stack![
                            body,
                            crate::adapters::menu_overlay::view(
                                menu,
                                window,
                                Msg::Files,
                                Msg::FilesMenuDismiss
                            )
                        ]
                        .into()
                    }
                    _ => body,
                };
                // Agent 选择器 / 溢出下拉浮层:盖在正文之上,点空白 / Esc 关闭。
                let window = (self.shell.window().0, self.shell.window().1);
                let agent_overlay = if self.panel_visible(&shell::agent_id()) {
                    crate::adapters::agent_display::picker_overlay(&self.agent, window).or_else(
                        || crate::adapters::agent_display::overflow_overlay(&self.agent, window),
                    )
                } else {
                    None
                };
                let body: Element<'_, Msg> = match agent_overlay {
                    Some(overlay) => iced::widget::stack![body, overlay].into(),
                    None => body,
                };
                let body: Element<'_, Msg> = match (!modal_window::enabled())
                    .then(|| {
                        self.group_chat.group_create_overlay(
                            self.projects.current_project(),
                            self.shell.window().0,
                        )
                    })
                    .flatten()
                {
                    Some(overlay) => iced::widget::stack![body, overlay].into(),
                    None => body,
                };
                let body: Element<'_, Msg> = match (!modal_window::enabled())
                    .then(|| self.project_create_card())
                    .flatten()
                {
                    Some(card) => iced::widget::stack![
                        body,
                        centered_modal(card, Msg::Shell(ShellMsg::Noop), self.shell.window().0)
                    ]
                    .into(),
                    None => body,
                };
                // 设置窗创建 / 绑定失败:入口必须留在主窗口,不能随失败的
                // 设置窗一起消失。
                match self.settings_failure_banner() {
                    Some(banner) => iced::widget::stack![body, banner].into(),
                    None => body,
                }
            },
        )
    }

    fn on_activated(&mut self, slot: bytehost_desktop::SurfaceSlot) {
        #[cfg(test)]
        self.surface_callbacks.push(slot);
        #[cfg(not(test))]
        let _ = slot;
    }

    fn on_closed(&mut self, slot: bytehost_desktop::SurfaceSlot) {
        #[cfg(test)]
        self.surface_callbacks.push(slot);
        #[cfg(not(test))]
        let _ = slot;
    }
}

/// 产品壳的**唯一**宿主入口:Surface 事件在这里**单次**经 `route_lifecycle` 分发到产品生命周期回调
/// (复盘发现 6),产品消息则走 `Product::update`。`Product::update` 的 Surface 分支只消费、不再重投,
/// 二者分工使路由不成环。
pub fn update_host(shell: &mut ProductShell, msg: HostMessage<Msg>) -> Task<Msg> {
    #[cfg(test)]
    shell.conversations.native.scheduled_actions.clear();
    let task = match msg {
        HostMessage::Surface(event) => route_lifecycle(shell, event),
        HostMessage::Product(m) => Product::update(shell, HostMessage::Product(m)),
    };
    // One drain fans turn completion out to Project memories and Conversations.
    let mut turn_tasks = vec![];
    for (pid, event) in shell.agent.drain_host_events() {
        if let dozer_panel_agent::adapter::AgentHostEvent::TabDragging(dragging) = event {
            shell.agent_tab_dragging = dragging;
            continue;
        }
        if matches!(
            event,
            dozer_panel_agent::adapter::AgentHostEvent::TurnEnded { .. }
        ) {
            shell.on_agent_turn_ended(pid);
            let project = shell
                .projects
                .project_by_id(pid)
                .filter(|_| shell.projects.open_ids().contains(&pid));
            let visible = shell.panel_visible(&shell::conversations_id())
                && shell.projects.current_project_id() == Some(pid)
                && shell.agent.shell.status == crate::adapters::agent::Status::Ready;
            turn_tasks.push(
                shell
                    .conversations
                    .on_turn_ended(pid, project.as_ref(), visible),
            );
        }
    }
    let task = Task::batch(std::iter::once(task).chain(turn_tasks));
    // Every interactive topbar slot must bypass AppKit's native drag region.
    // Combine the states after dispatch so a tab exit cannot clear a gear enter
    // (or vice versa) when mouse-area notifications arrive in either order.
    #[cfg(target_os = "macos")]
    bytehost_chrome::platform_macos::set_topbar_control_hovered(
        shell.home_button_hovered
            || shell.settings_button_hovered
            || shell.projects.topbar_control_hovered(),
    );
    let search_project = shell.conversation_search_project();
    shell.conversations.reset_inactive_focus(search_project);
    // 退出分支自己将销毁与 shutdown 串行；其他更新后同步内容与几何。
    let native = shell.sync_native();
    shell
        .agent
        .on_visibility(shell.panel_visible(&shell::agent_id()));
    // Project changes can also arrive through deletion and restored layouts,
    // without a Projects message or a panel visibility transition. Reconcile
    // here so a visible Agent panel always starts its current project.
    let enter_agent = if !shell.closing && shell.panel_visible(&shell::agent_id()) {
        match shell.projects.current_project().cloned() {
            Some(project) => {
                let grid = shell.current_agent_grid().unwrap_or((80, 24));
                shell.agent.ensure_started(&project, grid)
            }
            None => Task::none(),
        }
    } else {
        Task::none()
    };
    // Agent 终端块矩形与网格(每条消息一次廉价比较:同网格不发、0 不发)。
    let grid = match (
        shell.projects.current_project().cloned(),
        shell.current_agent_block(),
    ) {
        (Some(project), Some(block)) => {
            shell.agent.set_terminal_rect(iced_core::Rectangle::new(
                iced_core::Point::new(block.x, block.y),
                iced_core::Size::new(block.w, block.h),
            ));
            let grid = crate::adapters::agent_layout::grid(
                block,
                &crate::adapters::agent_display::terminal_pane_style(),
                crate::adapters::agent_layout::tab_bar_height(),
                &shell.term_style,
            );
            shell.agent.sync_grid(&project, grid)
        }
        _ => Task::none(),
    };
    // 模态对话框的独立窗口:每条消息之后按状态对账(该开就开、不该开就关)。
    let modal = shell.sync_modal_window();
    if shell.closing && !shell.shutdown_started && shell.apps.native_idle() {
        shell.shutdown_started = true;
        let drain = shell.agent.drain_critical();
        let apps = shell.apps.shutdown();
        Task::batch([task, native, grid, enter_agent, modal]).chain(Task::perform(
            async move {
                let (apps, ()) = tokio::join!(apps, drain);
                apps
            },
            Msg::ShutdownFinished,
        ))
    } else {
        Task::batch([task, native, grid, enter_agent, modal])
    }
}

/// 订阅:窗口关闭请求、骨架需要的鼠标 / 缩放事件,以及仅在有动画时才开的 ~60fps 动画拍。
/// 弹窗卡片的宽度:窗口宽度的 40%(与 Dozer 的独立弹窗同比例),限在 360..=640。
fn modal_card_width(window_width: f32) -> f32 {
    (window_width * 0.4).clamp(360., 640.)
}

/// 把"撑满"的卡片收进弹窗宽度。
pub(crate) fn bounded_card<'a>(card: Element<'a, Msg>, window_width: f32) -> Element<'a, Msg> {
    container(card)
        .width(Length::Fixed(modal_card_width(window_width)))
        .into()
}

fn centered_modal<'a>(
    card: Element<'a, Msg>,
    on_dismiss: Msg,
    window_width: f32,
) -> Element<'a, Msg> {
    let card = bounded_card(card, window_width);
    let scrim: Element<'a, Msg> = iced_widget::mouse_area(
        container(iced_widget::Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_t: &iced_widget::Theme| container::Style {
                background: Some(
                    iced_widget::core::Color {
                        a: 0.35,
                        ..iced_widget::core::Color::BLACK
                    }
                    .into(),
                ),
                ..container::Style::default()
            }),
    )
    .on_press(on_dismiss)
    .into();
    let centered: Element<'a, Msg> = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .center(Length::Fill)
        .padding(24)
        .into();
    iced_widget::stack![scrim, centered].into()
}

#[cfg(test)]
mod tests;
