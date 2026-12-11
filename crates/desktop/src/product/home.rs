//! 首页(项目中心)的页面状态与第二个窗口骨架。
//!
//! 首页是"第二个 `ShellModel`"(`home_shell`),由 [`HomeHost`] 实现 `ShellHost`
//! 交给 `bytehost_chrome::view` 画出顶栏、两条图标栏、分隔线与底栏;骨架消息经
//! [`home_lift`] 过滤后只剩"点图标 / 窗口尺寸",所以首页天然锁死(不能拖拽、
//! 收起、放大、换位)。页面本身的状态(`Page`)不落盘。

use bytehost_chrome::{El, ShellModel, ShellMsg};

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

/// 首页导航态(左栏视图、搜索词、分页)。每次进入首页重置,不落盘。
#[derive(Debug, Default)]
pub(super) struct HomeState {}

impl ProductShell {
    /// 首页上的骨架消息:只保留"切左栏视图 / 悬停 / 尺寸",其它一律丢弃。
    ///
    /// `PanelPress` 不原样打给骨架:骨架会把"点已选中的图标"当成收起,与首页
    /// "恒有一个 pane 显示"冲突;这里翻译成 `ShowPanel`(只切换、绝不收起),
    /// 也顺带不武装图标拖拽。
    pub(super) fn on_home_shell(&mut self, msg: ShellMsg) -> Task<Msg> {
        if self.closing {
            return Task::none();
        }
        // 窗口尺寸是两个骨架共有的属性:工作区那份也要跟上,切回去才是对的大小。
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
        Task::none()
    }

    /// 进入首页:重置导航态,顶栏不再显示任何项目页签为当前。
    pub(super) fn enter_home(&mut self) -> Task<Msg> {
        if self.closing {
            return Task::none();
        }
        self.page = Page::Home;
        self.home = HomeState::default();
        self.projects.set_home_active(true);
        // 首页盖住整个窗口:工作区面板全部不可见,重置快照,回来时不会误触发"切入动作"。
        self.visible_before = visible_panels(self);
        self.sync_preview_context(true);
        Task::none()
    }

    /// 离开首页(点项目页签 / 打开项目成功):回到工作区。
    pub(super) fn leave_home(&mut self) {
        if self.page != Page::Home {
            return;
        }
        self.page = Page::Workspace;
        self.projects.set_home_active(false);
        self.visible_before = visible_panels(self);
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
        640.0,
        window,
    )
    .expect("首页布局合法")
}

/// 首页面板的占位 body(Task 3/4/5 换成真内容)。
pub(super) fn home_panel_placeholder<'a>(panel: &bytehost_core::id::PanelId) -> El<'a, Msg> {
    let title = shell::home_meta(panel)
        .map(|meta| meta.title)
        .unwrap_or_default();
    iced::widget::container(
        iced::widget::text(title)
            .size(font::subtitle())
            .color(color::current().dim),
    )
    .width(iced::Length::Fill)
    .height(iced::Length::Fill)
    .center_x(iced::Length::Fill)
    .center_y(iced::Length::Fill)
    .into()
}
