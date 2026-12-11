//! 首页(项目中心)的页面状态与第二个窗口骨架。
//!
//! 首页是"第二个 `ShellModel`"(`home_shell`),交给 `bytehost_chrome::view` 画出
//! 顶栏、两条图标栏、分隔线与底栏。宿主是 `ProductShell` 自己(按 `page` 分支),
//! 因为返回的 `Element` 必须借用与 `&self` 同寿的数据;骨架消息经 [`home_lift`]
//! 过滤后只剩"点图标 / 窗口尺寸",所以首页天然锁死(不能拖拽、收起、放大、换位)。
//! 页面本身的状态(`Page`)不落盘。

use bytehost_chrome::{ShellModel, ShellMsg};

use crate::adapters::home_recents::{HomeRecents, load_home_recents, recent_projects_for_home};

use super::*;

/// 产品壳此刻显示哪一页:工作区或首页。不落盘。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    Workspace,
    Home,
}

/// 启动完成 / 关掉最后一个项目页签之后要不要自动进首页。
pub(super) fn should_enter_home(open_projects: usize, page: Page) -> bool {
    open_projects == 0 && page != Page::Home
}

/// 首页的骨架消息过滤器:只放行会改变"选中 / 悬停 / 尺寸"的消息,其余一律吞掉
/// (`ShellMsg::Noop`),所以拖分隔线、收起、放大、换位在首页都不存在。
pub(super) fn home_lift(msg: ShellMsg) -> Msg {
    match msg {
        ShellMsg::PanelPress { .. }
        | ShellMsg::Hover { .. }
        | ShellMsg::Tick
        | ShellMsg::Resized { .. }
        | ShellMsg::PointerReleased
        | ShellMsg::CursorMoved { .. } => Msg::HomeShell(msg),
        _ => Msg::Shell(ShellMsg::Noop),
    }
}

/// 首页"项目列表"一页显示的条数(与 Dozer 一致)。
pub(super) const PROJECT_PAGE_SIZE: usize = 5;

/// 首页左栏当前显示哪个 pane。每次进入首页重置为项目列表。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeLeftView {
    #[default]
    ProjectList,
    Recents,
}

/// 首页导航态(左栏视图、搜索词、分页)。每次进入首页重置,不落盘。
#[derive(Debug)]
pub(super) struct HomeState {
    pub left: HomeLeftView,
    pub search: String,
    pub search_draft: String,
    /// 已展开的页数(≥1);"更多"每次 +1。
    pub pages: usize,
    /// 最近数据;`None` = 刚进入、还在加载。
    pub recents: Option<HomeRecents>,
    /// 最近数据的代次:离开再进入后,旧结果按代次丢弃。
    pub recents_generation: u64,
}

impl Default for HomeState {
    fn default() -> Self {
        Self {
            left: HomeLeftView::ProjectList,
            search: String::new(),
            search_draft: String::new(),
            pages: 1,
            recents: None,
            recents_generation: 0,
        }
    }
}

/// 首页自己的交互消息。
#[derive(Debug, Clone, PartialEq)]
pub enum HomeMsg {
    SearchInput(String),
    SearchSubmit,
    MoreProjects,
    OpenProject(i64),
    SwitchLeft(HomeLeftView),
    /// 最近数据加载完成(代次, 数据)。
    RecentsLoaded(u64, HomeRecents),
    OpenRecent(i64),
}

/// 名称大小写不敏感的包含匹配;空查询原样返回全量(与 Dozer 一致)。
pub(super) fn filter_projects_by_search(
    projects: &[dozer_model::ProjectInfo],
    query: &str,
) -> Vec<dozer_model::ProjectInfo> {
    if query.is_empty() {
        return projects.to_vec();
    }
    let needle = query.to_lowercase();
    projects
        .iter()
        .filter(|p| p.name.to_lowercase().contains(&needle))
        .cloned()
        .collect()
}

/// 按 `updated_ms` 倒序取前 `pages * PROJECT_PAGE_SIZE` 条(与 Dozer 一致)。
pub(super) fn paginate_recent_projects(
    projects: &[dozer_model::ProjectInfo],
    pages: usize,
) -> Vec<dozer_model::ProjectInfo> {
    let mut sorted = projects.to_vec();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.updated_ms));
    sorted.truncate(pages.saturating_mul(PROJECT_PAGE_SIZE));
    sorted
}

