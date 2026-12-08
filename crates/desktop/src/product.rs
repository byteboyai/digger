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

/// 应用面板自己的头部(返回按钮 + 应用 id + 状态)的高度:原生应用 webview 摆在它下面。
/// 用量面板自己的原生头部(标题 + 加载态)的高度:图表 webview 摆在它下面。
const USAGE_HEADER_HEIGHT: f32 = 80.0;
/// 预览展示上下文的常量部分:Digger 面板外观固定(无悬停动画 D2、列表恒在左 D3)。
/// 页签条宽度与项目 id 每帧随当前状态构造,见 [`preview_display`]。

/// 产品消息。**不进入**宿主 enum(宿主只认 `HostMessage<M>`)。
mod routing;
mod subscriptions;

pub(crate) use routing::*;
pub use subscriptions::subscription;

#[derive(Clone)]
pub enum Msg {
    WindowReady(window::Id, Size),
    /// Iced has no minimized event. Query the owning OS window, never infer it from focus.
    WindowStateRefresh(window::Id),
    WindowAnimationFocus(window::Id, bool),
    SettingsButtonHover(bool),
    WindowStateSample {
        id: window::Id,
        request: u64,
        minimized: Option<bool>,
        size: Option<Size>,
    },
    /// 窗口骨架的消息(点图标、拖分隔线、窗口缩放……),由 `bytehost-chrome` 的 `ShellModel` 处理。
    Shell(ShellMsg),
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
    AgentTabHover(i64, usize),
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
    /// 浏览器面板的库消息(项目 id 是发起时的项目,迟到的异步结果靠它丢弃)。
    Browser(i64, dozer_panel_browser::Message),
    /// 地址栏右键菜单的动作(整框语义,见 `browser_addr_menu`)。
    BrowserAddrEdit(i64, crate::adapters::browser_addr_menu::AddrEdit),
    /// 浏览器面板可见时的 16ms 探针:推进悬停动画并问地址栏是否持有真实焦点。
    BrowserFocusFrame(i64),
    BrowserAddrFocused(i64, bytehost_core::request::RequestToken, bool),
    /// 浏览器网页子视图池的回传(页面加载 / 标题 / 新窗口请求 / 导航无响应)。
    BrowserNative(crate::adapters::browser_native::Event),
    BrowserNoticeDismiss,
    /// 应用主菜单里的「Find…」(⌘F)被触发(菜单项只在浏览器的 webview 有焦点时启用):打开当前项目的浏览器查找条。
    BrowserFindShortcut,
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
    settings_button_hovered: bool,
    /// 「用量」面板适配(共享 `dozer-panel-usage` 库 + 注入的真实用量服务)。
    usage: crate::adapters::usage::UsagePanel,
    /// 「待办」面板适配(S3b-1):按项目状态 + `diggerd` 的 TodoService。
    todo: crate::adapters::todo::TodoPanel,
    conversations: crate::adapters::conversations::ConversationsPanel,
    browser: crate::adapters::browser::BrowserPanel,
    group_chat: crate::adapters::group_chat::GroupChatPanel,
    /// 「编辑器」面板:自包含的第一方面板(文本与协议在 `digger-editor`,这里只有宿主适配)。
    markdown: crate::markdown::MarkdownPanel,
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

        // 用量面板(Task 20 之后改接守护进程):数据来自 diggerd 的 transcripts 存储
        // (GetUsageSummary),与 Dozer 同口径;查询作用域 = 当前项目路径,在打开/切换
        // 项目时经 `on_current_project_changed` 更新。未打开 Project 时面板保持空态。
        let boot_note = "尚未打开 Project。".to_string();
        let daemon_client = dozer_client::Client::new(digger_paths::product().socket_path());
        let usage = crate::adapters::usage::UsagePanel::new(Arc::new(daemon_client.clone()));
        let apps = crate::apps::AppsState::new();
        let todo_client = dozer_client::Client::new(digger_paths::product().socket_path());
        let todo =
            crate::adapters::todo::TodoPanel::new(Arc::new(todo_client.clone()), todo_client);
        let (conversation, summary, transcript) =
            crate::daemon::Daemon::new().conversation_services();
        let copy_cleanup = transcript.clone();
        let conversations = crate::adapters::conversations::ConversationsPanel::new(
            conversation,
            summary,
            transcript,
        );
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
            shell_path,
            shell_save_blocked,
            project_shell_blocked: None,
            apps,
            settings: crate::settings::State::new(),
            settings_button_hovered: false,
            usage,
            todo,
            markdown,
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
                std::cell::Cell::new(preview_display(0.0, 0, 0)),
                std::cell::Cell::new(preview_display(0.0, 0, 0)),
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

    /// 落盘当前骨架状态(退出 / 布局变化时调用)。失败不 panic,记入 boot_note。
    /// 磁盘上是**不支持的高版本**布局时**拒绝回写**(复盘发现 4:绝不覆盖原文件)。
    ///
    /// 有当前项目时布局写到该项目自己的文件,窗口大小仍写全局 `shell.json`;没有项目时整份写全局。
    fn save_shell(&mut self) {
        let project = self.current_project_shell_path();
        self.save_shell_scoped(project);
    }

    /// 把内存里的布局写到指定项目的文件(`None` = 整份写全局)。切页签时用它写**旧**项目,
    /// 因为此刻 `projects` 里的当前项目已经是新的。
    fn save_shell_for(&mut self, project: Option<i64>) {
        let path = project.and_then(|id| self.project_shell_path_for(id));
        self.save_shell_scoped(path);
    }

    fn save_shell_scoped(&mut self, project_path: Option<PathBuf>) {
        let Some(project_path) = project_path else {
            if let Some(note) = &self.shell_save_blocked {
                self.boot_note = format!("布局未保存:{note}");
                return;
            }
            if let Err(e) = bytehost_chrome::persist::save_atomic(&self.shell_path, &self.shell) {
                self.boot_note = format!("布局保存失败:{e}");
            }
            return;
        };
        if let Some(note) = &self.project_shell_blocked {
            self.boot_note = format!("布局未保存:{note}");
        } else if let Err(e) = bytehost_chrome::persist::save_atomic(&project_path, &self.shell) {
            self.boot_note = format!("布局保存失败:{e}");
        }
        // 窗口大小是窗口的属性,不是项目的:只有全局那份决定下次启动的窗口尺寸,且**只改尺寸**,
        // 其余字段(旧全局布局,新项目的初始值)字节不动。
        if self.shell_save_blocked.is_none()
            && let Err(e) = shell::save_window_size(&self.shell_path, &self.shell)
        {
            self.boot_note = format!("窗口大小未保存:{e}");
        }
    }

    /// 消失的项目页签:abort 转发并 kill 该项目全部会话。
    fn close_agent_for(&mut self, before: &[i64]) {
        for id in before
            .iter()
            .copied()
            .filter(|id| !self.projects.open_ids().contains(id))
        {
            let _ = self.agent.close_project(id);
        }
    }

    /// 切到当前项目后换布局:窗口大小沿用内存里的(窗口没变),其余读该项目自己的文件;
    /// 没有项目或项目没有文件时读全局布局。
    fn load_project_shell(&mut self) {
        let project = self.current_project_shell_path().filter(|p| p.exists());
        // 项目文件是更高 schema 版本写的:照骨架的规矩用默认布局显示,但**不回写**它。
        self.project_shell_blocked = project
            .as_deref()
            .and_then(|p| self.project_save_blocked(p));
        let window = self.shell.window();
        let mut model = shell::load_scoped(&self.shell_path, project.as_deref()).into_model();
        if model.window() != window {
            shell::update(
                &mut model,
                ShellMsg::Resized {
                    w: window.0,
                    h: window.1,
                },
            );
        }
        self.shell = model;
        // 换布局可能让某些面板从看不见变成看得见:在新布局上重算一次,别拿旧布局的可见性比较。
        self.visible_before = visible_panels(self);
    }

    /// 当前项目自己的布局文件;没有当前项目时为 `None`(整份写全局)。
    fn current_project_shell_path(&self) -> Option<PathBuf> {
        let id = self.projects.current_project_id()?;
        self.project_shell_path_for(id)
    }

    /// 某个项目的布局文件(与它是否当前项目无关)。
    fn project_shell_path_for(&self, id: i64) -> Option<PathBuf> {
        let root = self
            .shell_path
            .parent()
            .filter(|p| p != &paths::config_dir())
            .map(Path::to_path_buf)
            .unwrap_or_else(paths::config_dir);
        Some(project_shell_path_of(&root, id))
    }

    /// 该项目的布局文件若是更高 schema 版本写的,给它一条说明;调用方据此拒绝回写。
    fn project_save_blocked(&self, project_path: &Path) -> Option<String> {
        match shell::load_scoped(&self.shell_path, Some(project_path)) {
            Loaded::Newer { found, .. } => Some(format!(
                "项目布局 schema 版本 {found} 高于本宿主支持的 {SCHEMA_VERSION},已用默认布局显示且**不覆盖原文件**"
            )),
            _ => None,
        }
    }

    /// 面板此刻是否真的呈现在用户眼前:它是所在栏的选中面板、所在区没收起、也没被另一侧的放大态盖住。
    pub(crate) fn panel_visible(&self, panel: &PanelId) -> bool {
        let Some(side) = self.shell.side_of(panel) else {
            return false;
        };
        self.shell.selected(side) == panel
            && !self.shell.collapsed(side)
            && self.shell.maximized().is_none_or(|m| m == side)
    }

    /// 生命周期自检用:注入一行样例用量数据(不经后台身份路由)。
    pub(crate) fn seed_usage_sample(&mut self) {
        self.usage.seed_sample();
    }

    pub(crate) fn clear_usage_sample(&mut self) {
        self.usage.seed_empty_sample();
    }

    /// 用量面板此刻的三态(唯一判断,见 [`UsageLayout`])。
    pub(crate) fn usage_layout(&self) -> UsageLayout {
        if !self.usage.has_agent_filter() {
            return UsageLayout::ContentOnly;
        }
        if self.pane_collapsed(&shell::usage_id()) {
            UsageLayout::Collapsed
        } else {
            UsageLayout::Paired
        }
    }

