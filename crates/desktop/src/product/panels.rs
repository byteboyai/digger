//! 用量、待办、会话、群聊、浏览器面板的处理与视图。

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ConversationSearchFocusProbe(pub(super) i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct BrowserFocusProbe(pub(super) crate::adapters::browser_scope::BrowserScope);

/// 应用面板自己的头部(返回按钮 + 应用 id + 状态)的高度:原生应用 webview 摆在它下面。
/// 用量面板自己的原生头部(标题 + 加载态)的高度:图表 webview 摆在它下面。
pub(super) const USAGE_HEADER_HEIGHT: f32 = 80.0;

impl ProductShell {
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

    /// 把用量面板的作用域切到当前项目路径(查询口径与 Dozer 一致:守护进程的
    /// transcripts 存储按项目 cwd 过滤)。面板可见时按新项目立即拉一次;
    /// 关闭全部项目时清空面板,不留旧项目的行。
    pub(super) fn sync_usage_scope(&mut self) {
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

    pub(super) fn usage_view(&self, area: &BodyArea) -> Element<'_, Msg> {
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

    pub(super) fn conversations_view(&self, area: &BodyArea) -> Element<'_, Msg> {
        let project = self.projects.current_project();
        let todo_items = project
            .and_then(|p| self.todo.state(p.id))
            .map_or(&[][..], |state| state.items());
        self.conversations
            .view(project, area, &self.agent.shell, todo_items)
    }

    pub(super) fn todo_view<'a>(&'a self, area: &BodyArea) -> Element<'a, Msg> {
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

    pub(super) fn activate_conversations_panel(&mut self) -> Task<Msg> {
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

    pub(super) fn activate_group_chat_panel(&mut self) -> Task<Msg> {
        let Some(project) = self.projects.current_project().cloned() else {
            self.group_chat.set_focus(None);
            return Task::none();
        };
        self.group_chat
            .activate(&project, std::time::Instant::now())
    }

    /// 把待办面板切到当前项目;面板可见时立即拉一次列表与分类。
    pub(super) fn activate_todo_panel(&mut self) {
        let project = self.projects.current_project().cloned();
        self.todo.set_project(project.as_ref().map(|p| p.id));
        if self.panel_visible(&shell::todo_id())
            && let Some(project) = project
        {
            self.todo.activate(Some(PathBuf::from(project.path)));
        }
    }

    pub(super) fn conversation_search_project(&self) -> Option<i64> {
        (self.panel_visible(&shell::conversations_id())
            && !self.pane_collapsed(&shell::conversations_id())
            && self.agent.shell.status == crate::adapters::agent::Status::Ready
            && !self.closing)
            .then(|| self.projects.current_project_id())
            .flatten()
    }

    /// 浏览器此刻该服务哪个范围:正在关闭为 `None`;首页为 `Home`;
    /// 工作区为当前项目,没有项目时 `None`。
    pub(super) fn browser_scope(&self) -> Option<crate::adapters::browser_scope::BrowserScope> {
        use crate::adapters::browser_scope::BrowserScope;
        if self.closing {
            return None;
        }
        if self.page == Page::Home {
            return Some(BrowserScope::Home);
        }
        self.projects
            .current_project_id()
            .map(BrowserScope::Project)
    }

    /// 当前屏幕上真正看得见的浏览器范围(首页右栏恒为浏览器;工作区看面板可见性)。
    /// 地址栏焦点探针、⌘F 与"重置看不见的焦点"都只认它。
    pub(super) fn visible_browser_scope(
        &self,
    ) -> Option<crate::adapters::browser_scope::BrowserScope> {
        if self.closing {
            return None;
        }
        if self.page == Page::Home {
            return Some(crate::adapters::browser_scope::BrowserScope::Home);
        }
        (self.panel_visible(&shell::browser_id()) && !self.pane_collapsed(&shell::browser_id()))
            .then(|| self.browser_scope())
            .flatten()
    }

    pub(super) fn run_conversation_requests(&mut self) -> Task<Msg> {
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
                dozer_panel_conversations::adapter::ConversationsRequest::RestoreConversation {
                    conversation_id,
                    agent,
                } => tasks.push(self.restore_conversation(pid, conversation_id, agent)),
                dozer_panel_conversations::adapter::ConversationsRequest::OpenTodo(todo_id) => {
                    self.open_related_task(pid, todo_id);
                }
            }
        }
        Task::batch(tasks)
    }

    /// 会话详情的「相关任务」:打开任务详情弹窗。待办面板可能从没显示过,
    /// 先载入列表与分类;列表没到时由面板记下、到位后补开。
    fn open_related_task(&mut self, pid: i64, todo_id: i64) {
        if self.todo.current_project() != Some(pid) {
            return;
        }
        let Some(project) = self.projects.project_by_id(pid) else {
            return;
        };
        let path = PathBuf::from(project.path);
        self.todo.activate(Some(path.clone()));
        self.todo.open_detail_by_id(todo_id, &path);
    }

    /// 会话详情的「恢复」:切到 Agent 面板,在那里接着跑这条会话。
    fn restore_conversation(
        &mut self,
        pid: i64,
        conversation_id: String,
        agent: dozer_model::AgentKind,
    ) -> Task<Msg> {
        if dozer_panel_agent::launch::conversation_resume_command(agent, &conversation_id).is_none()
        {
            return Task::none();
        }
        let Some(project) = self.projects.project_by_id(pid) else {
            return Task::none();
        };
        // 先显示面板再开页签:新会话按显示出来之后的终端网格创建。
        let shown = self.on_shell(ShellMsg::ShowPanel(shell::agent_id()));
        let grid = self.current_agent_grid().unwrap_or((80, 24));
        self.agent
            .restore_conversation(conversation_id, agent, &project, grid);
        shown
    }

    #[cfg(any(not(target_os = "macos"), test))]
    pub(super) fn show_iced_conversation_filter(&mut self, pid: i64) {
        self.dismiss_agent_overflow();
        self.agent.close_picker();
        if let Some(state) = self.agent.states.get_mut(&pid) {
            // A previous overflow can already have dismissed the product picker.
            state.agent_picker_open = false;
        }
        self.conversations.open_agent_filter(pid);
    }

    /// iced 内的模态/浮层打开时聊天页停放并隐藏(原生菜单不算,它是独立窗口)。
    pub(super) fn chat_overlay_open(&self) -> bool {
        self.preview_overlay_open()
            || self.agent.overlay_is_open()
            // 新建群聊和关闭 Agent 确认是独立弹窗窗口,不停放网页;只有退回窗内弹窗的平台才要停放。
            || (!modal_window::enabled()
                && (self
                    .group_chat
                    .state(self.projects.current_project_id().unwrap_or_default())
                    .is_some_and(|s| s.new_group_dialog_open())
                    || self.projects.current_project().is_some_and(|p| {
                        self.agent
                            .states
                            .get(&p.id)
                            .is_some_and(|s| s.pending_close_tab.is_some())
                    })))
    }

    /// 首页上真正会被画出来的窗内浮层:工作区的 Files / Project / Agent 浮层
    /// 在首页不渲染,只有"新建群聊"这类全局对话框可能残留一层;设置与删除确认
    /// 是独立窗口,不参与停放。
    pub(super) fn home_overlay_open(&self) -> bool {
        !modal_window::enabled()
            && self.projects.current_project().is_some_and(|project| {
                self.group_chat
                    .state(project.id)
                    .is_some_and(|state| state.new_group_dialog_open())
            })
    }

    /// Review also yields to Agent and Conversations overlays.
    pub(super) fn review_overlay_open(&self) -> bool {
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

    pub fn usage_ready(&self) -> bool {
        self.usage.native.is_ready()
    }

    pub fn usage_last_probe(&self) -> Option<crate::adapters::usage_native::Probe> {
        self.usage.native.last_probe()
    }

    pub fn usage_probe(&self, id: window::Id) -> Task<Msg> {
        self.usage.native.probe(id).map(Msg::NativeUsage)
    }

    pub(super) fn on_usage(&mut self, m: dozer_panel_usage::Message) -> Task<Msg> {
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

    pub(super) fn on_usage_result(
        &mut self,
        result: crate::adapters::usage::UsageResult,
    ) -> Task<Msg> {
        // 旧 scope / 旧 epoch 的回包在这里被丢弃,不触碰 rows / loading /
        // 通知,也不进入共享 update。
        if self.usage.apply_result(result) {
            self.drain_usage_notices();
        }
        Task::none()
    }

    pub(super) fn on_conversations(
        &mut self,
        pid: i64,
        message: dozer_panel_conversations::Message,
    ) -> Task<Msg> {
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

    pub(super) fn on_conversations_search_edit(
        &mut self,
        pid: i64,
        edit: crate::adapters::conversations_search_menu::SearchEdit,
    ) -> Task<Msg> {
        let project = self
            .projects
            .open_ids()
            .contains(&pid)
            .then(|| self.projects.project_by_id(pid))
            .flatten();
        self.conversations.search_edit(pid, edit, project.as_ref())
    }

    pub(super) fn on_conversations_import(
        &mut self,
        pid: i64,
        event: crate::adapters::conversations_import::ImportEvent,
    ) -> Task<Msg> {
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

    pub(super) fn on_conversation_search_focus_frame(&mut self, pid: i64) -> Task<Msg> {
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

    pub(super) fn on_conversation_search_focused(
        &mut self,
        pid: i64,
        token: bytehost_core::request::RequestToken,
        focused: bool,
    ) -> Task<Msg> {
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

    pub(super) fn on_group_chat(&mut self, message: dozer_panel_group_chat::Message) -> Task<Msg> {
        if matches!(
            message,
            dozer_panel_group_chat::Message::NewGroupDialogToggle(_)
        ) {
            self.agent.close_picker();
        }
        let open = self.projects.open_ids().to_vec();
        self.group_chat.update(message, |pid| open.contains(&pid))
    }

    pub(super) fn on_group_chat_native(
        &mut self,
        event: crate::adapters::group_chat_native::Event,
    ) -> Task<Msg> {
        if let crate::adapters::group_chat_native::Event::Zoom(ipc) = &event {
            return super::zoom::task_of_ipc(*ipc);
        }
        self.group_chat.update_native(event)
    }

    pub(super) fn on_group_chat_tick(&mut self) -> Task<Msg> {
        self.group_chat.tick(
            std::time::Instant::now(),
            self.panel_visible(&shell::group_chat_id()),
        );
        Task::none()
    }

    pub(super) fn on_todo(&mut self, message: dozer_panel_todo::Message) -> Task<Msg> {
        // 详情弹窗改状态后要不要跳到组内下一条,取决于派发会话是否活着:
        // 闭包借 `agent`,与 `todo` 的 &mut 借用拆开(字段不相交)。
        let effects = {
            let agent = &self.agent;
            self.todo
                .update_with_alive(message, &|pid, sid| agent.session_alive(pid, sid))
        };
        let tasks: Vec<_> = effects
            .into_iter()
            .map(|effect| self.on_todo_effect(effect))
            .collect();
        for (level, text) in self.todo.take_notices() {
            eprintln!("digger: todo 面板/{level}: {text}"); // cli-output
        }
        for text in self.todo.take_diagnostics() {
            eprintln!("digger: todo 面板诊断: {text}"); // cli-output
        }
        Task::batch(tasks)
    }

    /// 任务详情的后台结果(回合 / 执行状态):项目 + nonce 校验后落到库状态。
    pub(super) fn on_todo_detail(
        &mut self,
        result: crate::adapters::todo_detail::TodoDetailResult,
    ) -> Task<Msg> {
        self.todo.apply_detail(result);
        Task::none()
    }

    fn on_todo_effect(&mut self, effect: crate::adapters::todo::TodoEffect) -> Task<Msg> {
        use crate::adapters::todo::TodoEffect;
        match effect {
            TodoEffect::ToggleListCollapse => self.on_shell(ShellMsg::TogglePane(shell::todo_id())),
            TodoEffect::SendToAgent { todo_id } => self.send_todo_to_agent(todo_id),
            TodoEffect::DetailStatusMenu => self.todo_detail_status_menu(),
            TodoEffect::DetailCategoryMenu => self.todo_detail_category_menu(),
            TodoEffect::CalendarToggle => {
                // 日历窗口的开/关由消息尾部的 `sync_calendar_window` 对账落地。
                self.toggle_todo_calendar();
                Task::none()
            }
            // 「处理」:后端执行已由面板适配器 spawn(带幂等键),产品侧无事可做。
            TodoEffect::ProcessNow => Task::none(),
            TodoEffect::OpenInPreview { path, line } => {
                // Dozer 同款:Files 面板没在展示就先切过去,再带行号打开。
                let show = if self.panel_visible(&shell::files_id()) {
                    Task::none()
                } else {
                    self.on_shell(ShellMsg::ShowPanel(shell::files_id()))
                };
                Task::batch([show, self.preview_open(ViewerPanel::Files, &path, line)])
            }
            TodoEffect::OpenSession {
                conversation_id,
                agent,
            } => {
                let Some(pid) = self.todo.current_project() else {
                    return Task::none();
                };
                // 先切到会话面板再投 `SessionOpen`:恢复流程会选中/恢复会话页签,
                // 并切到 Agent 面板(与 Dozer `todo_detail_open_session` 同序)。
                let show = self.on_shell(ShellMsg::ShowPanel(shell::conversations_id()));
                let open = self.on_conversations(
                    pid,
                    dozer_panel_conversations::Message::SessionOpen(conversation_id, agent),
                );
                Task::batch([show, open])
            }
        }
    }

    /// 显示 Agent 面板,把任务引用粘进当前项目的活动终端,由用户确认后提交;
    /// 终端还没就绪(未启动 / 全是空壳页签)就先记下,就绪后补粘。
    fn send_todo_to_agent(&mut self, todo_id: i64) -> Task<Msg> {
        // 库自带的引用文案指向 Dozer 的 MCP,这里用 Digger 自己的。
        let text = if crate::settings::language::code().starts_with("zh") {
            format!("请以任务 #{todo_id} 作为上下文(通过 digger MCP 读取)。")
        } else {
            format!("Use todo task #{todo_id} as context (fetch it via the digger MCP).")
        };
        let Some(project) = self.projects.current_project().cloned() else {
            return Task::none();
        };
        // 先显示面板:从弹窗发送时弹窗已经关了,面板被盖住也不能把引用丢掉。
        let shown = self.on_shell(ShellMsg::ShowPanel(shell::agent_id()));
        Task::batch([shown, self.agent.paste_when_ready(&project, text)])
    }

    /// 弹窗菜单的锚点:模态窗口里最近一次光标位置(窗口 id 必须匹配当前弹窗);
    /// 没有就退回窗口原点。坐标是窗口视图局部系(byteui `show_for_window` 的口径)。
    #[cfg(target_os = "macos")]
    fn todo_menu_at(&self) -> (f32, f32) {
        let Some(id) = self.modal.slot.id() else {
            return (0.0, 0.0);
        };
        match self.modal_cursor {
            Some((cursor_id, point)) if cursor_id == id => (point.x, point.y),
            _ => (0.0, 0.0),
        }
    }

    /// 任务详情弹窗的状态下拉:macOS 原生菜单(当前项带 ✓,颜色区分),
    /// 照 Dozer `app/update/todo_ui.rs::todo_detail_status_menu`。
    #[cfg(target_os = "macos")]
    fn todo_detail_status_menu(&self) -> Task<Msg> {
        use byteui::native_menu::Item;
        let locale = crate::settings::language::code();
        let colors = color::current();
        let items: Vec<Item<Msg>> = {
            let Some(state) = self.todo.current_state() else {
                return Task::none();
            };
            let Some(idx) = state.detail_open_idx() else {
                return Task::none();
            };
            let Some(item) = state.items().get(idx) else {
                return Task::none();
            };
            let alive = item
                .dispatch_session_id
                .as_deref()
                .is_some_and(|sid| self.agent.session_alive(item.project_id, sid));
            // 状态选择里不提供「受阻」;受阻任务按下拉里的「进行中」算。
            let current = dozer_panel_todo::status_choice_state(
                dozer_panel_todo::todo_display_state(item, alive),
            );
            let mut items: Vec<Item<Msg>> = [
                (
                    dozer_panel_todo::TodoState::Pending,
                    "status.pending",
                    "To do",
                ),
                (
                    dozer_panel_todo::TodoState::Suspended,
                    "status.suspended",
                    "Suggested",
                ),
                (
                    dozer_panel_todo::TodoState::InProgress,
                    "status.in_progress",
                    "In progress",
                ),
                (
                    dozer_panel_todo::TodoState::Review,
                    "status.review",
                    "In review",
                ),
                (dozer_panel_todo::TodoState::Done, "status.done", "Done"),
            ]
            .into_iter()
            .map(|(state, key, fallback)| {
                let selected = state == current;
                let label = dozer_panel_todo::i18n::t(key, fallback, locale);
                Item::Entry {
                    icon: None,
                    icon_color: None,
                    label: if selected {
                        format!("✓ {label}")
                    } else {
                        label
                    },
                    color: if selected { colors.gold } else { colors.body },
                    enabled: true,
                    msg: Msg::Todo(dozer_panel_todo::Message::DetailSetStatus(state)),
                }
            })
            .collect();
            items.push(Item::Separator);
            items.push(Item::Entry {
                icon: Some(IconKind::Send),
                icon_color: Some(colors.cream),
                label: dozer_panel_todo::i18n::t("card.send_to_agent", "Send to Agent", locale),
                color: colors.body,
                enabled: true,
                msg: Msg::Todo(dozer_panel_todo::Message::DetailSendToAgent(item.id)),
            });
            let executing = state.detail_is_executing();
            items.push(Item::Entry {
                icon: Some(IconKind::Trash),
                icon_color: Some(colors.red),
                label: if executing {
                    dozer_panel_todo::i18n::t(
                        "detail_delete.running",
                        "The task is running and cannot be deleted",
                        locale,
                    )
                } else {
                    dozer_panel_todo::i18n::t("detail_delete.button", "Delete task", locale)
                },
                color: colors.red,
                enabled: !executing,
                msg: Msg::Todo(dozer_panel_todo::Message::DetailDeleteRequest),
            });
            items
        };
        let at = self.todo_menu_at();
        crate::adapters::native_menu::show_task(self.modal.slot.id(), items, at, false)
    }

    /// 任务详情弹窗的分类下拉:macOS 原生菜单(树形缩进,当前项带 ✓),
    /// 照 Dozer `app/update/todo_ui.rs::todo_detail_category_menu`。
    #[cfg(target_os = "macos")]
    fn todo_detail_category_menu(&self) -> Task<Msg> {
        use byteui::native_menu::Item;
        let locale = crate::settings::language::code();
        let colors = color::current();
        let items: Vec<Item<Msg>> = {
            let Some(state) = self.todo.current_state() else {
                return Task::none();
            };
            let Some(idx) = state.detail_open_idx() else {
                return Task::none();
            };
            let Some(item) = state.items().get(idx) else {
                return Task::none();
            };
            let current = item.category_id;
            let entry = |label: String, selected: bool, category_id: Option<i64>| Item::Entry {
                icon: None,
                icon_color: None,
                label: if selected {
                    format!("✓ {label}")
                } else {
                    label
                },
                color: if selected { colors.gold } else { colors.body },
                enabled: true,
                msg: Msg::Todo(dozer_panel_todo::Message::DetailSetCategory(category_id)),
            };
            let mut items = vec![entry(
                dozer_panel_todo::i18n::t("category.uncategorized", "Uncategorized", locale),
                current.is_none(),
                None,
            )];
            for (depth, category) in dozer_panel_todo::view::category_rows(state.categories()) {
                items.push(entry(
                    format!("{}{}", "    ".repeat(depth), category.name),
                    current == Some(category.id),
                    Some(category.id),
                ));
            }
            items
        };
        let at = self.todo_menu_at();
        crate::adapters::native_menu::show_task(self.modal.slot.id(), items, at, false)
    }

    /// 非 macOS:没有原生菜单,弹窗菜单入口忽略(与其余面板的原生菜单同口径)。
    #[cfg(not(target_os = "macos"))]
    fn todo_detail_status_menu(&self) -> Task<Msg> {
        Task::none()
    }

    #[cfg(not(target_os = "macos"))]
    fn todo_detail_category_menu(&self) -> Task<Msg> {
        Task::none()
    }

    pub(super) fn on_native_todo(
        &mut self,
        event: crate::adapters::todo_native::Event,
    ) -> Task<Msg> {
        let Some(event) = self.todo.native.update(event) else {
            return Task::none();
        };
        let tasks: Vec<_> = self
            .todo
            .handle_webview_event(event)
            .into_iter()
            .map(|effect| self.on_todo_effect(effect))
            .collect();
        Task::batch([Task::batch(tasks), self.sync_native()])
    }

    /// 详情弹窗正文 webview 的回传:`Close` 关弹窗,`Content` 与列表页走同一套事件路由。
    /// 窗口与子视图的对账由每轮的 `sync_modal_window` 负责,这里不用再调 `sync_native`。
    pub(super) fn on_native_todo_detail(
        &mut self,
        event: crate::adapters::todo_detail_native::Event,
    ) -> Task<Msg> {
        let Some(page) = self.todo.detail_native.update(event) else {
            return Task::none();
        };
        match page {
            crate::adapters::todo_detail_native::PageEvent::Close => {
                self.on_todo(dozer_panel_todo::Message::DetailClose)
            }
            crate::adapters::todo_detail_native::PageEvent::Content(event) => {
                let tasks: Vec<_> = self
                    .todo
                    .handle_webview_event(event)
                    .into_iter()
                    .map(|effect| self.on_todo_effect(effect))
                    .collect();
                Task::batch(tasks)
            }
        }
    }

    pub(super) fn on_browser(
        &mut self,
        scope: crate::adapters::browser_scope::BrowserScope,
        message: dozer_panel_browser::Message,
    ) -> Task<Msg> {
        use crate::adapters::browser_scope::BrowserScope;
        let scope = message
            .result_project()
            .map(BrowserScope::Project)
            .unwrap_or(scope);
        let project = scope.project_id().and_then(|pid| {
            self.projects
                .open_ids()
                .contains(&pid)
                .then(|| self.projects.project_by_id(pid))
                .flatten()
        });
        let task = self.browser.update(scope, message, project.as_ref());
        Task::batch([task, self.sync_native()])
    }

    pub(super) fn on_browser_native(
        &mut self,
        event: crate::adapters::browser_native::Event,
    ) -> Task<Msg> {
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

    pub(super) fn on_browser_find_shortcut(&mut self) -> Task<Msg> {
        if let Some(scope) = self.visible_browser_scope() {
            self.browser.open_find(scope);
        }
        self.sync_native()
    }

    pub(super) fn on_browser_addr_edit(
        &mut self,
        scope: crate::adapters::browser_scope::BrowserScope,
        edit: crate::adapters::browser_addr_menu::AddrEdit,
    ) -> Task<Msg> {
        let project = scope.project_id().and_then(|pid| {
            self.projects
                .open_ids()
                .contains(&pid)
                .then(|| self.projects.project_by_id(pid))
                .flatten()
        });
        let task = self.browser.addr_edit(scope, edit, project.as_ref());
        Task::batch([task, self.sync_native()])
    }

    pub(super) fn on_browser_focus_frame(
        &mut self,
        scope: crate::adapters::browser_scope::BrowserScope,
    ) -> Task<Msg> {
        if self.visible_browser_scope() != Some(scope) {
            return Task::none();
        }
        // 同一个 16ms 探针顺带检查"导航迟迟没有开始"(池只在这里被问,面板不可见时不问)。
        self.browser.native.poll_stalled();
        self.browser.focus_frame(scope)
    }

    pub(super) fn on_browser_addr_focused(
        &mut self,
        scope: crate::adapters::browser_scope::BrowserScope,
        token: bytehost_core::request::RequestToken,
        focused: bool,
    ) -> Task<Msg> {
        let active = self.visible_browser_scope();
        self.browser.reset_inactive_focus(active);
        let still_open = scope
            .project_id()
            .is_none_or(|pid| self.projects.open_ids().contains(&pid));
        if active == Some(scope) && still_open {
            self.browser.on_addr_focused(scope, token, focused)
        } else {
            Task::none()
        }
    }
}