impl ProductShell {
    /// 首页上的骨架消息:只保留"切左栏视图 / 悬停 / 尺寸",其它一律丢弃。
    ///
    /// `PanelPress` 不原样打给骨架:骨架会把"点已选中的图标"当成收起,与首页
    /// "恒有一个 pane 显示"冲突;这里翻译成 `ShowPanel`(只切换、绝不收起),
    /// 也顺带不武装图标拖拽。
    pub(super) fn on_home_shell(&mut self, msg: ShellMsg) -> Task<Msg> {
        if self.closing || self.resize_rejected(&msg) {
            return Task::none();
        }
        // 窗口尺寸是两个骨架共有的属性:工作区那份也要跟上,切回去才是对的大小。
        // `Tick` 同理:进首页时工作区若还有动画在跑,要靠这里推完,否则订阅一直转。
        if matches!(msg, ShellMsg::Tick) {
            let _ = shell::update(&mut self.shell, ShellMsg::Tick);
        }
        if let ShellMsg::Resized { w, h } = &msg {
            let _ = shell::update(&mut self.shell, ShellMsg::Resized { w: *w, h: *h });
        }
        if let ShellMsg::CursorMoved { x, y } = msg {
            self.last_cursor = iced::Point::new(x, y);
        }
        match home_lift(msg) {
            Msg::HomeShell(ShellMsg::PanelPress { panel }) => {
                let _ = shell::update(&mut self.home_shell, ShellMsg::ShowPanel(panel));
            }
            Msg::HomeShell(m)
                if matches!(m, ShellMsg::Hover { .. } | ShellMsg::Tick)
                    || matches!(m, ShellMsg::Resized { .. }) =>
            {
                let _ = shell::update(&mut self.home_shell, m);
            }
            _ => {}
        }
        // 首页的左栏选择以 `home_shell` 为准;`HomeState` 只在进入时重置。
        self.home.left =
            if self.home_shell.selected(bytehost_chrome::Side::Left) == &shell::home_recents_id() {
                HomeLeftView::Recents
            } else {
                HomeLeftView::ProjectList
            };
        Task::none()
    }

    /// 首页自己的交互(搜索 / 分页 / 点项目卡片)。
    pub(super) fn on_home(&mut self, msg: HomeMsg) -> Task<Msg> {
        match msg {
            HomeMsg::SearchInput(text) => {
                self.home.search_draft = text;
                Task::none()
            }
            HomeMsg::SearchSubmit => {
                self.home.search = self.home.search_draft.clone();
                self.home.pages = 1;
                Task::none()
            }
            HomeMsg::MoreProjects => {
                self.home.pages = self.home.pages.saturating_add(1);
                Task::none()
            }
            HomeMsg::OpenProject(id) | HomeMsg::OpenRecent(id) => {
                let Some(project) = self.projects.project_by_id(id) else {
                    return Task::none();
                };
                // 复用现有的"打开文件夹"路径:重新登记并开页签;成功后自动离开首页。
                // 会话卡片"打开后选中该会话"已降级为只打开项目(见 spec §4.4)。
                Task::done(Msg::Projects(crate::projects::Message::FolderPicked(Some(
                    std::path::PathBuf::from(project.path),
                ))))
            }
            HomeMsg::SwitchLeft(view) => {
                self.home.left = view;
                let panel = match view {
                    HomeLeftView::ProjectList => shell::home_projects_id(),
                    HomeLeftView::Recents => shell::home_recents_id(),
                };
                let _ = shell::update(&mut self.home_shell, ShellMsg::ShowPanel(panel));
                Task::none()
            }
            HomeMsg::RecentsLoaded(generation, recents) => {
                // 离开首页 / 重新进入之后迟到的结果按代次丢弃,不写进新一次访问。
                if self.page == Page::Home && generation == self.home.recents_generation {
                    self.home.recents = Some(recents);
                }
                Task::none()
            }
        }
    }