    /// 配对面板的第一块此刻是否被收起(骨架的 `PaneStore` 记账)。
    fn pane_collapsed(&self, panel: &PanelId) -> bool {
        self.shell.panes().get(panel).is_some_and(|d| d.collapsed)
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
            // webview 子视图的 ⌘A/⌘C/⌘V/⌘X 要靠应用主菜单里的 Edit 菜单(wry 的子视图不处理 performKeyEquivalent,
            // 探针实测);Digger 自己不装主菜单,所以第一次显示浏览器时装一个标准的。幂等、仅主线程。
            #[cfg(target_os = "macos")]
            {
                bytehost_desktop::web_child::install_standard_edit_menu();
                // ⌘F:Edit 菜单里的 Find…,只在浏览器池里的 webview 有焦点时启用。回调在 AppKit 里跑,拿不到 `&mut`
                // 面板,所以只往通道里送一个信号,由 `Msg::BrowserFindShortcut` 在更新里处理。
                let find = self.browser.find_shortcut_sender();
                bytehost_desktop::web_child::install_find_shortcut(move || {
                    let _ = find.send(());
                });
            }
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

    fn activate_conversations_panel(&mut self) -> Task<Msg> {
        let Some(project) = self.projects.current_project().cloned() else {
            return Task::none();
        };
        self.conversations.ensure_state(&project);
        if self.agent.shell.status == crate::adapters::agent::Status::Ready {
            self.conversations.activate(&project)
        } else {
            Task::none()
        }
    }

    fn activate_group_chat_panel(&mut self) -> Task<Msg> {
        let Some(project) = self.projects.current_project().cloned() else {
            self.group_chat.set_focus(None);
            return Task::none();
        };
        self.group_chat
            .activate(&project, std::time::Instant::now())
    }

    /// 当前项目切换时重建 runtime 订阅;关闭项目时退订。
    fn sync_git_subscription(&mut self) {
        let current = self.projects.current_project().cloned();
        let current_id = current.as_ref().map(|p| p.id);
        if self.git_project == current_id && self.git_token.is_some() {
            return;
        }
        if let Some(runtime) = &self.git_runtime
            && let Some(old) = self.git_token.take()
        {
            runtime.unsubscribe(&old);
        }
        self.git_project = current_id;
        let Some(project) = current else {
            return;
        };
        let Some(runtime) = self.git_runtime.clone() else {
            return;
        };
        self.git_request = self.git_request.wrapping_add(1);
        let request = self.git_request;
        let tx = self.git_tx.clone();
        let project_id = project.id;
        let path = PathBuf::from(&project.path);
        tokio::runtime::Handle::current().spawn(async move {
            match runtime.subscribe(project_id, path, true).await {
                Ok(token) => {
                    let _ = tx.send(Msg::GitSubscribed(project_id, request, token));
                }
                Err(error) => {
                    eprintln!("digger: git runtime 订阅失败: {error}"); // cli-output
                }
            }
        });
    }

    /// 手动重验当前项目(面板切入时补齐可能错过的快照)。
    fn request_git_refresh(&self) {
        if let (Some(runtime), Some(token)) = (&self.git_runtime, &self.git_token) {
            runtime.refresh_manual(token);
        }
    }

    /// 普通目录 `.git` 创建/删除后的身份切换。
    fn reconcile_git_mode(&mut self) {
        let Some(project) = self.projects.current_project().cloned() else {
            return;
        };
        let root = PathBuf::from(&project.path);
        let is_repo = bytegit::Repo::discover_workdir(&root).is_ok();
        match (is_repo, self.git_token.is_some()) {
            (true, false) => {
                self.files.stop_plain_watch();
                self.git_project = None;
                self.sync_git_subscription();
            }
            (false, true) => {
                if let Some(runtime) = &self.git_runtime
                    && let Some(token) = self.git_token.take()
                {
                    runtime.unsubscribe(&token);
                }
                self.git_project = None;
                self.files.set_project(Some(&project));
            }
            _ => {}
        }
    }

    fn on_git_runtime(&mut self, event: dozer_git_runtime::RuntimeEvent) {
        match event {
            dozer_git_runtime::RuntimeEvent::Snapshot { token, snapshot } => {
                if self.git_token.as_ref() != Some(&token) {
                    return;
                }
                // `.git` 重指向:旧身份的数据不能挂到新目录上,重新订阅当前路径。
                if snapshot.identity_mismatch.is_some() {
                    if let Some(runtime) = &self.git_runtime
                        && let Some(old) = self.git_token.take()
                    {
                        runtime.unsubscribe(&old);
                    }
                    self.git_project = None;
                    self.sync_git_subscription();
                    return;
                }
                let Some(project) = self.projects.current_project().cloned() else {
                    return;
                };
                if project.id != token.project_id {
                    return;
                }
                let project_path = PathBuf::from(&project.path);
                let statuses = snapshot
                    .status
                    .last()
                    .map(|status| {
                        dozer_panel_files::git_status::file_statuses_from_entries(
                            &project_path,
                            &snapshot.identity,
                            status.entries.clone(),
                        )
                    })
                    .unwrap_or_default();
                let head = snapshot.head.last();
                let info = dozer_panel_files::state::GitInfo {
                    is_repo: true,
                    current_branch: head.and_then(|head| head.branch.clone()),
                    current_branch_has_commits: head.and_then(|head| head.commit).is_some(),
                    branches: snapshot.branches.last().cloned().unwrap_or_default(),
                };
                self.files.apply_snapshot(project.id, statuses, info);

                let dirty = snapshot.status.last().is_some_and(|status| status.dirty);
                let mut seen = std::collections::HashSet::new();
                let mut remotes = Vec::new();
                for remote in snapshot.remotes.last().into_iter().flatten() {
                    if seen.insert(remote.url.clone()) {
                        remotes.push(remote.url.clone());
                    }
                }
                self.project.apply_snapshot(
                    project.id,
                    dozer_panel_project::GitSnapshot {
                        branch: head.and_then(|head| head.branch.clone()),
                        dirty,
                        remote_urls: remotes,
                    },
                );
            }
            dozer_git_runtime::RuntimeEvent::Watch { token, change } => {
                if self.git_token.as_ref() != Some(&token) {
                    return;
                }
                let Some(project) = self.projects.current_project().cloned() else {
                    return;
                };
                if project.id != token.project_id {
                    return;
                }
                let full = change
                    .kinds
                    .contains(bytegit::WorkspaceChangeKind::FULL_RESCAN);
                if full {
                    self.reconcile_git_mode();
                }
                let workdir = change.kinds.contains(bytegit::WorkspaceChangeKind::WORKDIR);
                let root = PathBuf::from(&project.path);
                let paths: Vec<PathBuf> = if full {
                    Vec::new()
                } else {
                    change
                        .paths
                        .iter()
                        .filter(|path| digger_path_visible(&root, path))
                        .cloned()
                        .collect()
                };
                if (workdir || full)
                    && let Some(request) = self.files.begin_tree_refresh(&paths, full)
                {
                    self.spawn_files_tree_refresh(request);
                }
            }
        }
    }

    fn spawn_files_tree_refresh(&self, request: dozer_panel_files::fs::TreeRefreshRequest) {
        let Some(project_id) = self.projects.current_project_id() else {
            return;
        };
        let owner = request.owner;
        let generation = request.generation;
        let tx = self.git_tx.clone();
        tokio::runtime::Handle::current().spawn(async move {
            let snapshots = tokio::task::spawn_blocking(move || {
                dozer_panel_files::fs::read_dir_snapshots(&request)
            })
            .await
            .unwrap_or_default();
            let _ = tx.send(Msg::FilesTreeRefresh(
                project_id, owner, generation, snapshots,
            ));
        });
    }

    /// 当前项目从 `before` 换成了现在这个(页签点击 / 关闭 / 删除 / 列表修剪都走这里):
    /// 把**旧**项目的布局落到它自己的文件(`save_old`,已删除的项目不写),换上新项目的布局,
    /// 并让 Project 面板跟到新项目。当前项目没变时什么都不做。
    fn on_current_project_changed(&mut self, before: Option<i64>, save_old: bool) {
        if before == self.projects.current_project_id() {
            return;
        }
        if save_old && before.is_some() {
            self.save_shell_for(before);
        }
        // D4:切走项目即销毁该项目的预览页面与内存状态(不常驻)。这不是删除:
        // 已落盘的页签文件与其它项目的白名单都留着,切回来能恢复(G-C1)。
        let current = self.projects.current_project().cloned();
        if let Some(preview) = self.preview.as_mut() {
            preview.set_current_project(current.as_ref());
        }
        if let Some(old) = before
            && before != current.as_ref().map(|p| p.id)
            && let Some(bridge) = &self.preview_bridge
        {
            // 旧项目不再有前台上下文:立刻推 None,避免 Agent 读到旧选区。
            bridge.push(old, None, 0);
        }
        if current.is_none() {
            // 没有前台项目时轮询器跳过,别继续拿旧项目 id 去问。
            self.preview_project.store(0, Ordering::SeqCst);
        }
        self.sync_preview_context(true);
        self.load_project_shell();
        if self.panel_visible(&shell::project_id()) {
            self.activate_project_panel();
        }
        self.activate_files_panel();
        self.activate_todo_panel();
        self.sync_usage_scope();
        self.markdown.set_project(
            self.projects
                .current_project()
                .map(|p| PathBuf::from(&p.path)),
        );
        if self.panel_visible(&shell::conversations_id()) {
            let _ = self.activate_conversations_panel();
        }
        if let Some(old) = before
            && before != self.projects.current_project_id()
        {
            self.group_chat.cancel_dialog(old);
        }
        self.group_chat
            .set_focus(self.projects.current_project_id());
        if self.panel_visible(&shell::group_chat_id()) {
            let _ = self.activate_group_chat_panel();
        }
        // 浏览器已经在显示时切项目:新项目要有自己的状态(否则面板是空白,直到重新切入面板)。
        if self.panel_visible(&shell::browser_id())
            && let Some(project) = self.projects.current_project().cloned()
        {
            let _ = self.browser.activate(&project);
        }
        self.sync_git_subscription();
    }

    /// 把用量面板的作用域切到当前项目路径(查询口径与 Dozer 一致:守护进程的
    /// transcripts 存储按项目 cwd 过滤)。面板可见时按新项目立即拉一次;
    /// 关闭全部项目时清空面板,不留旧项目的行。
    fn sync_usage_scope(&mut self) {
        let project = self.projects.current_project().cloned();
        match &project {
            Some(p) => self.usage.set_scope(Some(PathBuf::from(&p.path))),
            None => self.usage.set_scope(None),
        }
        if project.is_some() && self.panel_visible(&shell::usage_id()) {
            self.usage.activate();
        }
    }

    /// Digger 一期无 Toast:把库的 outbox 提示落地到 stderr,不静默吞掉。
    fn drain_usage_notices(&mut self) {
        for (level, text) in self.usage.take_notices() {
            eprintln!("digger: usage 面板/{level}: {text}"); // cli-output
        }
    }

    /// 把待办面板切到当前项目;面板可见时立即拉一次列表与分类。
    fn activate_todo_panel(&mut self) {
        let project = self.projects.current_project().cloned();
        self.todo.set_project(project.as_ref().map(|p| p.id));
        if self.panel_visible(&shell::todo_id())
            && let Some(project) = project
        {
            self.todo.activate(Some(PathBuf::from(project.path)));
        }
    }

    /// 把 Project 面板切到当前项目(切入面板 / 换项目页签时都走这里)。没有项目时什么都不做。
    fn activate_project_panel(&mut self) {
        let Some(project) = self.projects.current_project().cloned() else {
            return;
        };
        self.project.activate(&project);
        self.request_git_refresh();
    }

    /// 把「文件」面板的树根切到当前项目。没有项目时清空。
    fn activate_files_panel(&mut self) {
        let project = self.projects.current_project().cloned();
        self.files.set_project(project.as_ref());
    }

    /// 「删除项目」二次确认卡片点"删除":先取走待确认的层级(库的 `delete_pending`),
    /// 关掉产品页签,再依次 delist + 删文件系统(库的 `spawn_delete_project`)。
    /// 与 Dozer 的 `project_delete_confirm` 同序:关页签必须在发起删除之前。
    fn project_delete_confirm(&mut self, project: &dozer_model::ProjectInfo) {
        let Some(scope) = self.project.take_delete_pending(project.id) else {
            return;
        };
        // G-C1:切项目只是换当前项目;只有真删除才回收这个项目的预览状态、
        // 白名单与落盘文件。
        if let Some(preview) = self.preview.as_mut() {
            preview.forget_project(project.id);
        }
        let before = self.projects.current_project_id();
        let close = self
            .projects
            .update(crate::projects::Message::Close(project.id));
        let _ = close;
        let _ = self.agent.close_project(project.id);
        self.conversations.close_project(project.id);
        self.browser.close_project(project.id);
        self.group_chat.close_project(project.id);
        self.on_current_project_changed(before, before != Some(project.id));
        let (project, tx) = (project.clone(), self.delete_tx.clone());
        self.project
            .delete_project(project, scope, move |project_id, deregistered, errors| {
                let _ = tx.send(Msg::ProjectDeleteDone {
                    project_id,
                    deregistered,
                    errors,
                });
            });
    }

    /// 排空 Project 面板待发提示。Digger 一期没有 Toast:落到 stderr,不静默吞掉。
    fn flush_project_notices(&mut self) {
        let Some(project_id) = self.project.focused_project() else {
            return;
        };
        for (level, text) in self.project.take_notices(project_id) {
            eprintln!("digger: project 面板/{level}: {text}"); // cli-output
        }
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
        if let ShellMsg::Resized { w, h } = &msg
            && (self.window_minimized || !w.is_finite() || !h.is_finite() || *w <= 0. || *h <= 0.)
        {
            return Task::none();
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

    /// macOS:安装同步缩放观察者并对齐红绿灯。其它平台无事可做。
    fn restyle_window(&self) -> Task<Msg> {
        #[cfg(target_os = "macos")]
        if let Some(id) = self.window {
            return window::run(id, move |w| crate::adapters::traffic_lights::install(w)).discard();
        }
        Task::none()
    }

    /// Sample both values on the runtime's window thread. A newer request, replacement
    /// window, or closing owner makes an asynchronous response obsolete.
    fn query_window_state(&mut self) -> Task<Msg> {
        let Some(id) = self.window.filter(|_| !self.closing) else {
            return Task::none();
        };
        self.window_state_request = self.window_state_request.wrapping_add(1);
        let request = self.window_state_request;
        window::is_minimized(id).then(move |minimized| {
            window::size(id).map(move |size| Msg::WindowStateSample {
                id,
                request,
                minimized,
                size: Some(size),
            })
        })
    }

    /// 原生 webview 的位置与可见性:矩形取自骨架的面板内容矩形(外框 − 外边距 − 内边距;放大态是放大盒子),
    /// 再各自减掉面板自己头部占的高度。**骨架负责"在哪、看不看得见",面板只负责自己头部多高。**
    fn sync_native(&mut self) -> Task<Msg> {
        let Some(window) = self.window else {
            return Task::none();
        };
        let rects = self.shell.rects(&metrics_from_theme());
        let content_of = |panel: &PanelId| -> Option<Rect> {
            let side = self.shell.side_of(panel)?;
            if self.shell.selected(side) != panel {
                return None;
            }
            rects.content(side).map(|r| {
                crate::panel_surface::content_rect(
                    r,
                    crate::panel_surface::is_maximized(&self.shell, side),
                )
            })
        };
        let native_radius = crate::panel_surface::native_radius(self.shell.maximized().is_some());
        let safe_native = |rect, id: &PanelId| {
            content_of(id)
                .map(|body| crate::panel_surface::native_rect(rect, body, native_radius))
                .unwrap_or(rect)
        };
        let usage_rect = content_of(&shell::usage_id()).map(|content| {
            let pair = self
                .shell
                .side_of(&shell::usage_id())
                .and_then(|side| shell::pair_rects(&self.shell, side));
            usage_native_rect(self.usage_layout(), content, pair)
        });
        let todo_rect = content_of(&shell::todo_id()).map(|content| {
            let pair = self
                .shell
                .side_of(&shell::todo_id())
                .and_then(|side| shell::pair_rects(&self.shell, side));
            let add_h = self
                .todo
                .current_state()
                .map(|s| s.add_input_height())
                .unwrap_or(dozer_panel_todo::ADD_INPUT_MIN_HEIGHT);
            let pair = if self.pane_collapsed(&shell::todo_id()) {
                None
            } else {
                pair
            };
            todo_native_rect(content, pair, add_h)
        });
        let review_rect = content_of(&shell::conversations_id()).map(|content| {
            let collapsed = self.pane_collapsed(&shell::conversations_id());
            review_native_rect(
                &self.shell,
                content,
                collapsed,
                self.conversations.review_notice_height(collapsed),
            )
        });
        let chat_rect = content_of(&shell::group_chat_id()).map(|content| {
            let collapsed = self.pane_collapsed(&shell::group_chat_id());
            group_chat_native_rect(&self.shell, content, collapsed)
        });
        let markdown_rect = content_of(&shell::markdown_id());
        let hidden = LogicalRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let closing = self.closing;

        let usage_task = self
            .usage
            .sync_native(
                window,
                usage_rect.is_some() && !closing,
                usage_rect
                    .map(|r| {
                        logical(safe_native(
                            below_header(r, USAGE_HEADER_HEIGHT),
                            &shell::usage_id(),
                        ))
                    })
                    .unwrap_or(hidden),
            )
            .map(Msg::NativeUsage);
        // 关闭时销毁编辑器 webview 并丢掉文档;否则只在可见时显示,切走则隐藏。
        let markdown_task = if closing {
            self.markdown.close(window)
        } else {
            self.markdown.sync_native(
                window,
                markdown_rect.is_some(),
                markdown_rect.map(logical).unwrap_or(hidden),
                native_radius,
            )
        }
        .map(Msg::Markdown);
        let todo_task = self
            .todo
            .sync_native(
                window,
                todo_rect.is_some() && !closing,
                todo_rect
                    .map(|r| logical(safe_native(r, &shell::todo_id())))
                    .unwrap_or(hidden),
            )
            .map(Msg::NativeTodo);
        let review_task = self
            .conversations
            .sync_native(
                window,
                review_rect.is_some()
                    && !closing
                    && !self.window_minimized
                    && !self.review_overlay_open(),
                review_rect
                    .map(|r| logical(safe_native(r, &shell::conversations_id())))
                    .unwrap_or(hidden),
                self.projects.current_project_id(),
            )
            .map(Msg::ReviewNative);
        let chat_overlay = self.chat_overlay_open();
        let chat_task = self
            .group_chat
            .sync_native(
                window,
                chat_rect.is_some() && !closing && !self.window_minimized,
                chat_overlay,
                chat_rect
                    .map(|r| logical(safe_native(r, &shell::group_chat_id())))
                    .unwrap_or(hidden),
                self.projects.current_project_id(),
                std::time::Instant::now(),
            )
            .map(Msg::GroupChatNative);
        let browser_task = self.browser.sync_native(
            window,
            crate::adapters::browser::NativeInputs {
                shell: Some(self.shell.clone()),
                project_id: (!closing)
                    .then(|| self.projects.current_project_id())
                    .flatten(),
                content: content_of(&shell::browser_id()),
                corner_radius: native_radius,
                window_active: !closing && !self.window_minimized,
                overlay_open: self.chat_overlay_open(),
            },
        );
        let preview_tasks = self.sync_preview_native(&rects, closing);
        Task::batch([
            browser_task,
            chat_task,
            usage_task,
            markdown_task,
            todo_task,
            review_task,
            Task::batch(preview_tasks),
        ])
    }

    /// iced 内的模态/浮层打开时聊天页停放并隐藏(原生菜单不算,它是独立窗口)。
    fn chat_overlay_open(&self) -> bool {
        self.preview_overlay_open()
            || self.agent.overlay_is_open()
            || self
                .group_chat
                .state(self.projects.current_project_id().unwrap_or_default())
                .is_some_and(|s| s.new_group_dialog_open())
            || self.projects.current_project().is_some_and(|p| {
                self.agent
                    .states
                    .get(&p.id)
                    .is_some_and(|s| s.pending_close_tab.is_some())
            })
    }

    /// Review also yields to Agent and Conversations overlays.
    fn review_overlay_open(&self) -> bool {
        self.preview_overlay_open()
            || self.agent.overlay_is_open()
            || self
                .group_chat
                .state(self.projects.current_project_id().unwrap_or_default())
                .is_some_and(|s| s.new_group_dialog_open())
            || self.projects.current_project().is_some_and(|p| {
                self.conversations
                    .state(p.id)
                    .is_some_and(|s| s.agent_picker_open())
                    || self
                        .agent
                        .states
                        .get(&p.id)
                        .is_some_and(|s| s.pending_close_tab.is_some())
            })
    }
    /// 此刻有没有 iced 浮层会被原生预览 webview 盖住:任一预览面板的页签溢出菜单、Files 的右键菜单 /
    /// 对话框、Project 的删除确认卡。
    fn preview_overlay_open(&self) -> bool {
        let Some(project) = self.projects.current_project() else {
            return false;
        };
        let overflow = |panel: ViewerPanel| {
            self.preview
                .as_ref()
                .and_then(|hub| hub.state(panel, project.id))
                .is_some_and(|state| state.overflow_anchor.is_some())
        };
        overflow(ViewerPanel::Files)
            || overflow(ViewerPanel::Project)
            || self.files.menu().is_some()
            || self.files.has_modal()
            || self.project.delete_card(project.id).is_some()
    }

    /// 预览面板的原生页面:配对第二块(预览)的位置 = 骨架算好的 slot 再扣掉页签条 +
    /// 内容区自己画出来的内边距(与库的 `view::pane` 同口径,见 [`preview_webview_rect`])。
    /// 面板不可见 / 没有当前项目 / 正在关闭时清单为空,宿主销毁全部页面(D4)。
    ///
    /// 返回要等窗口线程建好页面之后再回投的注入任务:新建的句柄在 `window::run`
    /// 闭包里才出现,同一轮 `evaluate_script` 打不进还不存在的页面。
    fn sync_preview_native(
        &mut self,
        rects: &bytehost_chrome::ShellRects,
        closing: bool,
    ) -> Vec<Task<Msg>> {
        let Some(window) = self.window else {
            return Vec::new();
        };
        let overlay_open = self.preview_overlay_open();
        let Some(mut preview) = self.preview.take() else {
            return Vec::new();
        };
        // G-C5:没有当前项目 / 正在关闭时不能直接返回——那会把上一次的页面
        // 留在窗口上。同步一个空清单,`plan()` 就会销毁所有活着的预览 webview。
        let Some(project) = preview_project(self.projects.current_project(), closing) else {
            let host = preview.host().clone();
            self.preview = Some(preview);
            return vec![native_preview_task(window, host, Vec::new(), Vec::new())];
        };
        let tasks = Self::preview_native_tasks(
            &mut preview,
            &self.shell,
            rects,
            &project,
            window,
            overlay_open,
        );
        self.preview = Some(preview);
        tasks
    }

    fn preview_native_tasks(
        preview: &mut crate::adapters::preview::PreviewHub,
        shell: &ShellModel,
        rects: &bytehost_chrome::ShellRects,
        project: &dozer_model::ProjectInfo,
        window: window::Id,
        overlay_open: bool,
    ) -> Vec<Task<Msg>> {
        let desired = collect_preview_desired(preview, shell, rects, project, overlay_open);
        // 建 / 挪 / 销毁在窗口线程内同步完成;脚本注入排在它之后。
        let host = preview.host().clone();
        let mut scripts = Vec::new();
        for panel in [ViewerPanel::Files, ViewerPanel::Project] {
            scripts.extend(preview.host_scripts(panel, project.id));
        }
        vec![native_preview_task(window, host, desired, scripts)]
    }

    /// 共享设置页文案:Digger 本期没有 i18n,统一用共享层英文回退。
    fn settings_text() -> bytehost_settings_ui::Text<'static> {
        bytehost_settings_ui::Text::new(&crate::settings::shared_text)
    }

    /// 打开设置窗口(或激活已存在的窗口)。`target` 不可用时由注册表回退。
    ///
    /// 生命周期由共享 `DialogController` 决定:产品只执行 `Create` / `Activate` /
    /// `Destroy`,并把原生结果回灌。重复打开不会创建第二个窗口。
    fn open_settings(&mut self, target: Option<bytehost_settings::PageId>) -> Task<Msg> {
        let effects = self.settings.open(target.as_ref());
        let activate = self.activate_settings_page();
        Task::batch([activate, self.apply_settings_effects(effects)])
    }

    /// 执行共享对话框命令。`Create` 建 iced 窗口后立即挂成主窗的 AppKit 子窗口;
    /// `Destroy` 关闭句柄并回报 `Closed`,保证控制器不会停在 Closing。
    fn apply_settings_effects(
        &mut self,
        effects: Vec<bytehost_settings::dialog::DialogEffect>,
    ) -> Task<Msg> {
        use bytehost_settings::dialog::DialogEffect;
        let mut tasks = Vec::new();
        for effect in effects {
            match effect {
                DialogEffect::Create(key) => {
                    // 创建结果必须带着创建时的身份回来;窗口槽位在 `Created`
                    // 里按 key 接受,迟到的旧 create 不会覆盖当前实例。
                    let (id, open) = iced::window::open(crate::settings::window::settings_window());
                    // The runtime may ask for its view before the Created callback.
                    // Reserve the identity now so its first UI can only be settings.
                    let accepted = self.settings.on_native_opened(key, id);
                    debug_assert!(accepted);
                    tasks.push(
                        open.map(move |_| {
                            Msg::Settings(crate::settings::Message::Created(key, id))
                        }),
                    );
                }
                DialogEffect::Activate(key) => {
                    if let Some(id) = self.settings.window
                        && self.settings.window_key == Some(key)
                    {
                        tasks.push(iced::window::gain_focus(id));
                    }
                }
                DialogEffect::Destroy { key, reason, .. } => {
                    // 只能关闭 effect 指定身份的实例;旧 session / 旧 attempt
                    // 的销毁不能误伤当前窗口。句柄保留到 iced 的 `Closed`
                    // 事件回来后才确认,不能"发出 close 就当已释放"。
                    if let Some(id) = self.settings.window_for(key) {
                        tasks.push(iced::window::close(id));
                    }
                    // A forced cleanup already owns a retired instance. Do not schedule
                    // another timeout after resetting the controller.
                    if reason == bytehost_settings::dialog::DestroyReason::Timeout {
                        continue;
                    }
                    // 无实例(创建中取消)或原生回包丢失时有界结束。
                    tasks.push(Task::perform(
                        async move {
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        },
                        move |_| Msg::Settings(crate::settings::Message::DestroyTimedOut(key)),
                    ));
                }
            }
        }
        Task::batch(tasks)
    }

    /// 主窗移动 / 缩放 / 跨屏后把子窗口 frame 重新对齐到父客户区。
    fn sync_settings_overlay(&self) -> Task<Msg> {
        let Some(key) = self.settings.key() else {
            return Task::none();
        };
        match (self.window, self.settings.window) {
            (Some(main), Some(child)) => {
                bytehost_desktop::dialog::sync_child(main, child).map(move |result| {
                    Msg::Settings(crate::settings::Message::SyncResult(
                        key,
                        result.err().map(|error| error.to_string()),
                    ))
                })
            }
            _ => Task::none(),
        }
    }

    /// 设置入口与面板入口使用同一个幂等启动流程，切页不另建服务或订阅。
    fn activate_settings_page(&mut self) -> Task<Msg> {
        let page = self.settings.page().map(|id| id.as_str().to_owned());
        let apps = if page.as_deref() == Some(bytehost_settings::APPS_ID) {
            self.apps
                .update(crate::apps::Message::Opened)
                .map(Msg::Apps)
        } else {
            Task::none()
        };
        let git = if page.as_deref() == Some(bytehost_settings::GIT_ID) {
            self.begin_settings_git_query()
        } else {
            Task::none()
        };
        Task::batch([apps, git])
    }

    fn close_settings(&mut self) -> Task<Msg> {
        let effects = self.settings.close();
        self.apply_settings_effects(effects)
    }

    fn escape_settings(&mut self) -> Task<Msg> {
        use bytehost_panel::install::{Flow, Message as InstallMessage};
        // Translate the product page's existing cancellation intent. This keeps
        // the Digger fix consumable before the shared follow-up patch is applied.
        let inner_confirmation = matches!(
            self.apps.flow().flow,
            Flow::Reviewing { .. }
                | Flow::Failed { .. }
                | Flow::ConfirmUninstall { .. }
                | Flow::ConfirmRollback { .. }
                | Flow::RuntimeReviewing { .. }
                | Flow::ConfirmRuntimeUninstall { .. }
        );
        if self
            .settings
            .page()
            .is_some_and(|page| page.as_str() == bytehost_settings::APPS_ID)
            && inner_confirmation
        {
            return self
                .apps
                .update(crate::apps::Message::Install(InstallMessage::FlowDismissed))
                .map(Msg::Apps);
        }
        self.close_settings()
    }

    /// 打开 / 重开设置时先查权威账户事实;窗口只是展示者。
    fn begin_settings_git_query(&mut self) -> Task<Msg> {
        use crate::settings::{GIT_KEYCHAIN_SERVICE, git_accounts_path};
        let ticket = self.settings.git.begin_query();
        Task::perform(
            async move {
                let service = bytehost_git_accounts::system_service(
                    GIT_KEYCHAIN_SERVICE,
                    git_accounts_path(),
                );
                service.query()
            },
            move |result| Msg::Settings(crate::settings::Message::GitQueryLoaded(ticket, result)),
        )
    }

    fn begin_exit(&mut self) -> Task<Msg> {
        if self.closing {
            return Task::none();
        }
        self.closing = true;
        self.save_shell();
        self.apps.prepare_shutdown();
        // 关窗口只 detach:abort 转发,会话随 `diggerd` 存活。
        self.agent.prepare_shutdown();
        let parent_closed = self.settings.parent_closed();
        self.apply_settings_effects(parent_closed)
    }

    fn finish_shutdown_if_safe(&mut self) -> Task<Msg> {
        let Some(result) = &self.shutdown_result else {
            return Task::none();
        };
        let cleanup_error = self.apps.store_dirty().then(|| {
            format!(
                "清理台账尚未保存，退出可能丢失清理意图：{}。请重试保存，或明确选择强制退出。",
                self.apps.store_last_error().unwrap_or("未知写入错误")
            )
        });
        if let Some(cleanup_error) = cleanup_error {
            self.shutdown_error = Some(match result {
                Ok(()) => cleanup_error,
                Err(error) => format!("{error}\n{cleanup_error}"),
            });
            return Task::none();
        }
        match result {
            Err(error) => {
                self.shutdown_error = Some(error.clone());
                Task::none()
            }
            Ok(()) => {
                self.shutdown_error = None;
                if self.lifecycle.is_some() {
                    Task::none()
                } else {
                    iced::exit()
                }
            }
        }
    }

    fn update_settings(&mut self, msg: crate::settings::Message) -> Task<Msg> {
        use crate::settings::Message;
        match msg {
            Message::Open(target) => self.open_settings(target),
            Message::Close => self.close_settings(),
            Message::Created(key, id) => {
                if !self.settings.on_native_opened(key, id) {
                    // 迟到的创建结果:只销毁它自己,不能覆盖 / 复活当前实例。
                    return iced::window::close(id);
                }
                if matches!(
                    self.settings.phase(),
                    bytehost_settings::dialog::Phase::Closing
                ) {
                    // 创建期间已经请求关闭:销毁晚到实例并确认 Closed。
                    // The actual Closed subscription confirms destruction. The close
                    // timeout created by the original request remains the fallback.
                    return iced::window::close(id);
                }
                let Some(main) = self.window else {
                    // 主窗还没就绪:保留 Failed 与重试入口,并清理这次实例。
                    self.settings
                        .on_bind_failed(key, "settings opened before the main window was ready");
                    if let Some(id) = self.settings.take_window_for(key) {
                        return iced::window::close(id);
                    }
                    return Task::none();
                };
                iced::window::size(main).then(move |size| {
                    // AppKit can order a child when it is attached. Keep its alpha
                    // at zero throughout resizing/attachment, even while hidden.
                    window::run(id, crate::settings::presentation::prepare_hidden).then(
                        move |result| {
                            if let Err(error) = result {
                                return Task::done(Msg::Settings(Message::Bound(key, Err(error))));
                            }
                            window::resize(id, size).chain(
                                bytehost_desktop::dialog::attach_child(main, id).then(
                                    move |result| match result {
                                        Err(error) => Task::done(Msg::Settings(Message::Bound(
                                            key,
                                            Err(error.to_string()),
                                        ))),
                                        Ok(()) => window::run(
                                            id,
                                            crate::settings::presentation::check_prepared,
                                        )
                                        .map(
                                            move |result| {
                                                Msg::Settings(Message::Bound(key, result))
                                            },
                                        ),
                                    },
                                ),
                            )
                        },
                    )
                })
            }
            Message::Bound(key, result) => match result {
                Ok(()) => {
                    self.settings.prepare_presentation(key);
                    Task::none()
                }
                Err(detail) => {
                    // 只有当前 attempt 的失败才清理由它自己的实例;旧 session /
                    // 旧 attempt 的失败直接丢弃,不能关闭当前新窗口。
                    if !self.settings.on_bind_failed(key, detail) {
                        return Task::none();
                    }
                    // 保留 Failed 相位与 key(显式重试需要),只销毁失败实例。
                    if let Some(id) = self.settings.take_window_for(key) {
                        iced::window::close(id)
                    } else {
                        Task::none()
                    }
                }
            },
            Message::FirstFrame(key, id) => {
                if !self.settings.accept_first_frame(key, id) {
                    return Task::none();
                }
                let Some(permit) = self.settings.presentation_permit.clone() else {
                    return Task::none();
                };
                let _ = self.settings.on_bound(key);
                // iced defers window actions emitted during redraw until after
                // drawing/presenting that frame. No timer or placeholder frame.
                window::run(id, move |handle| {
                    if !permit.load(std::sync::atomic::Ordering::Acquire) {
                        return Ok(false);
                    }
                    crate::settings::presentation::reveal(handle)
                })
                .map(move |result| Msg::Settings(Message::Presented(key, id, result)))
            }
            Message::Presented(key, id, result) => {
                if self.settings.key() != Some(key)
                    || self.settings.window != Some(id)
                    || !matches!(
                        self.settings.phase(),
                        bytehost_settings::dialog::Phase::Open
                    )
                {
                    return Task::none();
                }
                match result {
                    Ok(true) => {
                        if crate::settings::presentation::selftest_enabled() {
                            window::screenshot(id).map(move |image| {
                                Msg::Settings(Message::SelftestSnapshot(key, id, image))
                            })
                        } else {
                            window::gain_focus(id)
                        }
                    }
                    Ok(false) => Task::none(),
                    Err(detail) => {
                        if self.settings.presentation_failed(key, id, detail) {
                            self.settings.take_window_for(key);
                            window::close(id)
                        } else {
                            Task::none()
                        }
                    }
                }
            }
            Message::SelftestSnapshot(key, id, image) => {
                if !crate::settings::presentation::selftest_enabled()
                    || self.settings.key() != Some(key)
                    || self.settings.window != Some(id)
                {
                    return Task::none();
                }
                if let Err(error) = crate::settings::presentation::validate_snapshot(
                    &image,
                    Size::new(self.shell.window().0, self.shell.window().1),
                ) {
                    eprintln!("FAIL settings first frame: {error}");
                    eprintln!("SUMMARY settings presentation: failed");
                    std::process::exit(1);
                }
                self.settings.selftest_cycles += 1;
                eprintln!(
                    "PASS settings: first screenshot has correct scrim/card and viewport (cycle {})",
                    self.settings.selftest_cycles
                );
                self.close_settings()
            }
            Message::SyncResult(key, detail) => {
                if let Some(detail) = detail {
                    self.settings.on_sync_failed(key, detail);
                }
                Task::none()
            }
            Message::DestroyTimedOut(key) => {
                let effects = self.settings.on_destroy_timed_out(key);
                self.apply_settings_effects(effects)
            }
            Message::Select(id) => {
                self.settings.select(&id);
                self.activate_settings_page()
            }
            Message::Escape(id) => {
                if self.settings.window == Some(id) {
                    self.escape_settings()
                } else {
                    Task::none()
                }
            }
            Message::Retry => {
                let effects = self.settings.retry();
                self.apply_settings_effects(effects)
            }
            Message::Git(intent) => self.update_settings_git(intent),
            Message::GitToken(provider, value) => {
                self.settings.git.set_token(provider, value.expose());
                // value 在此 drop 时清零。
                Task::none()
            }
            Message::GitQueryLoaded(ticket, result) => {
                match result {
                    Ok(snapshot) => {
                        self.settings.git.apply_query(ticket, snapshot);
                    }
                    Err(error) => {
                        self.settings.git.query_failed(ticket, error);
                    }
                }
                Task::none()
            }
            Message::GitConnectLoaded(provider, ticket, result) => {
                match result {
                    Ok((account, outcome)) => {
                        let accepted =
                            self.settings
                                .git
                                .connect_succeeded(ticket, account, outcome.clone());
                        if !accepted && outcome.credential_committed {
                            // 取消 / 被取代的请求已经完成持久化:事实不能静默
                            // 丢弃。保留部分提交告警,并重新查询权威账户事实。
                            self.settings.git.observe_orphan_commit(&outcome);
                            return self.begin_settings_git_query();
                        }
                    }
                    Err(error) => {
                        self.settings.git.connect_failed(ticket, error);
                    }
                }
                let _ = provider;
                Task::none()
            }
            Message::GitDisconnectLoaded(provider, ticket, result) => {
                match result {
                    Ok(outcome) => {
                        let accepted = self
                            .settings
                            .git
                            .disconnect_succeeded(ticket, outcome.clone());
                        if !accepted && outcome.credential_committed {
                            // 断开已发生,重新查询而不是把 UI 留在"已连接"。
                            self.settings.git.observe_orphan_commit(&outcome);
                            return self.begin_settings_git_query();
                        }
                    }
                    Err(error) => {
                        self.settings.git.disconnect_failed(ticket, error);
                    }
                }
                let _ = provider;
                Task::none()
            }
            Message::LanguageSelected(preference) => {
                if self
                    .settings
                    .select_language_at(preference, &crate::settings::language::path())
                {
                    crate::settings::language::apply(preference);
                    if let Some(preview) = self.preview.as_mut() {
                        preview.reload_for_theme();
                    }
                }
                Task::none()
            }
            Message::ThemeSelected(scheme) => {
                self.settings.theme_error = crate::settings::theme::select(scheme);
                if let Some(preview) = self.preview.as_mut() {
                    preview.reload_for_theme();
                }
                let review = self
                    .window
                    .map(|id| {
                        self.conversations
                            .native
                            .sync_theme(id)
                            .map(Msg::ReviewNative)
                    })
                    .unwrap_or_else(Task::none);
                Task::batch([self.markdown.sync_theme().map(Msg::Markdown), review])
            }
        }
    }

    /// Git 页动作:产品只负责把类型化意图翻译成服务调用与窗口动作。
    fn update_settings_git(&mut self, intent: bytehost_settings::git::GitIntent) -> Task<Msg> {
        use crate::settings::{GIT_KEYCHAIN_SERVICE, Message as S, git_accounts_path};
        use bytehost_settings::git::GitIntent;
        match intent {
            GitIntent::Connect { provider } => {
                self.settings.git.begin_edit(provider);
                Task::none()
            }
            GitIntent::Submit { provider } => {
                let Some(ticket) = self.settings.git.begin_connect(provider) else {
                    return Task::none();
                };
                let admission = self.settings.admission();
                // 服务层提交准入:网络阶段取消后不得开始持久化;同 provider
                // 只有最新 ticket 能写入。
                admission.register(ticket);
                let token =
                    bytehost_git_accounts::SecretToken::new(self.settings.git.token(provider));
                Task::perform(
                    async move {
                        let service = bytehost_git_accounts::system_service_with_admission(
                            GIT_KEYCHAIN_SERVICE,
                            git_accounts_path(),
                            admission,
                        );
                        service
                            .connect_with_account_at(provider, &token, Some(ticket))
                            .await
                    },
                    move |result| Msg::Settings(S::GitConnectLoaded(provider, ticket, result)),
                )
            }
            GitIntent::Cancel { provider } => {
                if let Some(ticket) = self.settings.git.cancel(provider) {
                    self.settings.admission().cancel(ticket);
                }
                Task::none()
            }
            GitIntent::Disconnect { provider } => {
                let Some(ticket) = self.settings.git.begin_disconnect(provider) else {
                    return Task::none();
                };
                let admission = self.settings.admission();
                admission.register(ticket);
                Task::perform(
                    async move {
                        let service = bytehost_git_accounts::system_service_with_admission(
                            GIT_KEYCHAIN_SERVICE,
                            git_accounts_path(),
                            admission,
                        );
                        service.disconnect_at(provider, Some(ticket))
                    },
                    move |result| Msg::Settings(S::GitDisconnectLoaded(provider, ticket, result)),
                )
            }
            GitIntent::OpenTokenPage { provider } => {
                let program = if cfg!(target_os = "macos") {
                    "open"
                } else {
                    "xdg-open"
                };
                let _ = std::process::Command::new(program)
                    .arg(provider.token_creation_url())
                    .spawn();
                Task::none()
            }
            GitIntent::RetryQuery => self.begin_settings_git_query(),
        }
    }

    /// 设置窗口的内容(与主窗共用同一个产品状态,不复制任何业务状态)。
    pub fn settings_view(&self) -> Element<'_, Msg> {
        use bytehost_settings_ui::Shell;

        let text = Self::settings_text();
        let current = self.settings.page();
        let page = current.map(|id| id.as_str()).unwrap_or_default();

        let content: Element<'_, Msg> = match page {
            bytehost_settings::LANGUAGE_ID => self.settings_language_view(text),
            bytehost_settings::GIT_ID => self.settings_git_view(text),
            bytehost_settings::APPS_ID => self.settings_apps_view(text),
            _ => self.settings_theme_view(text),
        };

        let content: Element<'_, Msg> = if let Some(detail) = self.settings.bind_error.as_deref() {
            let colors = byteui::theme::color::current();
            column![
                iced::widget::text("设置窗口未能绑定到主窗口。")
                    .size(byteui::theme::font::body())
                    .color(colors.red),
                iced::widget::text(detail)
                    .size(byteui::theme::font::label())
                    .color(colors.dim),
                iced::widget::button("重试")
                    .padding([4, 12])
                    .on_press(Msg::Settings(crate::settings::Message::Retry))
                    .style(byteui::feedback::dialog::action_button_style(colors.cream)),
                content,
            ]
            .spacing(8)
            .into()
        } else {
            content
        };

