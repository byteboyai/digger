//! 终端与 agent 页签:输入、输入法、会话恢复与页签菜单。

use super::*;
use iced::widget::column;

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
pub(super) fn agent_event(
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
            // 缩放快捷键先于终端输入与"终端输入被屏蔽"的判断:任何面板里都能缩放,也不会漏进终端。
            if let Some(zoom) = super::zoom::zoom_message(&event) {
                return Some(zoom);
            }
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

/// Agent 卡片"当前工作内容"的反查源:Digger 一期没有待办派发记录。
struct NoTasks;

impl dozer_panel_agent::adapter::TaskTitleSource for NoTasks {
    fn task_title_for_session(&self, _session_id: &str) -> Option<String> {
        None
    }
}

/// 静态实例:库的 `CardCtx` 借 `'a`,返回的元素不能引用函数栈上的临时值。
static NO_TASKS: NoTasks = NoTasks;

/// 同上,但给 `AgentShell::update` 的重试回调用(它只认壳消息)。
pub(super) fn daemon_ensure_shell_task() -> Task<crate::adapters::agent::AgentShellMsg> {
    Task::perform(
        async {
            let daemon = crate::daemon::Daemon::new();
            daemon.ensure().await.map_err(|e| e.to_string())
        },
        crate::adapters::agent::AgentShellMsg::Ensured,
    )
}

impl ProductShell {
    /// 消失的项目页签:abort 转发并 kill 该项目全部会话。
    pub(super) fn close_agent_for(&mut self, before: &[i64]) {
        for id in before
            .iter()
            .copied()
            .filter(|id| !self.projects.open_ids().contains(id))
        {
            let _ = self.agent.close_project(id);
        }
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

    /// 关闭溢出下拉:产品态清掉,并让库把 `term_tab_overflow_anchor` 也归零。
    pub(super) fn dismiss_agent_overflow(&mut self) {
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
    pub(super) fn agent_view(&self, area: &BodyArea) -> Element<'_, Msg> {
        let Some(project) = self.projects.current_project() else {
            return self.agent.shell.view(false).map(Msg::AgentShell);
        };
        if !self.agent.pair_ready(Some(project.id)) {
            return self.agent.shell.view(true).map(Msg::AgentShell);
        }
        let state = &self.agent.states[&project.id];
        let pid = project.id;
        crate::adapters::agent::set_current_agent_project(pid);
        let display = crate::adapters::agent_display::AgentDisplay {
            panel: &self.agent,
            pid,
            term_style: &self.term_style,
            locale: crate::settings::language::code(),
            tab_drag_epoch: self.tab_drag_epoch,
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
                // Digger 还没接面板 alert(内联审批条),槽位留空。
                alert: None,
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
                        self.shell.window().0,
                    )
                },
            );
        match confirm.filter(|_| !super::modal_window::enabled()) {
            Some(card) => iced::widget::stack![body, card].into(),
            None => body,
        }
    }

    /// 回合结束:只在 Project 面板可见、且是当前项目、且状态已存在时刷新记忆。
    pub(super) fn on_agent_turn_ended(&mut self, pid: i64) {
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
    pub(super) fn current_agent_block(&self) -> Option<Rect> {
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
    pub(super) fn current_agent_grid(&self) -> Option<(u16, u16)> {
        let block = self.current_agent_block()?;
        Some(crate::adapters::agent_layout::grid(
            block,
            &crate::adapters::agent_display::terminal_pane_style(),
            crate::adapters::agent_layout::tab_bar_height(),
            &self.term_style,
        ))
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

    pub(super) fn on_agent_shell(&mut self, m: crate::adapters::agent::AgentShellMsg) -> Task<Msg> {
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

    pub(super) fn on_agent(
        &mut self,
        pid: i64,
        m: dozer_panel_agent::update::Message,
    ) -> Task<Msg> {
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

    pub(super) fn on_agent_restored(
        &mut self,
        pid: i64,
        payload: crate::adapters::agent::RestoredResult,
    ) -> Task<Msg> {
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

    pub(super) fn on_agent_key(&mut self, event: iced::keyboard::Event) -> Task<Msg> {
        if self.agent_keys_blocked() {
            return Task::none();
        }
        let visible = self.panel_visible(&shell::agent_id());
        let project = self.projects.current_project();
        self.agent.on_key(&event, visible, project, self.closing)
    }

    pub(super) fn on_agent_paste(&mut self, pid: i64, text: String) -> Task<Msg> {
        let project = self
            .projects
            .project_by_id(pid)
            .filter(|p| self.projects.open_ids().contains(&p.id));
        self.agent.paste(pid, text, project.as_ref())
    }

    pub(super) fn on_agent_ime_commit(&mut self, pid: i64, text: String) -> Task<Msg> {
        let project = self
            .projects
            .project_by_id(pid)
            .filter(|p| self.projects.open_ids().contains(&p.id));
        self.agent.commit_ime(pid, &text, project.as_ref())
    }

    pub(super) fn on_agent_cursor_left(&mut self) -> Task<Msg> {
        self.agent.clear_hover();
        // 光标离开窗口 / 窗口失焦:没有 leave 事件可等,预览页签的悬停也一并清掉。
        self.preview_hover.clear();
        Task::none()
    }

    /// 任一页签栏(Agent 终端 / 文件与 Project 预览 / 浏览器)此刻在拖。
    pub(super) fn tab_bar_dragging(&self) -> bool {
        self.agent_tab_dragging
            || self.preview.as_ref().is_some_and(|hub| hub.tab_dragging())
            || self.browser.tab_dragging()
    }

    /// 在页签栏之外收到松手:递增代次让各页签栏结束拖拽,并清掉所有拖拽标志(网页随之恢复)。
    pub(super) fn end_tab_drag(&mut self) {
        self.tab_drag_epoch = self.tab_drag_epoch.wrapping_add(1);
        self.agent_tab_dragging = false;
        if let Some(hub) = self.preview.as_mut() {
            hub.end_tab_drag();
        }
        self.browser.end_tab_drag();
    }

    pub(super) fn on_agent_escape(&mut self) -> Task<Msg> {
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
}