    /// 进入首页:重置导航态,顶栏不再显示任何项目页签为当前。
    pub(super) fn enter_home(&mut self) -> Task<Msg> {
        if self.closing {
            return Task::none();
        }
        self.page = Page::Home;
        // 保留代次并加一:上一次访问的异步结果不会写进这一次。
        let generation = self.home.recents_generation.wrapping_add(1);
        self.home = HomeState {
            recents_generation: generation,
            ..HomeState::default()
        };
        // 左栏每次进入都回到项目列表(上次停在"最近"也不保留)。
        let _ = shell::update(
            &mut self.home_shell,
            ShellMsg::ShowPanel(shell::home_projects_id()),
        );
        self.projects.set_home_active(true);
        // 首页盖住整个窗口:工作区面板全部不可见,重置快照,回来时不会误触发"切入动作"。
        self.visible_before = visible_panels(self);
        self.sync_preview_context(true);
        // 首页浏览器首次进入时懒建(初始网址 `HOME_URL`);之后一直留在内存里。
        // 走一遍浏览器面板的"切入时动作":装 Edit 菜单与 ⌘F,首页浏览器里也能查找。
        let menus = self.on_visible(&shell::browser_id());
        let activate_browser = self.browser.activate_home();
        let active_scope = self.visible_browser_scope();
        self.browser.reset_inactive_focus(active_scope);
        // "最近"是异步的:取最近 5 个项目的文件与会话,结果带代次回来。
        let projects = recent_projects_for_home(self.projects.registry());
        let service = self.conversations.conversation_service();
        let recents = Task::perform(
            async move { load_home_recents(service, &projects).await },
            move |recents| Msg::Home(HomeMsg::RecentsLoaded(generation, recents)),
        );
        Task::batch([menus, activate_browser, recents])
    }

    /// 回到工作区之后:此刻可见、而进首页时不可见的面板都补一次切入动作(幂等)。
    pub(super) fn activate_visible_after_home(&mut self) -> Task<Msg> {
        let visible_now = visible_panels(self);
        let entered: Vec<PanelId> = shell::all_panels()
            .into_iter()
            .zip(visible_now.iter().copied().zip(self.visible_before.clone()))
            .filter_map(|(panel, (now, was))| (now && !was).then_some(panel))
            .collect();
        let tasks: Vec<_> = entered.iter().map(|p| self.on_visible(p)).collect();
        self.visible_before = visible_now;
        Task::batch(tasks)
    }

    /// 离开首页(点项目页签 / 打开项目成功):回到工作区。
    pub(super) fn leave_home(&mut self) {
        if self.page != Page::Home {
            return;
        }
        self.page = Page::Workspace;
        self.projects.set_home_active(false);
        // `visible_before` 保持进首页时的"全不可见":回到工作区后由 `activate_visible_after_home`
        // 对它做差,为首页期间换了当前项目的情形补上切入动作。
        let active_scope = self.visible_browser_scope();
        self.browser.reset_inactive_focus(active_scope);
    }
}

/// 首页的度量:与工作区相同,只把左区下限换成 Dozer 的 `h0_sidebar_width()`(248 × 缩放),
/// 左栏固定这么宽(首页不支持拖拽调宽),其余宽度全给右侧浏览器。
pub(super) fn home_metrics() -> bytehost_chrome::ChromeMetrics {
    bytehost_chrome::ChromeMetrics {
        min_zone_width: byteui::theme::geometry::h0_sidebar_width(),
        ..metrics_from_theme()
    }
}

/// 首页的固定骨架:左栏 [项目列表, 最近],右栏 [浏览器];选中项目列表与浏览器。
pub(super) fn new_home_shell(window: (f32, f32)) -> ShellModel {
    ShellModel::new(
        [
            vec![shell::home_projects_id(), shell::home_recents_id()],
            vec![shell::home_browser_id()],
        ],
        [shell::home_projects_id(), shell::home_browser_id()],
        // 0 = 恒取下限:`home_metrics()` 把下限设成 Dozer 的 `h0_sidebar_width`(随缩放变),左栏因此是固定宽。
        0.0,
        window,
    )
    .expect("首页布局合法")
}