        bytehost_settings_ui::settings_shell(Shell {
            pages: self.settings.registry().pages(),
            current,
            content,
            on_select: &settings_select,
            on_close: Msg::Settings(crate::settings::Message::Close),
            on_close_hover: None,
            close_hovered: false,
            text,
            scroll_content: page != bytehost_settings::APPS_ID,
            width: Length::Fill,
        })
    }

    /// 设置 overlay 的整窗视图:半透明遮罩 + 按父客户区 40% / 75% 居中的共享卡片。
    ///
    /// 窗口本身已经对齐父客户区(原生子窗口),这里只负责视觉层级;点击遮罩
    /// 不关闭,但会落在子窗口上,不会穿透到主窗的 wry 子视图。
    pub fn settings_overlay_view(&self) -> Element<'_, Msg> {
        use bytehost_settings::dialog::{DialogGeometry, LogicalSize};
        use iced::widget::container;

        let (width, height) = self.shell.window();
        let rect =
            DialogGeometry::default().card_rect(LogicalSize::new(width.max(1.0), height.max(1.0)));
        let card = container(self.settings_view())
            .width(Length::Fixed(rect.width))
            .height(Length::Fixed(rect.height));
        let content: Element<'_, Msg> = container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(|_theme: &iced::Theme| container::Style {
                background: Some(
                    iced::Color {
                        a: 0.55,
                        ..iced::Color::BLACK
                    }
                    .into(),
                ),
                ..container::Style::default()
            })
            .into();
        match self.settings.pending_frame {
            Some((key, id)) => iced::widget::stack![
                content,
                iced_widget::canvas::Canvas::new(crate::settings::presentation::FirstFrame {
                    key,
                    id,
                    expected: Size::new(width, height),
                })
                .width(Length::Fill)
                .height(Length::Fill)
            ]
            .into(),
            None => content,
        }
    }

    /// 设置窗创建 / 绑定失败后的主窗口入口。
    ///
    /// 失败时设置窗会被销毁,错误和重试不能只画在已经消失的窗口里;主窗口
    /// 顶部保留同一份 `bind_error` 与显式重试。
    fn settings_failure_banner(&self) -> Option<Element<'_, Msg>> {
        if !matches!(
            self.settings.phase(),
            bytehost_settings::dialog::Phase::Failed(_)
        ) {
            return None;
        }
        let detail = self.settings.bind_error.as_deref()?;
        let colors = byteui::theme::color::current();
        let banner_bg = colors.bg;
        let banner_border = colors.red;
        let card = container(
            column![
                iced::widget::text("设置窗口未能打开。")
                    .size(byteui::theme::font::body())
                    .color(colors.cream),
                iced::widget::text(detail)
                    .size(byteui::theme::font::label())
                    .color(colors.dim),
                iced::widget::row![
                    iced::widget::button("重试")
                        .padding([4, 12])
                        .on_press(Msg::Settings(crate::settings::Message::Retry))
                        .style(byteui::feedback::dialog::action_button_style(colors.cream)),
                    iced::widget::button("关闭")
                        .padding([4, 12])
                        .on_press(Msg::Settings(crate::settings::Message::Close))
                        .style(byteui::feedback::dialog::action_button_style(colors.dim)),
                ]
                .spacing(8),
            ]
            .spacing(6),
        )
        .padding(12)
        .max_width(560)
        .style(move |_theme: &iced::Theme| iced::widget::container::Style {
            background: Some(banner_bg.into()),
            border: iced::Border {
                color: banner_border,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..iced::widget::container::Style::default()
        });
        Some(
            container(card)
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Center)
                .padding([16, 16])
                .into(),
        )
    }

    /// 共享 Git 页:视图与状态规则只有一份,服务由产品注入。
    fn settings_git_view<'a>(&'a self, text: bytehost_settings_ui::Text<'a>) -> Element<'a, Msg> {
        bytehost_settings_ui::git_accounts_page(bytehost_settings_ui::GitAccountsPage {
            state: &self.settings.git,
            on_token: &|provider, value| {
                Msg::Settings(crate::settings::Message::GitToken(
                    provider,
                    bytehost_git_accounts::SecretToken::new(value),
                ))
            },
            on_intent: &|intent| Msg::Settings(crate::settings::Message::Git(intent)),
            text,
        })
    }

    fn settings_language_view<'a>(
        &'a self,
        text: bytehost_settings_ui::Text<'a>,
    ) -> Element<'a, Msg> {
        use crate::settings::language::Preference;
        use bytehost_settings_ui::LanguageOption;
        let options = [
            LanguageOption::new(
                Preference::System,
                "settings.language.follow_system",
                "Follow system",
            ),
            LanguageOption::new(Preference::English, "settings.language.english", "English"),
            LanguageOption::new(
                Preference::SimplifiedChinese,
                "settings.language.simplified_chinese",
                "简体中文",
            ),
        ];
        let mut extra = Vec::new();
        let error = self.settings.language_notice.as_deref().or_else(|| {
            match self.settings.language.status() {
                bytehost_settings::SaveStatus::Failed(reason) => Some(reason.as_str()),
                _ => None,
            }
        });
        if let Some(reason) = error {
            extra.push(
                iced::widget::text(reason)
                    .size(byteui::theme::font::caption())
                    .color(byteui::theme::color::current().gold)
                    .into(),
            );
        }
        bytehost_settings_ui::language_page(
            &self.settings.language,
            &options,
            text,
            &|preference| Msg::Settings(crate::settings::Message::LanguageSelected(preference)),
            extra,
        )
    }

    fn settings_theme_view<'a>(&'a self, text: bytehost_settings_ui::Text<'a>) -> Element<'a, Msg> {
        let mut extra: Vec<Element<'_, Msg>> = Vec::new();
        if let Some(reason) = self.settings.theme_error.as_deref() {
            extra.push(text_line(
                format!("Could not save the theme: {reason}. Pick a theme again to retry."),
                color::current().red,
            ));
        }
        if let Some(note) = self.settings.theme_notice.as_deref() {
            extra.push(text_line(note.to_owned(), color::current().gold));
        }
        bytehost_settings_ui::theme_page(
            color::current_scheme(),
            &bytehost_settings_ui::theme::ALL,
            text,
            &settings_theme_selected,
            extra,
        )
    }

    fn settings_apps_view<'a>(&'a self, text: bytehost_settings_ui::Text<'a>) -> Element<'a, Msg> {
        let tokens = color::current();
        let mut extra_top: Vec<Element<'_, Msg>> = Vec::new();

        if let crate::apps::Startup::Unavailable(reason) = self.apps.startup() {
            extra_top.push(text_line(format!("应用服务不可用:{reason}"), tokens.red));
            extra_top.push(
                iced::widget::button("重试")
                    .on_press(Msg::Apps(crate::apps::Message::RetryService))
                    .into(),
            );
        } else if matches!(self.apps.startup(), crate::apps::Startup::Starting) {
            extra_top.push(text_line("应用服务正在启动…", tokens.dim));
        }

        if let Some(notice) = self.apps.notice() {
            let tint = match notice.level {
                bytehost_panel::notice::NoticeLevel::Error => tokens.red,
                bytehost_panel::notice::NoticeLevel::Warning => tokens.gold,
                bytehost_panel::notice::NoticeLevel::Success => tokens.green,
                bytehost_panel::notice::NoticeLevel::Info => tokens.cream,
            };
            extra_top.push(
                iced::widget::row![
                    text_line(notice.text.clone(), tint),
                    iced::widget::button("关闭")
                        .on_press(Msg::Apps(crate::apps::Message::DismissNotice)),
                ]
                .spacing(12)
                .align_y(iced::Alignment::Center)
                .into(),
            );
        }
        if let Some(reason) = self.apps.store_unavailable_reason() {
            extra_top.push(text_line(
                format!("浏览器数据清理台账不可读：{reason}（不会覆盖原文件）"),
                tokens.red,
            ));
        }
        if self.apps.store_dirty() {
            extra_top.push(text_line(
                format!(
                    "清理意图尚未落盘，重启后可能不会继续：{}",
                    self.apps.store_last_error().unwrap_or("未知写入错误")
                ),
                tokens.gold,
            ));
        }
        if self.apps.store_pending_count() > 0 {
            extra_top.push(text_line(
                format!("浏览器数据清理中：{} 项", self.apps.store_pending_count()),
                tokens.dim,
            ));
        }
        for (id, reason) in self.apps.store_failures() {
            extra_top.push(
                iced::widget::row![
                    text_line(format!("{id} 浏览器数据未删除：{reason}"), tokens.red),
                    iced::widget::button("重试清理")
                        .on_press(Msg::Apps(crate::apps::Message::RetryCleanup(id.to_owned()))),
                ]
                .spacing(8)
                .into(),
            );
        }

        let mut view = bytehost_settings_ui::AppsView::new(
            self.apps.flow(),
            text,
            &settings_apps_install,
            &crate::apps::log_scroll_id,
        );
        view.extra_top = extra_top;
        view.app_notes = Some(&settings_app_notes);
        view.app_leading_actions = Some(&settings_app_leading);
        bytehost_settings_ui::apps::view(view)
    }

    fn usage_view(&self, area: &BodyArea) -> Element<'_, Msg> {
        let tokens = color::current();
        let body: Element<'_, Msg> = match self.usage_layout() {
            UsageLayout::ContentOnly => self
                .usage
                .content_view(self.pane_collapsed(&shell::usage_id())),
            UsageLayout::Collapsed => self.usage.content_view(true),
            // 列表是配对的第一块;"内容在前还是列表在前"由骨架按镜像算好,`pair_view` 直接读。
            UsageLayout::Paired => pair_view(
                area,
                self.usage.list_view(),
                self.usage.content_view(false),
                Msg::Shell(ShellMsg::DividerPress(Divider::Pair(area.side))),
                tokens.bg,
                tokens.panel,
            ),
        };
        container(body)
            .padding(0)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn conversations_view(&self, area: &BodyArea) -> Element<'_, Msg> {
        self.conversations
            .view(self.projects.current_project(), area, &self.agent.shell)
    }

    fn todo_view<'a>(&'a self, area: &BodyArea) -> Element<'a, Msg> {
        let tokens = color::current();
        let collapsed = self.pane_collapsed(&shell::todo_id());
        let (list, content) = self.todo.panes(collapsed);
        let body: Element<'_, Msg> = if collapsed {
            content
        } else {
            pair_view(
                area,
                list,
                content,
                Msg::Shell(ShellMsg::DividerPress(Divider::Pair(area.side))),
                tokens.bg,
                tokens.panel,
            )
        };
        container(body)
            .padding(0)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn project_view(&self, area: &BodyArea) -> Element<'_, Msg> {
        let current = self.projects.current_project();
        // 配对的第一块是项目信息列(D3:列表在左、预览在右)。列宽取骨架算好的 slot 宽度;
        // 列表收起时 `pair_view` 只渲染预览,宽度用整个内容区也无妨。
        let list_w = area.pair.map(|p| p.first.w).unwrap_or(area.rect.w);
        // 整个列表区域接一记"按下":编辑中点到别处就提交(见 `Msg::ProjectPointerDown`)。
        let list: Element<'_, Msg> = iced::widget::mouse_area(self.project.view(
            current,
            Length::Fixed(list_w),
            Border::default(),
        ))
        .on_press(Msg::ProjectPointerDown)
        .into();
        let tokens = color::current();
        let body: Element<'_, Msg> = pair_view(
            area,
            list,
            self.preview_pane(ViewerPanel::Project),
            Msg::Shell(ShellMsg::DividerPress(Divider::Pair(area.side))),
            tokens.panel,
            // 预览区背景与 Dozer 的 `theme::region::preview_pane()` 同值(见 `PreviewDisplay::pane_style`),
            // 分隔线两侧因此是两种底色。
            crate::adapters::preview_display::PreviewDisplay::background(),
        );
        // 删除确认是覆盖在面板上的三选一卡片(库的 `project_delete_card`),有才盖。
        let overlay: Option<Element<'_, Msg>> = current
            .and_then(|p| self.project.delete_card(p.id))
            .map(|card| {
                container(card)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center(Length::Fill)
                    .into()
            });
        match overlay {
            Some(card) => iced::widget::stack![body, card].into(),
            None => body,
        }
    }

    fn files_view(&self, area: &BodyArea) -> Element<'_, Msg> {
        let tokens = color::current();
        let list_w = area.pair.map(|p| p.first.w).unwrap_or(area.rect.w);
        pair_view(
            area,
            self.files.view(Length::Fixed(list_w), Border::default()),
            self.preview_pane(ViewerPanel::Files),
            Msg::Shell(ShellMsg::DividerPress(Divider::Pair(area.side))),
            tokens.panel,
            crate::adapters::preview_display::PreviewDisplay::background(),
        )
    }

    /// Hidden Agent panes, focused conversation search and iced overlays block terminal keys.
    pub(crate) fn agent_keys_blocked(&self) -> bool {
        !self.panel_visible(&shell::agent_id())
            || self
                .conversation_search_project()
                .and_then(|pid| self.conversations.state(pid))
                .is_some_and(|state| state.search_focused() || state.agent_picker_open())
            || self.preview_overlay_open()
            || self.agent.overlay_is_open()
            || self
                .group_chat
                .state(self.projects.current_project_id().unwrap_or_default())
                .is_some_and(|s| s.new_group_dialog_open())
            || self
                .projects
                .current_project()
                .and_then(|p| self.agent.states.get(&p.id))
                .is_some_and(|state| state.pending_close_tab.is_some())
    }

    fn conversation_search_project(&self) -> Option<i64> {
        (self.panel_visible(&shell::conversations_id())
            && !self.pane_collapsed(&shell::conversations_id())
            && self.agent.shell.status == crate::adapters::agent::Status::Ready
            && !self.closing)
            .then(|| self.projects.current_project_id())
            .flatten()
    }

    /// 浏览器面板此刻可见(没收起、没被放大的另一侧盖住)时,它所属的当前项目;否则 `None`。
    fn browser_project(&self) -> Option<i64> {
        (self.panel_visible(&shell::browser_id())
            && !self.pane_collapsed(&shell::browser_id())
            && !self.closing)
            .then(|| self.projects.current_project_id())
            .flatten()
    }

    fn run_conversation_requests(&mut self) -> Task<Msg> {
        #[cfg(target_os = "macos")]
        let mut tasks = vec![];
        for (pid, request) in self.conversations.take_requests() {
            if self.conversation_search_project() != Some(pid)
                || self.conversations.state(pid).is_none()
            {
                continue;
            }
            match request {
                dozer_panel_conversations::adapter::ConversationsRequest::ShowAgentFilter {
                    at,
                    current,
                    present,
                } => {
                    #[cfg(target_os = "macos")]
                    {
                        let items = crate::adapters::native_menu::conversation_filter_items(
                            pid, current, &present,
                        );
                        tasks.push(crate::adapters::native_menu::show_task(
                            self.window,
                            items,
                            at,
                            false,
                        ));
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = (at, current, present);
                        self.show_iced_conversation_filter(pid);
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            Task::batch(tasks)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Task::none()
        }
    }

    #[cfg(any(not(target_os = "macos"), test))]
    fn show_iced_conversation_filter(&mut self, pid: i64) {
        self.dismiss_agent_overflow();
        self.agent.close_picker();
        if let Some(state) = self.agent.states.get_mut(&pid) {
            // A previous overflow can already have dismissed the product picker.
            state.agent_picker_open = false;
        }
        self.conversations.open_agent_filter(pid);
    }

    /// 关闭溢出下拉:产品态清掉,并让库把 `term_tab_overflow_anchor` 也归零。
    fn dismiss_agent_overflow(&mut self) {
        if let Some((pid, _)) = self.agent.overflow {
            let project = self.projects.project_by_id(pid);
            let grid = self.current_agent_grid().unwrap_or((80, 24));
            let _ = self.agent.update(
                pid,
                dozer_panel_agent::update::Message::OverflowDismiss,
                project.as_ref(),
                grid,
            );
        }
        self.agent.overflow = None;
    }

    /// Agent 面板的配对视图:列表(库的 `agent_list`)+ 终端条(库的
    /// `terminal_pane`)。只有守护进程可用且当前项目已有状态时才拼配对;其余
    /// 沿用 S6d-1 的壳(无项目 / 连接中 / 不可用 + 重试)。
    fn agent_view(&self, area: &BodyArea) -> Element<'_, Msg> {
        let Some(project) = self.projects.current_project() else {
            return self.agent.shell.view(false).map(Msg::AgentShell);
        };
        if !self.agent.pair_ready(Some(project.id)) {
            return self.agent.shell.view(true).map(Msg::AgentShell);
        }
        let state = &self.agent.states[&project.id];
        let pid = project.id;
        crate::adapters::agent::set_current_agent_project(pid);
        let block =
            crate::adapters::agent_layout::terminal_block(area.rect, area.collapsed, area.pair);
        let tab_bar_px = crate::adapters::agent_tabs::tab_bar_avail_px(
            block.w,
            byteui::theme::icon_size::scale(),
        );
        let display = crate::adapters::agent_display::AgentDisplay {
            panel: &self.agent,
            pid,
            term_style: &self.term_style,
            locale: crate::settings::language::code(),
            tab_bar_px,
            list_on_left: area.pair.is_some_and(|p| p.first.x <= p.second.x),
        };
        let list_w = area.pair.map(|p| p.first.w).unwrap_or(area.rect.w);
        let no_tasks = &NO_TASKS;
        let list: Element<'_, Msg> = dozer_panel_agent::view::list::agent_list(
            state,
            &display,
            &dozer_panel_agent::card::CardCtx {
                titles: no_tasks,
                project_branch: None,
                project_dirty: false,
            },
            Length::Fixed(list_w),
            Border::default(),
        );
        let term: Element<'_, Msg> = dozer_panel_agent::view::terminal::terminal_pane(
            state,
            &display,
            dozer_panel_agent::display::TerminalSlots {
                floating: None,
                footer: None,
            },
            Length::Fill,
            Border::default(),
        );
        // 输入法:只有终端获得焦点时才包 `ImeSink`(enabled = focus)。
        let term: Element<'_, Msg> = if self.agent.focus {
            let style = self.term_style.clone();
            let (col, row) = state
                .tabs
                .get(state.active)
                .map(|tab| tab.model.cursor())
                .unwrap_or((0, 0));
            let padding = crate::adapters::agent_display::terminal_pane_style().padding;
            let tab_h = crate::adapters::agent_layout::tab_bar_height();
            let cell_w = style.cell_width();
            let line_h = style.line_height_px();
            crate::adapters::agent_ime::ImeSink::new(
                term,
                true,
                move |bounds: iced_core::Rectangle| {
                    iced_core::Rectangle::new(
                        iced_core::Point::new(
                            bounds.x + padding.left + col as f32 * cell_w,
                            bounds.y + padding.top + tab_h + row as f32 * line_h,
                        ),
                        iced_core::Size::new(cell_w, line_h),
                    )
                },
                move |text| Msg::AgentImeCommit(pid, text),
                move |preedit| Msg::AgentPreedit(pid, preedit),
            )
            .into()
        } else {
            term
        };
        let tokens = color::current();
        let body: Element<'_, Msg> = pair_view(
            area,
            list,
            term,
            Msg::Shell(ShellMsg::DividerPress(Divider::Pair(area.side))),
            tokens.bg,
            tokens.term_bg,
        );
        let body = match self.agent.notice.text() {
            Some(notice) => {
                let line: Element<'_, Msg> = row![
                    text(notice.to_owned())
                        .size(byteui::theme::font::caption())
                        .color(tokens.red)
                        .width(Length::Fill),
                    button(text("×").color(tokens.dim)).on_press(Msg::AgentNoticeDismiss),
                ]
                .spacing(8)
                .padding([6, 12])
                .align_y(iced::Alignment::Center)
                .into();
                column![line, body].height(Length::Fill).into()
            }
            None => body,
        };
        // 关页签确认:库的 `close_confirm_spec`(只有 Running/AwaitingInput 才产生)。
        let confirm =
            dozer_panel_agent::picker::close_confirm_spec(state, "en", |m| Msg::Agent(pid, m)).map(
                |spec| {
                    centered_modal(
                        byteui::feedback::dialog::confirm(spec),
                        Msg::Agent(pid, dozer_panel_agent::update::Message::CloseCancel),
                    )
                },
            );
        match confirm {
            Some(card) => iced::widget::stack![body, card].into(),
            None => body,
        }
    }

    /// 回合结束:只在 Project 面板可见、且是当前项目、且状态已存在时刷新记忆。
    fn on_agent_turn_ended(&mut self, pid: i64) {
        if !self.panel_visible(&shell::project_id())
            || self.projects.current_project_id() != Some(pid)
            || !self.project.has_state(pid)
        {
            return;
        }
        if let Some(project) = self.projects.project_by_id(pid) {
            self.project.refresh_memories(&project);
        }
    }

    /// 当前项目的 Agent 终端块矩形(窗口坐标)。Agent 面板不是该侧选中面板时
    /// 没有可测量的配对几何,返回 `None`(沿用上次网格,不发错尺寸)。
    fn current_agent_block(&self) -> Option<Rect> {
        let side = self.shell.side_of(&shell::agent_id())?;
        if self.shell.selected(side) != &shell::agent_id() {
            return None;
        }
        let rects = self.shell.rects(&metrics_from_theme());
        let content = crate::panel_surface::content_rect(
            rects.content(side)?,
            crate::panel_surface::is_maximized(&self.shell, side),
        );
        let pair = shell::pair_rects(&self.shell, side);
        Some(crate::adapters::agent_layout::terminal_block(
            content,
            pane_collapsed_of(&shell::agent_id()),
            pair,
        ))
    }

    /// 当前项目的 Agent 网格(终端块减去内边距与页签条)。
    fn current_agent_grid(&self) -> Option<(u16, u16)> {
        let block = self.current_agent_block()?;
        Some(crate::adapters::agent_layout::grid(
            block,
            &crate::adapters::agent_display::terminal_pane_style(),
            crate::adapters::agent_layout::tab_bar_height(),
            &self.term_style,
        ))
    }

    /// 文件面板的库消息入口。
    ///
    /// 库里有几条消息的 `update` 是 `unreachable!`——它们**必须由宿主拦截**(跨内核边界):
    /// `TreeRowPress` / `TreeDragRelease` / `TreeRowDoubleClick` / `CopyPath` / `TextInputMenuOpen` /
    /// `FileHistoryRollbackPrevious` / `RequestSendToAgentTerminal`。漏一条,用户一点就崩溃
    /// (2026-10-20:单击文件名崩溃,就是 `TreeRowPress` 原样进了库)。这里逐条处理,其余才交给库。
    fn on_files_message(&mut self, message: dozer_panel_files::Message) -> Task<Msg> {
        use dozer_panel_files::Message as F;
        let project_id = self.projects.current_project_id();
        // 菜单锚点用点击时的光标(Dozer 由窗口事件层统一记 `RightClickAt`,Digger 没有)。
        if opens_a_context_menu(&message) {
            let cursor = self.last_cursor;
            let _ = self.files.update(
                F::RightClickAt {
                    x: cursor.x,
                    y: cursor.y,
                },
                project_id,
            );
        }
        match message {
            // 单击(按下):只武装拖拽,不展开 / 不打开;松开时由 `Msg::LeftButton(false)` 收尾,
            // 没越过阈值就是一次单击,只选中。
            F::TreeRowPress { path, is_dir } => {
                self.files.arm_tree_drag(path, is_dir);
                return Task::none();
            }
            // 通常由 `Msg::LeftButton(false)` 直接收尾;这里兜底同一语义。
            F::TreeDragRelease { shift, command } => {
                return self.files.release_tree_drag(shift, command, project_id);
            }
            // 双击:目录展开 / 折叠(同点箭头),文件在预览里打开(D3)。
            F::TreeRowDoubleClick { path, is_dir } => {
                if is_dir {
                    return self.files.update(F::Toggle(path), project_id);
                }
                return self.preview_open(ViewerPanel::Files, &path);
            }
            // 页签右键"关闭":菜单只带路径,按路径找到页签再经库的 `CloseTab` 关掉。
            F::TabContextMenuCloseTab(_, path) => {
                let close = self.files.update(F::ContextMenuClose, project_id);
                if let (Some(pid), Some(preview)) = (project_id, self.preview.as_mut()) {
                    preview.close_file_tab(pid, &path);
                }
                self.sync_preview_context_from_hub();
                return Task::batch([close, self.sync_native()]);
            }
            // 页签右键"从磁盘重新加载":按页签 id 推进它的重载,原生页面随之重建。
            F::TabReloadFromDisk(path) => {
                let close = self.files.update(F::ContextMenuClose, project_id);
                if let (Some(pid), Some(preview)) = (project_id, self.preview.as_mut()) {
                    preview.reload_file_tab(pid, &path);
                }
                return Task::batch([close, self.sync_native()]);
            }
            // 复制路径:写系统剪贴板,再收起右键菜单。
            F::CopyPath(path, kind) => {
                let root = self
                    .projects
                    .current_project()
                    .map(|p| PathBuf::from(&p.path))
                    .unwrap_or_else(|| path.clone());
                let text = dozer_panel_files::fs::path_string(kind, &path, &root);
                let close = self.files.update(F::ContextMenuClose, project_id);
                return Task::batch([iced::clipboard::write(text), close]);
            }
            // Digger 没有这三个能力(能力开关已关 / 没有通用输入框菜单):收到就忽略,绝不进库。
            F::TextInputMenuOpen(_)
            | F::FileHistoryRollbackPrevious(_)
            | F::RequestSendToAgentTerminal { .. } => {
                eprintln!("digger: files 面板消息在 Digger 里不适用,已忽略"); // cli-output
                return Task::none();
            }
            _ => {}
        }
        let writing_target = match &message {
            F::ContextMenuOpen {
                path,
                is_dir: false,
            }
            | F::TabContextMenuOpen { path, .. }
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md")) =>
            {
                Some(path.clone())
            }
            _ => None,
        };
        let task = self.files.update(message, project_id);
        // 库把"只有产品做得到"的事放进队列:右键菜单落到 iced 浮层,
        // 双击文件进预览(D3);选目录暂时无入口(能力已关)。
        let _ = self.files.take_requests();
        let mut task = task;
        // macOS:库要弹的菜单走原生 NSMenu(阻塞等用户选择,选中后把消息投回来)。原生菜单是
        // 真窗口层级,浮在 wry 页面之上,弹出时不用把文件内容藏起来。
        #[cfg(target_os = "macos")]
        {
            task = Task::batch([task, self.show_native_files_menus(writing_target)]);
        }
        for request in self.files.take_host_requests() {
            if let Some(path) = crate::adapters::files::FilesPanel::open_path(&request) {
                task = Task::batch([task, self.preview_open(ViewerPanel::Files, path)]);
            }
            let _ = self.files.handle_host_request(&request);
        }
        // Digger 一期无 Toast:提示落到 stderr,不静默吞掉。
        for notice in self.files.take_notices() {
            eprintln!(
                "digger: files 面板/{:?}: {}",
                notice.level, notice.text.fallback
            ); // cli-output
        }
        task
    }

    /// 把当前项目 Files 面板的活动页签上下文推给 `diggerd`。
    /// `immediate` 为假时走 250ms 防抖(库用 `Effect::ContextChanged` 指定)。
    fn sync_preview_context(&mut self, immediate: bool) {
        let Some(project) = self.projects.current_project().cloned() else {
            return;
        };
        self.preview_project.store(project.id, Ordering::SeqCst);
        let context = self
            .preview
            .as_ref()
            .and_then(|hub| hub.state(ViewerPanel::Files, project.id))
            .and_then(|state| dozer_panel_preview::build_preview_context(&state.pane, now_ms()));
        if let Some(bridge) = &self.preview_bridge {
            bridge.push(project.id, context, if immediate { 0 } else { 250 });
        }
    }

    /// 排空库排出的"该推上下文了"标记。
    fn sync_preview_context_from_hub(&mut self) {
        let push = self
            .preview
            .as_mut()
            .and_then(|hub| hub.take_context_push());
        if let Some(immediate) = push {
            self.sync_preview_context(immediate);
        }
    }

    /// 启动 Agent 预览命令轮询(幂等;在 `diggerd` 就绪后调用)。
    fn start_preview_poller(&mut self) {
        let Some(bridge) = self.preview_bridge.clone() else {
            return;
        };
        let tx = self.preview_cmds_tx.clone();
        bridge.spawn_poller(
            Arc::clone(&self.preview_project),
            Arc::clone(&self.preview_poller_started),
            move |pid, commands| {
                let _ = tx.send((pid, commands));
            },
        );
    }

    /// 取走预览命令回投接收端(只能一次,`boot` 接成 iced 流)。
    pub fn take_preview_cmds_receiver(
        &self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<PreviewCommands>> {
        self.preview_cmds_rx
            .lock()
            .ok()
            .and_then(|mut rx| rx.take())
    }

    /// D3:在右半边的预览里打开一个路径(文件树双击 / Project 文档链接)。
    /// 没有当前项目时什么都不做(预览本来就按项目存)。
    /// macOS:Agent 页签溢出下拉的原生菜单,出现在点击处(光标在溢出按钮上)。选中走
    /// `SelectTabNoDrag`:从菜单选的不是"按下页签",不能武装拖拽——菜单吞掉了鼠标松开事件,
    /// 拖拽状态会一直挂着,之后鼠标扫过页签就会被换位。
    #[cfg(target_os = "macos")]
    fn show_native_agent_overflow(&mut self, pid: i64) -> Task<Msg> {
        if !self.projects.open_ids().contains(&pid) {
            return Task::none();
        }
        let entries = self.agent.overflow_entries(pid);
        if entries.is_empty() {
            return Task::none();
        }
        let at = (self.last_cursor.x, self.last_cursor.y);
        let items = crate::adapters::native_menu::tab_overflow_items(&entries, move |index| {
            Msg::Agent(
                pid,
                dozer_panel_agent::update::Message::SelectTabNoDrag(index),
            )
        });
        crate::adapters::native_menu::show_task(self.window, items, at, false)
    }

    /// macOS:预览页签溢出下拉的原生菜单。菜单出现在点击处(光标在溢出按钮上)。
    #[cfg(target_os = "macos")]
    fn show_native_preview_overflow(
        &mut self,
        panel: ViewerPanel,
        project_id: i64,
        epoch: u64,
    ) -> Task<Msg> {
        let Some(preview) = self
            .preview
            .as_ref()
            .filter(|p| p.accepts(project_id, epoch))
        else {
            return Task::none();
        };
        let entries = preview.overflow_entries(panel, project_id);
        if entries.is_empty() {
            return Task::none();
        }
        let at = (self.last_cursor.x, self.last_cursor.y);
        let items = crate::adapters::native_menu::tab_overflow_items(&entries, move |index| {
            Msg::Preview(
                panel,
                project_id,
                epoch,
                dozer_panel_preview::Message::SelectTab(index),
            )
        });
        crate::adapters::native_menu::show_task(self.window, items, at, false)
    }

    /// macOS:逐条弹出库排出的原生菜单,选中项作为 `Msg::Files` 投回。`show` 同步阻塞到用户
    /// 选完(Dozer 同样如此);窗口还没就绪时 `show_task` 返回 `Task::none`,什么也不发生。
    #[cfg(target_os = "macos")]
    fn show_native_files_menus(&mut self, writing_target: Option<PathBuf>) -> Task<Msg> {
        let mut tasks = Vec::new();
        for (items, at) in self.files.take_menu_requests() {
            let items = items
                .into_iter()
                .map(|item| match item {
                    dozer_panel_files::menu::MenuItem::Entry {
                        icon,
                        label,
                        enabled,
                        msg,
                    } => dozer_panel_files::menu::MenuItem::Entry {
                        icon,
                        label,
                        enabled,
                        msg: Msg::Files(msg),
                    },
                    dozer_panel_files::menu::MenuItem::Separator => {
                        dozer_panel_files::menu::MenuItem::Separator
                    }
                })
                .collect();
            let mut native = crate::adapters::native_menu::to_native_items(items);
            if let (Some(path), Some(pid)) = (&writing_target, self.projects.current_project_id()) {
                native.push(byteui::native_menu::Item::Separator);
                native.push(byteui::native_menu::Item::Entry {
                    icon: None,
                    icon_color: None,
                    label: "在写字台编辑".into(),
                    color: byteui::theme::color::current().body,
                    enabled: true,
                    msg: Msg::EditWritingFile(pid, path.clone()),
                });
            }
            tasks.push(crate::adapters::native_menu::show_task(
                self.window,
                native,
                at,
                true,
            ));
        }
        Task::batch(tasks)
    }

    /// 某个预览面板此刻的页签数(没有状态时为 `None`)。
    fn preview_tab_count(&self, panel: ViewerPanel, project_id: i64) -> Option<usize> {
        self.preview
            .as_ref()
            .and_then(|p| p.state(panel, project_id))
            .map(|state| state.pane.tabs().len())
    }

    fn preview_open(&mut self, panel: ViewerPanel, path: &Path) -> Task<Msg> {
        let Some(project) = self.projects.current_project().cloned() else {
            return Task::none();
        };
        if let Some(preview) = self.preview.as_mut() {
            preview.open(panel, &project, path.to_path_buf(), None);
        }
        self.sync_preview_context_from_hub();
        self.sync_preview_context(true);
        self.sync_native()
    }

    /// 配对第二块:预览面板本体(库的 `view::pane`)。没有当前项目 / 预览层还没装上时
    /// 给一块空面板,配对几何不变。
    fn preview_pane<'a>(&'a self, panel: ViewerPanel) -> Element<'a, Msg> {
        let (Some(preview), Some(current)) =
            (self.preview.as_ref(), self.projects.current_project())
        else {
            return iced::widget::Space::new().into();
        };
        let Some(state) = preview.state(panel, current.id) else {
            return iced::widget::Space::new().into();
        };
        // N1b:展示上下文每帧原地更新(见 `preview_displays` 字段),不再泄漏。
        // 项目 id 每次写入,避免把旧项目固化进去(G-C2)。
        // `preview_pane` 只被 Files / Project 两个面板调用(见 `view`),
        // 其它面板落到 0 槽也不会有调用者读到。
        let slot = if panel == ViewerPanel::Project { 0 } else { 1 };
        let epoch = preview.epoch();
        let mut display = preview_display(preview.tab_bar_px(panel), current.id, epoch);
        display.hover = self.preview_hover.current();
        self.preview_displays[slot].set(display);
        // SAFETY: 见 `preview_displays` 字段说明——槽位在壳的生命周期内地址
        // 固定,里面是 `Copy` 的纯数据;内容在本帧内不会再被写。
        let display: &'a crate::adapters::preview_display::PreviewDisplay<'a> =
            unsafe { &*self.preview_displays[slot].as_ptr() };
        crate::adapters::preview_display::pane(display, state, panel, current, Length::Fill)
    }

    fn markdown_view(&self) -> Element<'_, Msg> {
        // 条在上;下面留空,原生 webview 由 `sync_native` 摆在条的下方。
        column![
            self.markdown.view().map(Msg::Markdown),
            iced::widget::Space::new().height(Length::Fill)
        ]
        .into()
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

    pub fn usage_ready(&self) -> bool {
        self.usage.native.is_ready()
    }

    pub fn usage_last_probe(&self) -> Option<crate::adapters::usage_native::Probe> {
        self.usage.native.last_probe()
    }

    pub fn usage_probe(&self, id: window::Id) -> Task<Msg> {
        self.usage.native.probe(id).map(Msg::NativeUsage)
    }
}

/// 顶栏三个槽位:标题只是展示;页签行与"＋"由项目注册表状态(`projects`)画。
fn daemon_ensure_task() -> Task<Msg> {
    daemon_ensure_shell_task().map(Msg::AgentShell)
}

/// 同上,但给 `AgentShell::update` 的重试回调用(它只认壳消息)。
fn daemon_ensure_shell_task() -> Task<crate::adapters::agent::AgentShellMsg> {
    Task::perform(
        async {
            let daemon = crate::daemon::Daemon::new();
            daemon.ensure().await.map_err(|e| e.to_string())
        },
        crate::adapters::agent::AgentShellMsg::Ensured,
    )
}

/// Agent 卡片"当前工作内容"的反查源:Digger 一期没有待办派发记录。
struct NoTasks;

/// 静态实例:库的 `CardCtx` 借 `'a`,返回的元素不能引用函数栈上的临时值。
static NO_TASKS: NoTasks = NoTasks;

impl dozer_panel_agent::adapter::TaskTitleSource for NoTasks {
    fn task_title_for_session(&self, _session_id: &str) -> Option<String> {
        None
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
        shell::meta(panel)
    }

    fn rules(&self, panel: &PanelId) -> Option<PanelRules> {
        shell::rules(panel)
    }

    fn body<'a>(&'a self, panel: &PanelId, area: &BodyArea) -> El<'a, Msg> {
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
            "digger.browser" => self.browser.view(self.projects.current_project(), area),
            _ => column![].into(),
        };
        crate::panel_surface::wrap(
            content,
            maximized,
            self.shell.active_zone() == Some(area.side),
        )
    }

    fn top_bar<'a>(&'a self) -> TopBarSlots<'a, Msg> {
        top_bar_slots(&self.projects, self.settings_button_hovered)
    }

    fn footbar<'a>(&'a self) -> El<'a, Msg> {
        // 底栏占位槽:S1 里没有内容,但高度与 Dozer 一致,窗口结构不变。
        iced::widget::Space::new().into()
    }

    fn on_top_bar_double_click(&self) -> Msg {
        Msg::ZoomToggle
    }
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
            Msg::WindowReady(id, size) => {
                self.window = Some(id);
                crate::set_main_window(Some(id));
                self.window_minimized = false;
                let resized = self.on_shell(ShellMsg::Resized {
                    w: size.width,
                    h: size.height,
                });
                // macOS:全屏期间把红绿灯临时挂到内容视图(原生全屏不绘制标题栏,红绿灯会跟着移出窗口)。
                #[cfg(target_os = "macos")]
                let guard = window::run(id, |w| {
                    // 顶栏拖窗保护:悬停页签/"＋"时 (`projects` 里的悬停状态) 放行按下给 iced,
                    // 悬停在空白顶栏时保留原生拖窗。
                    bytehost_chrome::platform_macos::install_topbar_drag_guard(w);
                    bytehost_chrome::platform_macos::install_fullscreen_guard(w);
                    crate::adapters::traffic_lights::install(w)
                })
                .discard();
                #[cfg(not(target_os = "macos"))]
                let guard = Task::none();
                let query = self.query_window_state();
                let settings_test = if crate::settings::presentation::selftest_enabled() {
                    Task::done(Msg::Settings(crate::settings::Message::Open(None)))
                } else {
                    Task::none()
                };
                Task::batch([resized, guard, query, settings_test])
            }
            Msg::SettingsButtonHover(hovered) => {
                self.settings_button_hovered = hovered;
                Task::none()
            }
            Msg::WindowAnimationFocus(id, focused) => {
                if self.window == Some(id) && !self.closing {
                    self.animation_focused = focused;
                    if !focused {
                        self.settings_button_hovered = false;
                    }
                    Task::batch([self.restyle_window(), self.query_window_state()])
                } else {
                    Task::none()
                }
            }
            Msg::WindowStateRefresh(id) => {
                if self.window == Some(id) && !self.closing {
                    Task::batch([
                        self.restyle_window(),
                        self.query_window_state(),
                        self.sync_settings_overlay(),
                    ])
                } else {
                    Task::none()
                }
            }
            Msg::WindowStateSample {
                id,
                request,
                minimized,
                size,
            } => {
                if self.closing || self.window != Some(id) || request != self.window_state_request {
                    return Task::none();
                }
                if let Some(minimized) = minimized {
                    self.window_minimized = minimized;
                }
                if let Some(size) = size.filter(|s| (s.width, s.height) != self.shell.window()) {
                    self.on_shell(ShellMsg::Resized {
                        w: size.width,
                        h: size.height,
                    })
                } else {
                    Task::none()
                }
            }
            Msg::Shell(m) => {
                let resized = matches!(m, ShellMsg::Resized { .. });
                let task = self.on_shell(m);
                if resized {
                    Task::batch([
                        task,
                        self.query_window_state(),
                        self.sync_settings_overlay(),
                    ])
                } else {
                    task
                }
            }
            Msg::AgentShell(m) => {
                let was_ready = self.agent.shell.status == crate::adapters::agent::Status::Ready;
                let task = self
                    .agent
                    .shell
                    .update(m, daemon_ensure_shell_task)
                    .map(Msg::AgentShell);
                // 守护进程刚就绪:补推一次当前上下文(启动早期那次可能连不上),
                // 并启动命令轮询。
                if !was_ready && self.agent.shell.status == crate::adapters::agent::Status::Ready {
                    self.sync_preview_context(true);
                    self.start_preview_poller();
                }
                // Agent 面板若已可见,补一次懒启动(启动时它可能先于 `Ensured`
                // 变成可见,那一次什么都没启动)。
                let mut enter = Task::none();
                if self.agent.shell.status == crate::adapters::agent::Status::Ready
                    && self.panel_visible(&shell::agent_id())
                    && let Some(project) = self.projects.current_project().cloned()
                {
                    let grid = self.current_agent_grid().unwrap_or((80, 24));
                    enter = self.agent.ensure_started(&project, grid);
                }
                let conversations = if !was_ready
                    && self.agent.shell.status == crate::adapters::agent::Status::Ready
                    && self.panel_visible(&shell::conversations_id())
                {
                    self.activate_conversations_panel()
                } else {
                    Task::none()
                };
                let group_chat = if !was_ready
                    && self.agent.shell.status == crate::adapters::agent::Status::Ready
                    && self.panel_visible(&shell::group_chat_id())
                {
                    self.activate_group_chat_panel()
                } else {
                    Task::none()
                };
                Task::batch([task, enter, conversations, group_chat])
            }
            Msg::Agent(pid, m) => {
                if matches!(
                    m,
                    dozer_panel_agent::update::Message::PickerToggle
                        | dozer_panel_agent::update::Message::OverflowToggle { .. }
                ) {
                    self.conversations.close_agent_filters();
                }
                // macOS:Agent 页签溢出下拉走原生菜单(与预览页签一致)。库发的锚点是 `(0, 0)`。
                #[cfg(target_os = "macos")]
                if matches!(m, dozer_panel_agent::update::Message::OverflowToggle { .. }) {
                    return self.show_native_agent_overflow(pid);
                }
                let project = self.projects.project_by_id(pid);
                // 项目页签已关:迟到的 Agent 消息一律丢弃。
                let project = project.filter(|p| self.projects.open_ids().contains(&p.id));
                let grid = self.current_agent_grid().unwrap_or((80, 24));
                self.agent.update(pid, m, project.as_ref(), grid)
            }
            Msg::AgentRestored(pid, payload) => {
                let sessions = payload
                    .lock()
                    .ok()
                    .and_then(|mut s| s.take())
                    .unwrap_or_default();
                let project = self
                    .projects
                    .project_by_id(pid)
                    .filter(|p| self.projects.open_ids().contains(&p.id));
                let grid = self.current_agent_grid().unwrap_or((80, 24));
                self.agent
                    .on_restored(pid, project.as_ref(), sessions, grid)
            }
            Msg::AgentNoticeDismiss => {
                self.agent.dismiss_notice();
                Task::none()
            }
            Msg::AgentPickerClose => {
                self.agent.close_picker();
                Task::none()
            }
            Msg::AgentKey(event) => {
                if self.agent_keys_blocked() {
                    return Task::none();
                }
                let visible = self.panel_visible(&shell::agent_id());
                let project = self.projects.current_project();
                self.agent.on_key(&event, visible, project, self.closing)
            }
            Msg::AgentPointer(point) => {
                self.agent.on_pointer(point);
                Task::none()
            }
            Msg::AgentDrop(path) => {
                let visible = self.panel_visible(&shell::agent_id());
                let project = self.projects.current_project();
                self.agent.on_drop(&path, visible, project)
            }
            Msg::AgentPaste(pid, text) => {
                let project = self
                    .projects
                    .project_by_id(pid)
                    .filter(|p| self.projects.open_ids().contains(&p.id));
                self.agent.paste(pid, text, project.as_ref())
            }
            Msg::AgentPreedit(pid, preedit) => {
                let current = self.projects.current_project_id();
                self.agent.set_preedit(pid, preedit, current);
                Task::none()
            }
            Msg::AgentImeCommit(pid, text) => {
                let project = self
                    .projects
                    .project_by_id(pid)
                    .filter(|p| self.projects.open_ids().contains(&p.id));
                self.agent.commit_ime(pid, &text, project.as_ref())
            }
            Msg::AgentCursor(point) => {
                self.last_cursor = point;
                self.agent.set_cursor(point);
                Task::none()
            }
            Msg::AgentCursorLeft => {
                self.agent.clear_hover();
                self.agent.clear_drag();
                // 光标离开窗口 / 窗口失焦:没有 leave 事件可等,预览页签的悬停也一并清掉。
                self.preview_hover.clear();
                Task::none()
            }
            Msg::PreviewHover(panel, hover, entered) => {
                self.preview_hover
                    .on_hover((panel, hover), entered, std::time::Instant::now());
                Task::none()
            }
            Msg::AgentTabHover(pid, index) => {
                if self.agent.is_dragging() && self.projects.current_project_id() == Some(pid) {
                    let _ = self.agent.on_drag_move(pid, index);
                }
                Task::none()
            }
            Msg::AgentPointerRelease => {
                self.agent.on_pointer_released();
                Task::none()
            }
            Msg::AgentOverflowDismiss => {
                self.dismiss_agent_overflow();
                Task::none()
            }
            Msg::AgentEscape => {
                let pid = self.projects.current_project_id();
                let grid = self.current_agent_grid().unwrap_or((80, 24));
                let project = pid.and_then(|pid| self.projects.project_by_id(pid));
                if self.agent.confirm_is_open(pid) {
                    if let Some(pid) = pid {
                        let _ = self.agent.update(
                            pid,
                            dozer_panel_agent::update::Message::CloseCancel,
                            project.as_ref(),
                            grid,
                        );
                    }
                } else if self.agent.picker.is_some() {
                    self.agent.close_picker();
                } else {
                    self.dismiss_agent_overflow();
                }
                Task::none()
            }
            Msg::ZoomToggle => self
                .window
                .map(window::toggle_maximize)
                .unwrap_or_else(Task::none),
            Msg::Apps(crate::apps::Message::OpenSettings) => {
                self.open_settings(Some(crate::settings::apps_page_id()))
            }
            Msg::Apps(m) => {
                let task = self.apps.update(m).map(Msg::Apps);
                let finish = if self.closing {
                    self.finish_shutdown_if_safe()
                } else {
                    Task::none()
                };
                Task::batch([task, finish])
            }
            Msg::Usage(m) => {
                // 库的 `update` 对这两条是 `unreachable!`(它们必须由宿主拦截):折叠转给骨架,悬停无事可做。
                match m {
                    dozer_panel_usage::Message::ToggleListCollapse => {
                        return self.on_shell(ShellMsg::TogglePane(shell::usage_id()));
                    }
                    dozer_panel_usage::Message::CollapseHover(_) => return Task::none(),
                    m => self.usage.update(m),
                }
                self.drain_usage_notices();
                Task::none()
            }
            Msg::UsageResult(result) => {
                // 旧 scope / 旧 epoch 的回包在这里被丢弃,不触碰 rows / loading /
                // 通知,也不进入共享 update。
                if self.usage.apply_result(result) {
                    self.drain_usage_notices();
                }
                Task::none()
            }
            Msg::Tick => {
                // 悬停提示到期:消息本身会触发重绘(`tooltip_deadline` 只用于判断)。
                let _tooltip_due = self
                    .agent
                    .tooltip_deadline()
                    .is_some_and(|deadline| std::time::Instant::now() >= deadline);
                let apps = self.apps.update(crate::apps::Message::Tick).map(Msg::Apps);
                Task::batch([
                    apps,
                    self.query_window_state(),
                    self.markdown.maintenance().map(Msg::Markdown),
                ])
            }
            Msg::NativeUsage(event) => {
                self.usage.native.update(event);
                Task::none()
            }
            Msg::Conversations(pid, message) => {
                let pid = message.result_project().unwrap_or(pid);
                let project = self
                    .projects
                    .open_ids()
                    .contains(&pid)
                    .then(|| self.projects.project_by_id(pid))
                    .flatten();
                let task = self.conversations.update(pid, message, project.as_ref());
                let requests = self.run_conversation_requests();
                Task::batch([task, requests])
            }
            Msg::ConversationsSearchEdit(pid, edit) => {
                let project = self
                    .projects
                    .open_ids()
                    .contains(&pid)
                    .then(|| self.projects.project_by_id(pid))
                    .flatten();
                self.conversations.search_edit(pid, edit, project.as_ref())
            }
            Msg::ConversationsImport(pid, event) => {
                if matches!(
                    event,
                    crate::adapters::conversations_import::ImportEvent::Start
                ) && self.projects.current_project_id() != Some(pid)
                {
                    return Task::none();
                }
                let project = self
                    .projects
                    .open_ids()
                    .contains(&pid)
                    .then(|| self.projects.project_by_id(pid))
                    .flatten();
                self.conversations.update_import(
                    pid,
                    event,
                    project.as_ref(),
                    self.agent.shell.status == crate::adapters::agent::Status::Ready,
                    self.closing,
                )
            }
            Msg::ReviewNative(event) => {
                let project = self.projects.current_project();
                self.conversations.update_native(event, project)
            }
            Msg::ConversationsNoticeDismiss => {
                self.conversations.dismiss_notice();
                Task::none()
            }
            Msg::GroupChat(message) => {
                if matches!(
                    message,
                    dozer_panel_group_chat::Message::NewGroupDialogToggle(_)
                ) {
                    self.agent.close_picker();
                }
                let open = self.projects.open_ids().to_vec();
                self.group_chat.update(message, |pid| open.contains(&pid))
            }
            Msg::GroupChatNoticeDismiss => {
                self.group_chat.dismiss_notice();
                Task::none()
            }
            Msg::GroupChatRetry => {
                self.group_chat.retry_page();
                Task::none()
            }
            Msg::GroupChatNative(event) => {
                let (task, show_todo) = self.group_chat.update_native(event);
                if show_todo {
                    return Task::batch([
                        task,
                        self.on_shell(ShellMsg::ShowPanel(shell::todo_id())),
                    ]);
                }
                task
            }
            Msg::GroupChatTick => {
                self.group_chat.tick(
                    std::time::Instant::now(),
                    self.panel_visible(&shell::group_chat_id()),
                );
                Task::none()
            }
            Msg::Todo(message) => {
                for effect in self.todo.update(message) {
                    match effect {
                        crate::adapters::todo::TodoEffect::ToggleListCollapse => {
                            return self.on_shell(ShellMsg::TogglePane(shell::todo_id()));
                        }
                        crate::adapters::todo::TodoEffect::AssignAgent { todo_id, agent } => {
                            self.todo.assign_agent(todo_id, agent);
                        }
                    }
                }
                for (level, text) in self.todo.take_notices() {
                    eprintln!("digger: todo 面板/{level}: {text}"); // cli-output
                }
                for text in self.todo.take_diagnostics() {
                    eprintln!("digger: todo 面板诊断: {text}"); // cli-output
                }
                Task::none()
            }
            Msg::NativeTodo(event) => {
                let Some(event) = self.todo.native.update(event) else {
                    return Task::none();
                };
                for effect in self.todo.handle_webview_event(event) {
                    match effect {
                        crate::adapters::todo::TodoEffect::ToggleListCollapse => {
                            return self.on_shell(ShellMsg::TogglePane(shell::todo_id()));
                        }
                        crate::adapters::todo::TodoEffect::AssignAgent { todo_id, agent } => {
                            self.todo.assign_agent(todo_id, agent);
                        }
                    }
                }
                self.sync_native()
            }
            Msg::TodoPoll => {
                self.todo.poll(std::time::Instant::now());
                Task::none()
            }
            Msg::Files(m) => self.on_files_message(m),
            Msg::LeftButton(down) => {
                self.left_down = down;
                if !down && self.files.tree_drag_active() {
                    let project_id = self.projects.current_project_id();
                    let (shift, command) = (self.modifiers.shift(), self.modifiers.command());
                    return self.files.release_tree_drag(shift, command, project_id);
                }
                Task::none()
            }
            Msg::Modifiers(modifiers) => {
                self.modifiers = modifiers;
                Task::none()
            }
            Msg::FilesMenuDismiss => {
                let project_id = self.projects.current_project_id();
                self.files.dismiss(project_id)
            }
            Msg::FilesFsChanged(change) => {
                if Some(change.project_id) == self.projects.current_project_id() {
                    if change.refs_changed {
                        self.reconcile_git_mode();
                    }
                    self.files.fs_changed(&change)
                } else {
                    Task::none()
                }
            }
            Msg::GitRuntime(event) => {
                self.on_git_runtime(event);
                Task::none()
            }
            Msg::GitSubscribed(project_id, request, token) => {
                if self.projects.current_project_id() == Some(project_id)
                    && self.git_project == Some(project_id)
                    && self.git_request == request
                {
                    if let Some(runtime) = &self.git_runtime {
                        runtime.set_active(&token, true);
                        // 首次快照可能早于 ready 被丢弃;确认后补一次。
                        runtime.refresh_manual(&token);
                    }
                    self.git_token = Some(token);
                } else if let Some(runtime) = &self.git_runtime {
                    runtime.unsubscribe(&token);
                }
                Task::none()
            }
            Msg::FilesTreeRefresh(project_id, owner, generation, snapshots) => {
                if self.projects.current_project_id() == Some(project_id)
                    && let Some(next) = self.files.apply_tree_refresh(owner, generation, snapshots)
                {
                    self.spawn_files_tree_refresh(next);
                }
                Task::none()
            }
            Msg::Markdown(crate::markdown::Message::HostTransitionReady(token, result)) => {
                if !self
                    .pending_writing_transition
                    .as_ref()
                    .is_some_and(|(expected, _)| *expected == token)
                {
                    return Task::none();
                }
                let (_, message) = self.pending_writing_transition.take().unwrap();
                if result.is_err() {
                    return Task::none();
                }
                self.writing_transition_permit = true;
                let action = Product::update(self, HostMessage::Product(*message));
                self.writing_transition_permit = false;
                Task::batch([
                    action,
                    self.markdown.release_transition().map(Msg::Markdown),
                ])
            }
            Msg::EditWritingFile(pid, path) => {
                if self.projects.current_project_id() != Some(pid) {
                    return Task::none();
                }
                let Some(project) = self.projects.current_project() else {
                    return Task::none();
                };
                if !path.starts_with(Path::new(&project.path))
                    || !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                {
                    return Task::none();
                }
                let show = self.on_shell(ShellMsg::ShowPanel(shell::markdown_id()));
                let open = self
                    .markdown
                    .update(crate::markdown::Message::OpenFile(path))
                    .map(Msg::Markdown);
                Task::batch([show, open])
            }
            Msg::Markdown(m) => {
                let task = self.markdown.update(m).map(Msg::Markdown);
                if self.markdown.has_transition_choice() {
                    Task::batch([
                        task,
                        self.on_shell(ShellMsg::ShowPanel(shell::markdown_id())),
                    ])
                } else {
                    task
                }
            }
            Msg::Projects(m) => {
                // 打开/切换项目:若「项目」面板此刻就在眼前,立刻把它切到新项目
                // (否则要等下一次切入才拉数据——用户刚打开的项目看着是空的)。
                let before = self.projects.current_project_id();
                let open_before: Vec<i64> = self.projects.open_ids().to_vec();
                let task = self.projects.update(m).map(Msg::Projects);
                // 消失的项目页签:abort 转发并 kill 该项目全部会话(会话语义同 Dozer)。
                self.close_agent_for(&open_before);
                for id in open_before
                    .iter()
                    .filter(|id| !self.projects.open_ids().contains(id))
                {
                    self.conversations.close_project(*id);
                    self.browser.close_project(*id);
                    self.group_chat.close_project(*id);
                }
                if before != self.projects.current_project_id() {
                    self.agent.reset_input_state();
                }
                self.on_current_project_changed(before, true);
                // 切到已开项目且 Agent 面板仍可见:恢复它的会话(同一项目只启动一次)。
                let mut enter = Task::none();
                if self.panel_visible(&shell::agent_id())
                    && let Some(project) = self.projects.current_project().cloned()
                {
                    let grid = self.current_agent_grid().unwrap_or((80, 24));
                    enter = self.agent.ensure_started(&project, grid);
                }
                let conversations = if self.panel_visible(&shell::conversations_id())
                    && self
                        .projects
                        .current_project_id()
                        .is_some_and(|id| self.conversations.state(id).is_none())
                {
                    self.activate_conversations_panel()
                } else {
                    Task::none()
                };
                Task::batch([task, enter, conversations])
            }
            Msg::ConversationSearchFocusFrame(pid) => {
                if self.conversation_search_project() != Some(pid)
                    || self.conversations.state(pid).is_none()
                {
                    return Task::none();
                }
                let token = self
                    .conversations
                    .state(pid)
                    .unwrap()
                    .requests
                    .begin(Some(pid), "host-search-focus");
                iced::widget::operation::is_focused(
                    dozer_panel_conversations::view::conversation_search_field_id(),
                )
                .map(move |focused| Msg::ConversationSearchFocused(pid, token.clone(), focused))
            }
            Msg::ConversationSearchFocused(pid, token, focused) => {
                let active = self.conversation_search_project();
                self.conversations.reset_inactive_focus(active);
                if active == Some(pid)
                    && self.projects.open_ids().contains(&pid)
                    && self
                        .conversations
                        .state(pid)
                        .is_some_and(|state| state.requests.accepts(&token))
                {
                    self.conversations.set_search_focused(pid, focused);
                }
                Task::none()
            }
            Msg::Browser(pid, message) => {
                let pid = message.result_project().unwrap_or(pid);
                let project = self
                    .projects
                    .open_ids()
                    .contains(&pid)
                    .then(|| self.projects.project_by_id(pid))
                    .flatten();
                let task = self.browser.update(pid, message, project.as_ref());
                Task::batch([task, self.sync_native()])
            }
            Msg::BrowserNative(event) => {
                let projects = &self.projects;
                let task = self.browser.update_native(event, |pid| {
                    projects
                        .open_ids()
                        .contains(&pid)
                        .then(|| projects.project_by_id(pid))
                        .flatten()
                });
                Task::batch([task, self.sync_native()])
            }
            Msg::BrowserFindShortcut => {
                if let Some(pid) = self.browser_project() {
                    self.browser.open_find(pid);
                }
                self.sync_native()
            }
            Msg::BrowserNoticeDismiss => {
                self.browser.dismiss_notice();
                self.sync_native()
            }
            Msg::BrowserAddrEdit(pid, edit) => {
                let project = self
                    .projects
                    .open_ids()
                    .contains(&pid)
                    .then(|| self.projects.project_by_id(pid))
                    .flatten();
                let task = self.browser.addr_edit(pid, edit, project.as_ref());
                Task::batch([task, self.sync_native()])
            }
            Msg::BrowserFocusFrame(pid) => {
                if self.browser_project() != Some(pid) {
                    return Task::none();
                }
                // 同一个 16ms 探针顺带检查"导航迟迟没有开始"(池只在这里被问,面板不可见时不问)。
                self.browser.native.poll_stalled();
                self.browser.focus_frame(pid)
            }
            Msg::BrowserAddrFocused(pid, token, focused) => {
                let active = self.browser_project();
                self.browser.reset_inactive_focus(active);
                if active == Some(pid) && self.projects.open_ids().contains(&pid) {
                    self.browser.on_addr_focused(pid, token, focused)
                } else {
                    Task::none()
                }
            }
            Msg::ProjectFocusFrame(id) => {
                let Some(project) = self
                    .projects
                    .current_project()
                    .filter(|p| p.id == id)
                    .cloned()
                else {
                    return Task::none();
                };
                // 库在 `view` 之后把 `text_input` 的真焦点态写进全局锁,这里取走并记账;
                // 从真变假那一刻提交改名/描述(与 Dozer 的 `set_project_name_focused` 同义)。
                let now = dozer_panel_project::take_name_edit_focused();
                let was = self.project.name_edit_was_focused(project.id);
                self.project.set_name_edit_focused(project.id, now);
                if was && !now {
                    self.project.blur_editors(&project);
                }
                Task::none()
            }
            Msg::Project(m) => {
                // 改名结果自带项目 id(不是异步 token):不依赖"当前聚焦项目",也不要求它还是当前页签。
                if let dozer_panel_project::Message::NameRenamed(id, Ok(updated)) = &m {
                    let same = self.project.focused_project() == Some(*id);
                    self.projects.replace_registered(updated.clone());
                    if same && self.panel_visible(&shell::project_id()) {
                        self.activate_project_panel();
                    }
                    return Task::none();
                }
                let Some(project) = self.project.resolve_project(&m).and_then(|id| {
                    self.projects
                        .current_project()
                        .filter(|p| p.id == id)
                        .cloned()
                }) else {
                    return Task::none();
                };
                use dozer_panel_project::Message as PM;
                match m {
                    // 悬停动画:Digger 不挂 hover 动画表,按"未悬停"画,消息直接丢掉。
                    PM::ToolbarHover(..) => {}
                    // 文本编辑框的复制/粘贴菜单:一期不做(与其它面板一致)。
                    PM::TextInputMenuOpen(..) => {}
                    // D3:项目文档链接在右半边的预览里打开(预览失败仍可用系统应用打开)。
                    PM::OpenLink(path) => return self.preview_open(ViewerPanel::Project, &path),
                    // 右键菜单:一期只有"移除",不做浮层,直接落到库的 `LinkRemove`。
                    PM::LinkContextMenu { target, index } => self
                        .project
                        .update(Some(&project), PM::LinkRemove { target, index }),
                    PM::RepairProject => self.project.repair(&project),
                    PM::DeleteProjectConfirm => {
                        self.project_delete_confirm(&project);
                        return Task::none();
                    }
                    PM::Pick(target) => {
                        return Task::perform(
                            async move {
                                let picked = rfd::AsyncFileDialog::new()
                                    .set_title("选择项目文档")
                                    .set_directory(&project.path)
                                    .pick_file()
                                    .await
                                    .map(|h| h.path().to_path_buf());
                                Msg::ProjectLinkPicked(target, picked)
                            },
                            |m| m,
                        );
                    }
                    m => self.project.update(Some(&project), m),
                }
                self.flush_project_notices();
                Task::none()
            }
            Msg::ProjectLinkPicked(target, Some(path)) => {
                let Some(project) = self.projects.current_project().cloned() else {
                    return Task::none();
                };
                let kind = if path.is_dir() {
                    dozer_panel_project::links::LinkKind::Dir
                } else {
                    dozer_panel_project::links::LinkKind::File
                };
                self.project.update(
                    Some(&project),
                    dozer_panel_project::Message::LinkAdd { target, path, kind },
                );
                self.flush_project_notices();
                Task::none()
            }
            Msg::ProjectLinkPicked(_, None) => Task::none(),
            Msg::ProjectPointerDown => {
                let Some(project) = self.projects.current_project().cloned() else {
                    return Task::none();
                };
                if self.project.is_editing(project.id) {
                    self.project.blur_editors(&project);
                    self.flush_project_notices();
                }
                Task::none()
            }
            Msg::ProjectDeleteDone {
                project_id,
                deregistered,
                errors,
            } => {
                for e in &errors {
                    eprintln!("digger: 删除项目 {project_id}: {e}"); // cli-output
                }
                // 注册表已移除 → 页面上的页签也一并关掉(库只碰文件系统,不碰产品页签)。
                if deregistered {
                    let before = self.projects.current_project_id();
                    let close = self
                        .projects
                        .update(crate::projects::Message::Close(project_id));
                    let _ = self.agent.close_project(project_id);
                    self.conversations.close_project(project_id);
                    self.browser.close_project(project_id);
                    self.group_chat.close_project(project_id);
                    self.on_current_project_changed(before, before != Some(project_id));
                    // 被删项目的布局文件不留孤儿。
                    if let Some(path) = self.project_shell_path_for(project_id) {
                        let _ = std::fs::remove_file(path);
                    }
                    return Task::batch([
                        close.map(Msg::Projects),
                        self.projects.refresh().map(Msg::Projects),
                    ]);
                }
                Task::none()
            }
            Msg::PreviewEvent(event) => match event {
                crate::adapters::preview_native::Event::Ipc { message, .. } => {
                    let Some(event) =
                        crate::adapters::preview_native::host_event(&message).cloned()
                    else {
                        return Task::none();
                    };
                    let (Some(panel), Some(project_id)) = (event.panel(), event.project_id())
                    else {
                        return Task::none();
                    };
                    // 原生 IPC 回传也要带代次,否则切走又切回后的旧回传会落到
                    // 同号的重新编号页签上。
                    let epoch = self.preview.as_ref().map(|p| p.epoch()).unwrap_or_default();
                    // 绑定说的事件属于哪个项目就投给哪个项目;项目已切走则由
                    // `PreviewHub::dispatch` 丢掉,不会被投进当前项目的同号页签。
                    Task::done(Msg::Preview(
                        panel,
                        project_id,
                        epoch,
                        dozer_panel_preview::Message::Host(event),
                    ))
                }
                crate::adapters::preview_native::Event::BuildFailed { webview_id, error } => {
                    eprintln!("digger: 预览页面 {webview_id} 构建失败: {error}"); // cli-output
                    Task::none()
                }
            },
            Msg::PreviewCommandsFetched((pid, commands)) => {
                let Some(bridge) = self.preview_bridge.clone() else {
                    return Task::none();
                };
                let mut applied = false;
                for cmd in commands {
                    let outcome = if self.projects.current_project_id() == Some(pid) {
                        self.preview
                            .as_mut()
                            .map(|hub| hub.apply_preview_command(pid, &cmd))
                            .unwrap_or_else(|| dozer_model::PreviewCommandOutcome::NotFound {
                                request_id: cmd.request_id.clone(),
                                detail: "没有预览状态".into(),
                            })
                    } else {
                        // Review Focus 1:非当前项目立刻回 NotFound,不挂起。
                        dozer_model::PreviewCommandOutcome::NotFound {
                            request_id: cmd.request_id.clone(),
                            detail: "项目不在前台".into(),
                        }
                    };
                    bridge.report_outcome(outcome);
                    applied = true;
                }
                self.sync_preview_context_from_hub();
                if applied {
                    self.sync_native()
                } else {
                    Task::none()
                }
            }
            Msg::Preview(panel, project_id, epoch, message) => {
                // macOS:页签溢出下拉走原生菜单(浮在页面之上,弹出时不用藏文件内容),选中项回投
                // `SelectTab`。库的溢出按钮发的锚点是 `(0, 0)`,不拦截会出一个锚在左上角的 iced 下拉。
                #[cfg(target_os = "macos")]
                if matches!(
                    message,
                    dozer_panel_preview::Message::TabOverflowToggle { .. }
                ) {
                    return self.show_native_preview_overflow(panel, project_id, epoch);
                }
                // 按**发起时**的项目路由;项目已切走 / 删除时 `dispatch` 整条丢弃。
                // 代次对不上(切走又切回)也在这一层拒掉,免得同号页签被误伤。
                let tabs_before = self.preview_tab_count(panel, project_id);
                if let Some(preview) = self
                    .preview
                    .as_mut()
                    .filter(|p| p.accepts(project_id, epoch))
                {
                    preview.dispatch(panel, project_id, message);
                }
                // 悬停按页签下标寻址:页签增减后,旧下标可能被别的页签复用,残留的悬停会
                // 落到一个从未被悬停过的页签上(Dozer 同类问题修过两次)。
                if !hover_survives_tab_change(
                    tabs_before,
                    self.preview_tab_count(panel, project_id),
                ) {
                    self.preview_hover.clear();
                }
                self.sync_preview_context_from_hub();
                // 页签状态变了:原生页面的清单 / 编辑命令要在同一帧里跟上。
                self.sync_native()
            }
            Msg::Lifecycle(phase) => {
                let Some(mut driver) = self.lifecycle.take() else {
                    return Task::none();
                };
                let task = driver.advance(self, phase);
                self.lifecycle = Some(driver);
                task
            }
            Msg::ShutdownFinished(result) => {
                self.shutdown_result = Some(result);
                self.finish_shutdown_if_safe()
            }
            Msg::ForceExit => iced::exit(),
            Msg::CloseRequested(id) => {
                if self.settings.window == Some(id) {
                    self.close_settings()
                } else if self.window == Some(id) {
                    self.begin_exit()
                } else {
                    Task::none()
                }
            }
            Msg::WindowClosed(id) => {
                // 设置实例真正销毁后才推进控制器;旧实例只在槽位匹配时清理。
                if self.settings.owns_window(id) {
                    let effects = self.settings.on_native_closed(id);
                    let task = self.apply_settings_effects(effects);
                    if crate::settings::presentation::selftest_enabled()
                        && self.settings.selftest_cycles > 0
                    {
                        if self.settings.selftest_cycles == 3 {
                            eprintln!("SUMMARY settings presentation: 3 cycles passed, 0 failed");
                            return iced::exit();
                        }
                        return task.chain(Task::done(Msg::Settings(
                            crate::settings::Message::Open(None),
                        )));
                    }
                    task
                } else {
                    Task::none()
                }
            }
            Msg::SettingsEscape(id) => {
                if self.settings.window == Some(id) {
                    self.escape_settings()
                } else {
                    Task::none()
                }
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
                let body: Element<'_, Msg> =
                    bytehost_chrome::view(&self.shell, self, &metrics_from_theme());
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
                let body = if self.panel_visible(&shell::files_id()) {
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
                        )
                    });
                    let move_card = self
                        .files
                        .move_card()
                        .map(|card| centered_modal(card, Msg::FilesMenuDismiss));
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
                let body: Element<'_, Msg> = match self
                    .group_chat
                    .group_create_overlay(self.projects.current_project())
                {
                    Some(overlay) => iced::widget::stack![body, overlay].into(),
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
        shell.settings_button_hovered || shell.projects.topbar_control_hovered(),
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
    if shell.closing && !shell.shutdown_started && shell.apps.native_idle() {
        shell.shutdown_started = true;
        let drain = shell.agent.drain_critical();
        let apps = shell.apps.shutdown();
        Task::batch([task, native, grid, enter_agent]).chain(Task::perform(
            async move {
                let (apps, ()) = tokio::join!(apps, drain);
                apps
            },
            Msg::ShutdownFinished,
        ))
    } else {
        Task::batch([task, native, grid, enter_agent])
    }
}

/// 名称编辑框焦点探针的订阅数据(项目 id 作 key:切项目就换一条订阅)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct NameFocusProbe(i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ConversationSearchFocusProbe(i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct BrowserFocusProbe(i64);

/// 键盘事件是否该作为 Agent 输入投上去:`Captured` 的按键已被别处(输入框等)
/// 消费,绝不能进终端;Agent 自己的浮层(选择器 / 关页签确认)打开时也不投。
pub fn agent_key_message(
    status: iced::event::Status,
    event: &iced::keyboard::Event,
) -> Option<Msg> {
    (status == iced::event::Status::Ignored).then(|| Msg::AgentKey(event.clone()))
}

/// `listen_with` 的事件映射(必须是无捕获函数指针):光标与"浮层打开"状态
/// 由 `view` 每帧写进进程级原子,见 `lib.rs` 的 `CURRENT_CURSOR` /
/// `AGENT_KEYS_BLOCKED`。
fn agent_event(
    event: iced::Event,
    status: iced::event::Status,
    id: iced::window::Id,
) -> Option<Msg> {
    // 设置窗只处理未被控件 / 输入法消费的 Esc;其余事件不能进 Agent 终端。
    // `Captured` 表示页面内确认框 / 文本编辑器先处理了 Esc(含 IME 组合),
    // 此时关闭设置会违反统一的 Esc 优先级。
    if crate::is_secondary_window(id) {
        if status != iced::event::Status::Ignored {
            return None;
        }
        return match event {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                ..
            }) => Some(Msg::SettingsEscape(id)),
            _ => None,
        };
    }
    match event {
        iced::Event::Keyboard(event) => {
            if let iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Character(key),
                modifiers,
                ..
            } = &event
                && modifiers.command()
                && key.eq_ignore_ascii_case("s")
            {
                return Some(Msg::Markdown(crate::markdown::Message::Save));
            }
            if crate::AGENT_KEYS_BLOCKED.load(std::sync::atomic::Ordering::Relaxed) {
                None
            } else {
                agent_key_message(status, &event)
            }
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_)) => {
            Some(Msg::AgentPointer(crate::CURRENT_CURSOR.get()))
        }
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(Msg::AgentCursor(position))
        }
        iced::Event::Mouse(iced::mouse::Event::CursorLeft) => Some(Msg::AgentCursorLeft),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(_)) => Some(Msg::AgentPointerRelease),
        iced::Event::Window(iced::window::Event::Unfocused) => Some(Msg::AgentCursorLeft),
        iced::Event::Window(iced::window::Event::FileDropped(path)) => Some(Msg::AgentDrop(path)),
        _ => None,
    }
}

/// A native menu can unfocus the window without minimizing it. Events only ask
/// for an OS sample; the guarded response changes review visibility.
fn window_state_event(event: iced::Event, _: iced::event::Status, id: window::Id) -> Option<Msg> {
    match &event {
        iced::Event::Window(window::Event::Focused) => {
            return Some(Msg::WindowAnimationFocus(id, true));
        }
        iced::Event::Window(window::Event::Unfocused) => {
            return Some(Msg::WindowAnimationFocus(id, false));
        }
        _ => {}
    }
    matches!(
        event,
        iced::Event::Window(
            window::Event::Focused | window::Event::Unfocused | window::Event::Rescaled(_)
        )
    )
    .then_some(Msg::WindowStateRefresh(id))
}

/// 订阅:窗口关闭请求、骨架需要的鼠标 / 缩放事件,以及仅在有动画时才开的 ~60fps 动画拍。
fn centered_modal<'a>(card: Element<'a, Msg>, on_dismiss: Msg) -> Element<'a, Msg> {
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

/// 入口用:初始窗口尺寸 = 上次退出时保存的尺寸(没有就是默认尺寸)。
pub fn default_window_size_for_boot() -> Size {
    let (w, h) = shell::load(&paths::shell_path()).model().window();
    Size::new(w, h)
}

/// 把"后台接收端 → 持续 iced 流"的同型样板收成一份:发送方全部释放后流自然结束。
/// 树/预览只重读可见路径;Git 状态仍由 runtime 保守失效。
fn digger_path_visible(root: &std::path::Path, path: &std::path::Path) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path);
    !rel.components()
        .filter_map(|component| component.as_os_str().to_str())
        .any(|name| dozer_panel_files::fs::HIDDEN.contains(&name))
}

fn boot_receiver_stream<T: Send + 'static>(
    rx: tokio::sync::mpsc::UnboundedReceiver<T>,
    wrap: impl Fn(T) -> Msg + Send + Sync + 'static,
) -> Task<Msg> {
    let wrap = std::sync::Arc::new(wrap);
    Task::stream(iced::futures::stream::unfold(rx, move |mut rx| {
        let wrap = wrap.clone();
        async move { rx.recv().await.map(|value| (wrap(value), rx)) }
    }))
}

/// 同上;接收端已经被取走(`None`)时返回空任务。
fn boot_receiver_task<T: Send + 'static>(
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<T>>,
    wrap: impl Fn(T) -> Msg + Send + Sync + 'static,
) -> Task<Msg> {
    match rx {
        Some(rx) => boot_receiver_stream(rx, wrap),
        None => Task::none(),
    }
}

/// 启动时把当前 iced 运行时句柄挂到所有需要后台取数的面板上。
/// `boot` 在 iced 运行时内执行;纯逻辑测试构造产品壳时不会走到这里。
fn attach_all_handles(shell: &mut ProductShell) {
    let handle = || tokio::runtime::Handle::current();
    shell.usage.attach_handle(handle());
    shell.project.attach_handle(handle());
    shell.files.attach_handle(handle());
    shell.agent.attach_handle(handle());
    shell.todo.attach_handle(handle());
    shell.conversations.attach_handle(handle());
    shell.browser.attach_handle(handle());
    shell.group_chat.attach_handle(handle());
}

/// 应用初始化:确保产品数据根、设置 ByteBoy2077 主题,异步取窗口尺寸。
pub fn boot() -> (ProductShell, Task<Msg>) {
    if let Err(e) = paths::ensure_data_root() {
        // 数据根不可用不 panic:产品壳仍可打开,只是无法持久化布局。
        // (转为可见提示由产品壳承载。)
        eprintln!("digger: 数据根不可用: {e}"); // cli-output
    }
    color::set_theme(color::ColorTokens::byteboy2077());
    font::set_theme(font::FontTokens::byteboy2077());

    let mut shell = ProductShell::new();
    // 用户上次选的主题(缺失 → 保持上面的默认值;损坏 → 回退并显示提示)。
    shell.settings.load_theme();
    shell.settings.load_language();
    let size = default_window_size_for_boot();
    // 用量面板要 iced 运行时句柄在后台取数:`boot` 在 iced 运行时内执行,这里补挂。
    attach_all_handles(&mut shell);
    // 共享 GitRuntime:事件统一转成产品消息,订阅在项目切换时重建。
    let (git_runtime, mut git_events) =
        dozer_git_runtime::GitRuntime::start(dozer_git_runtime::RuntimeConfig::default());
    shell.git_runtime = Some(git_runtime);
    let git_tx = shell.git_tx.clone();
    tokio::runtime::Handle::current().spawn(async move {
        while let Some(event) = git_events.next().await {
            if git_tx.send(Msg::GitRuntime(event)).is_err() {
                break;
            }
        }
    });
    // 预览状态层(S5b-2 P4):原生宿主只在真窗口里建,故不放在 `ProductShell::new()`
    // —— 纯逻辑测试构造产品壳时不该碰 webview。恢复页签放在这里(运行时已就绪)。
    // 缺资源时宿主只会整块白屏:启动即点名报出,与 selftest 同一份名单。
    let missing = crate::preview_assets::missing_in(&crate::preview_assets::assets_dir());
    if !missing.is_empty() {
        eprintln!(
            "digger: 预览资源根 {} 缺 {missing:?}(预览面板会白屏)",
            crate::preview_assets::assets_dir().display()
        ); // cli-output
    }
    shell.preview = Some(crate::adapters::preview::PreviewHub::new(
        crate::adapters::preview_native::Host::new(crate::preview_assets::roots()),
    ));
    if let Some(preview) = shell.preview.as_mut() {
        preview.attach_handle(tokio::runtime::Handle::current());
        preview.set_current_project(shell.projects.current_project());
        preview.finish_startup();
    }
    // S6e-3a:同一个 diggerd socket 的预览桥;启动先推一次当前上下文。
    shell.preview_bridge = Some(crate::adapters::preview_bridge::PreviewBridge::new(
        dozer_client::Client::new(digger_paths::product().socket_path()),
        tokio::runtime::Handle::current(),
    ));
    shell.sync_preview_context(true);
    let preview_cmds_task =
        boot_receiver_task(shell.take_preview_cmds_receiver(), |(pid, cmds)| {
            Msg::PreviewCommandsFetched((pid, cmds))
        });
    // 应用面板后台结果回流:一次性流出接收端,持续到进程结束(与窗口尺寸任务并行)。
    use iced::futures::StreamExt;
    let reply_task = match crate::apps::take_reply_receiver(&shell.apps.reply_receiver()) {
        Some(rx) => iced::Task::stream(crate::apps::reply_stream(rx).map(Msg::Apps)),
        None => Task::none(),
    };
    // 用量面板后台取数结果回流:同型,接成 iced 流回投带身份的 `Msg::UsageResult`。
    let usage_task = match shell.usage.take_receiver() {
        Some(rx) => {
            iced::Task::stream(crate::adapters::usage::receiver_stream(rx).map(Msg::UsageResult))
        }
        None => Task::none(),
    };
    let size_task = {
        // daemon 不自带初始窗口:boot 显式创建主窗,并把 ID 立刻记到产品态 / 事件路由表。
        let (main_id, open) = iced::window::open(crate::settings::window::main_window(size));
        crate::set_main_window(Some(main_id));
        shell.window = Some(main_id);
        open.map(move |_| Msg::WindowReady(main_id, size))
    };
    let native_usage = boot_receiver_task(shell.usage.native.take_receiver(), |event| {
        Msg::NativeUsage(event)
    });
    let todo_task = boot_receiver_task(shell.todo.take_receiver(), |event| Msg::Todo(event));
    let native_todo = boot_receiver_task(shell.todo.native.take_receiver(), |event| {
        Msg::NativeTodo(event)
    });
    let markdown_task =
        boot_receiver_task(shell.markdown.take_receiver(), |event| Msg::Markdown(event));
    let lifecycle_task = if shell.lifecycle.is_some() {
        crate::lifecycle_selftest::Driver::first()
    } else {
        Task::none()
    };
    // 「项目」面板的后台结果(记忆列表 / git 快照 / 磁盘占用)回流成 iced 流。
    let project_task = match shell.project.take_receiver() {
        Some(rx) => Task::stream(crate::adapters::project::receiver_stream(rx).map(Msg::Project)),
        None => Task::none(),
    };
    // 「文件」面板的后台结果(git 文件状态)回流成 iced 流。
    let files_task = match shell.files.take_receiver() {
        Some(rx) => Task::stream(crate::adapters::files::receiver_stream(rx).map(Msg::Files)),
        None => Task::none(),
    };
    // 预览面板的后台结果 / host 回流(库的 `run_effect` 回投 `Message`)。
    let preview_task = match shell.preview.as_mut().and_then(|p| p.take_receiver()) {
        Some(rx) => Task::stream(crate::adapters::preview::receiver_stream(rx)),
        None => Task::none(),
    };
    // 预览原生页面回传(host IPC / 建页失败):每条转成产品消息,再按宿主分类。
    let preview_native_task = boot_receiver_task(
        shell
            .preview
            .as_ref()
            .and_then(|p| p.host().take_receiver()),
        |event| Msg::PreviewEvent(event),
    );
    // 非 Git 目录的旧式监听(只树刷新;Git 目录走 runtime)。
    let fs_task = boot_receiver_task(shell.files.take_fs_receiver(), |c| Msg::FilesFsChanged(c));
    // GitRuntime 回投:订阅完成 / 监听批次 / 快照。
    let git_task = boot_receiver_task(shell.git_rx.lock().unwrap().take(), |message| message);
    // 「删除项目」的后台结果回流(库的 `spawn_delete_project` 在结束回调里投递)。
    let delete_task = boot_receiver_task(shell.take_delete_receiver(), |next| next);
    // S6a:守护进程拉起。异步调 ensure,结果转成 Msg::AgentShell::Ensured。
    let daemon_task = daemon_ensure_task();
    // Agent 面板的后台回投(输出/状态/Attached/失败):一条持续到进程结束的 iced 流。
    let agent_task = boot_receiver_task(shell.agent.take_receiver(), |(pid, m)| Msg::Agent(pid, m));
    let group_chat_task =
        boot_receiver_task(shell.group_chat.take_receiver(), |m| Msg::GroupChat(m));
    let conversations_task = boot_receiver_task(shell.conversations.take_receiver(), |(pid, m)| {
        Msg::Conversations(pid, m)
    });
    let browser_native_task = boot_receiver_task(shell.browser.native.take_receiver(), |event| {
        Msg::BrowserNative(event)
    });
    let browser_find_task = boot_receiver_task(shell.browser.take_find_shortcut_receiver(), |()| {
        Msg::BrowserFindShortcut
    });
    let browser_task = boot_receiver_task(shell.browser.take_receiver(), |(pid, m)| {
        Msg::Browser(pid, m)
    });
    let group_chat_native_task =
        boot_receiver_task(shell.group_chat.native.take_receiver(), |event| {
            Msg::GroupChatNative(event)
        });
    let review_native_task =
        boot_receiver_task(shell.conversations.native.take_receiver(), |event| {
            Msg::ReviewNative(event)
        });
    let conversations_import_task = boot_receiver_task(
        shell.conversations.take_import_receiver(),
        |(pid, event)| Msg::ConversationsImport(pid, event),
    );
    // 启动时就可见的面板(例如默认右栏选中的用量)也要触发各自的"切入时动作"。
    let mut initial = Vec::new();
    for panel in shell::all_panels() {
        if shell.panel_visible(&panel) {
            initial.push(shell.on_visible(&panel));
        }
    }
    shell.visible_before = visible_panels(&shell);
    shell.sync_git_subscription();
    let projects_task = shell.projects.refresh().map(Msg::Projects);
    (
        shell,
        Task::batch([
            projects_task,
            size_task,
            reply_task,
            usage_task,
            native_usage,
            todo_task,
            native_todo,
            markdown_task,
            project_task,
            files_task,
            preview_task,
            preview_native_task,
            git_task,
            fs_task,
            delete_task,
            lifecycle_task,
            daemon_task,
            agent_task,
            group_chat_task,
            conversations_task,
            browser_task,
            browser_find_task,
            browser_native_task,
            conversations_import_task,
            review_native_task,
            group_chat_native_task,
            preview_cmds_task,
            Task::batch(initial),
        ]),
    )
}

#[cfg(test)]
mod tests;
