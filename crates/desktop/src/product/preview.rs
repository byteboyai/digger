//! 预览、文件、项目面板(三者配对联动)与写字台分支的处理。

use super::*;
use iced::widget::column;

/// 把"后台接收端 → 持续 iced 流"的同型样板收成一份:发送方全部释放后流自然结束。
/// 树/预览只重读可见路径;Git 状态仍由 runtime 保守失效。
pub(super) fn digger_path_visible(root: &std::path::Path, path: &std::path::Path) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path);
    !rel.components()
        .filter_map(|component| component.as_os_str().to_str())
        .any(|name| dozer_panel_files::fs::HIDDEN.contains(&name))
}

/// 名称编辑框焦点探针的订阅数据(项目 id 作 key:切项目就换一条订阅)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct NameFocusProbe(pub(super) i64);

impl ProductShell {
    /// 文件面板的库消息入口。
    ///
    /// 库里有几条消息的 `update` 是 `unreachable!`——它们**必须由宿主拦截**(跨内核边界):
    /// `TreeRowPress` / `TreeDragRelease` / `TreeRowDoubleClick` / `CopyPath` / `TextInputMenuOpen` /
    /// `FileDiscardRequest` / `RequestSendToAgentTerminal`。漏一条,用户一点就崩溃
    /// (2026-10-20:单击文件名崩溃,就是 `TreeRowPress` 原样进了库)。这里逐条处理,其余才交给库。
    pub(super) fn on_files_message(&mut self, message: dozer_panel_files::Message) -> Task<Msg> {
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
                return self.preview_open(ViewerPanel::Files, &path, None);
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
            | F::FileDiscardRequest(_)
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
                task = Task::batch([task, self.preview_open(ViewerPanel::Files, path, None)]);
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
    pub(super) fn sync_preview_context(&mut self, immediate: bool) {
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
    pub(super) fn start_preview_poller(&mut self) {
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

    pub(super) fn preview_open(
        &mut self,
        panel: ViewerPanel,
        path: &Path,
        line: Option<usize>,
    ) -> Task<Msg> {
        let Some(project) = self.projects.current_project().cloned() else {
            return Task::none();
        };
        if let Some(preview) = self.preview.as_mut() {
            preview.open(panel, &project, path.to_path_buf(), line);
        }
        if panel == ViewerPanel::Project {
            self.project.show_file_preview(&project);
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
        let mut display = preview_display(current.id, epoch, self.tab_drag_epoch);
        display.hover = self.preview_hover.current();
        self.preview_displays[slot].set(display);
        // SAFETY: 见 `preview_displays` 字段说明——槽位在壳的生命周期内地址
        // 固定,里面是 `Copy` 的纯数据;内容在本帧内不会再被写。
        let display: &'a crate::adapters::preview_display::PreviewDisplay<'a> =
            unsafe { &*self.preview_displays[slot].as_ptr() };
        crate::adapters::preview_display::pane(display, state, panel, current, Length::Fill)
    }

    pub(super) fn markdown_view(&self) -> Element<'_, Msg> {
        // 条在上;下面留空,原生 webview 由 `sync_native` 摆在条的下方。
        column![
            self.markdown.view().map(Msg::Markdown),
            iced::widget::Space::new().height(Length::Fill)
        ]
        .into()
    }

    /// 此刻有没有 iced 浮层会被原生预览 webview 盖住:任一预览面板的页签溢出菜单、Files 的右键菜单 /
    /// 对话框、Project 的删除确认卡。
    pub(super) fn preview_overlay_open(&self) -> bool {
        let Some(project) = self.projects.current_project() else {
            return false;
        };
        let overflow = |panel: ViewerPanel| {
            self.preview
                .as_ref()
                .and_then(|hub| hub.state(panel, project.id))
                .is_some_and(|state| state.overflow_anchor.is_some())
        };
        // 页签拖拽进行中也停放原生页面:原生页面收不到也不转发松手,拖进页面区松手会让拖拽永远结束不了。
        self.tab_bar_dragging()
            || overflow(ViewerPanel::Files)
            || overflow(ViewerPanel::Project)
            || self.files.menu().is_some()
            // 文件的移动 / 删除确认是独立弹窗窗口,不再停放网页;只有退回窗内弹窗的平台才要停放。
            || (!super::modal_window::enabled() && self.files.has_modal())
            || self.project.delete_card(project.id).is_some()
    }

    /// 预览原生页面此刻服务的项目。首页盖住整个窗口,工作区的预览页面不该留在上面:
    /// 与"没有项目"同样处理,同步空清单把它们销毁。
    pub(super) fn preview_project_now(&self, closing: bool) -> Option<dozer_model::ProjectInfo> {
        let current = self
            .projects
            .current_project()
            .filter(|_| self.page == Page::Workspace);
        preview_project(current, closing)
    }

    /// 预览面板的原生页面:配对第二块(预览)的位置 = 骨架算好的 slot 再扣掉页签条 +
    /// 内容区自己画出来的内边距(与库的 `view::pane` 同口径,见 [`preview_webview_rect`])。
    /// 面板不可见 / 没有当前项目 / 正在关闭时清单为空,宿主销毁全部页面(D4)。
    ///
    /// 返回要等窗口线程建好页面之后再回投的注入任务:新建的句柄在 `window::run`
    /// 闭包里才出现,同一轮 `evaluate_script` 打不进还不存在的页面。
    pub(super) fn sync_preview_native(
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
        let Some(project) = self.preview_project_now(closing) else {
            let host = preview.host().clone();
            self.preview = Some(preview);
            return vec![native_preview_task(window, host, Vec::new(), Vec::new())];
        };
        let project_covered = self.project.memory_front(project.id);
        let tasks = Self::preview_native_tasks(
            &mut preview,
            &self.shell,
            rects,
            &project,
            window,
            overlay_open,
            project_covered,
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
        project_covered: bool,
    ) -> Vec<Task<Msg>> {
        let desired = collect_preview_desired(
            preview,
            shell,
            rects,
            project,
            overlay_open,
            project_covered,
        );
        // 建 / 挪 / 销毁在窗口线程内同步完成;脚本注入排在它之后。
        let host = preview.host().clone();
        let mut scripts = Vec::new();
        for panel in [ViewerPanel::Files, ViewerPanel::Project] {
            scripts.extend(preview.host_scripts(panel, project.id));
        }
        vec![native_preview_task(window, host, desired, scripts)]
    }

    pub(super) fn project_view(&self, area: &BodyArea) -> Element<'_, Msg> {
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
        // 点开了记忆:右半边换成记忆详情(上面一行返回条),文件预览暂时让位。
        let right = match current.filter(|p| self.project.memory_front(p.id)) {
            Some(p) => self.memory_view(p.id),
            None => self.preview_pane(ViewerPanel::Project),
        };
        let body: Element<'_, Msg> = pair_view(
            area,
            list,
            right,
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

    fn memory_view(&self, project_id: i64) -> Element<'_, Msg> {
        let back = iced::widget::button(
            iced::widget::text(if crate::settings::language::code().starts_with("zh") {
                "× 关闭记忆"
            } else {
                "× Close memory"
            })
            .size(byteui::theme::font::caption()),
        )
        .style(iced::widget::button::text)
        .on_press(Msg::Project(
            dozer_panel_project::Message::MemoryDetailClose,
        ));
        let head = container(back)
            .width(Length::Fill)
            .height(Length::Fixed(super::routing::MEMORY_HEADER_HEIGHT))
            .align_x(iced::alignment::Horizontal::Right);
        let pane = self
            .project
            .memory_pane(project_id)
            .unwrap_or_else(|| iced::widget::space().into());
        iced::widget::column![head, pane].into()
    }

    pub(super) fn files_view(&self, area: &BodyArea) -> Element<'_, Msg> {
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

    /// 把 Project 面板切到当前项目(切入面板 / 换项目页签时都走这里)。没有项目时什么都不做。
    pub(super) fn activate_project_panel(&mut self) {
        let Some(project) = self.projects.current_project().cloned() else {
            return;
        };
        self.project.activate(&project);
        self.request_git_refresh();
    }

    /// 把「文件」面板的树根切到当前项目。没有项目时清空。
    pub(super) fn activate_files_panel(&mut self) {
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

    /// 当前项目切换时重建 runtime 订阅;关闭项目时退订。
    pub(super) fn sync_git_subscription(&mut self) {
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

    pub(super) fn on_git_runtime(&mut self, event: dozer_git_runtime::RuntimeEvent) {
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

    pub(super) fn on_preview(
        &mut self,
        panel: dozer_panel_preview::ViewerPanel,
        project_id: i64,
        epoch: u64,
        message: dozer_panel_preview::Message,
    ) -> Task<Msg> {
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
        if !hover_survives_tab_change(tabs_before, self.preview_tab_count(panel, project_id)) {
            self.preview_hover.clear();
        }
        self.sync_preview_context_from_hub();
        // 文件页签右键:库只报路径,菜单由 Files 库的页签菜单弹出。
        let menus = self
            .preview
            .as_mut()
            .map(|hub| hub.drain_tab_menus())
            .unwrap_or_default();
        let mut tasks: Vec<Task<Msg>> = menus
            .into_iter()
            .map(|(panel, path)| {
                let kind = if panel == ViewerPanel::Project {
                    dozer_panel_files::adapter::PreviewKind::Project
                } else {
                    dozer_panel_files::adapter::PreviewKind::Files
                };
                Task::done(Msg::Files(dozer_panel_files::Message::TabContextMenuOpen {
                    kind,
                    path,
                }))
            })
            .collect();
        // 页签状态变了:原生页面的清单 / 编辑命令要在同一帧里跟上。
        tasks.push(self.sync_native());
        Task::batch(tasks)
    }

    pub(super) fn on_preview_commands_fetched(&mut self, message: PreviewCommands) -> Task<Msg> {
        let (pid, commands) = message;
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

    pub(super) fn on_preview_event(
        &mut self,
        event: crate::adapters::preview_native::Event,
    ) -> Task<Msg> {
        match event {
            crate::adapters::preview_native::Event::Ipc { message, .. } => {
                // 预览页面拿着键盘焦点时 iced 收不到按键,页面脚本把 Ctrl+加 / 减 / 1 经 IPC 交还。
                if let Some(action) = zoom_action_of(&message) {
                    return Task::done(Msg::Zoom(action));
                }
                let Some(event) = crate::adapters::preview_native::host_event(&message).cloned()
                else {
                    return Task::none();
                };
                let (Some(panel), Some(project_id)) = (event.panel(), event.project_id()) else {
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
        }
    }

    pub(super) fn on_files_fs_changed(
        &mut self,
        change: crate::adapters::files::FsChange,
    ) -> Task<Msg> {
        if Some(change.project_id) == self.projects.current_project_id() {
            if change.refs_changed {
                self.reconcile_git_mode();
            }
            self.files.fs_changed(&change)
        } else {
            Task::none()
        }
    }

    pub(super) fn on_files_tree_refresh(
        &mut self,
        project_id: i64,
        owner: u64,
        generation: u64,
        snapshots: Vec<dozer_panel_files::fs::DirSnapshot>,
    ) -> Task<Msg> {
        if self.projects.current_project_id() == Some(project_id)
            && let Some(next) = self.files.apply_tree_refresh(owner, generation, snapshots)
        {
            self.spawn_files_tree_refresh(next);
        }
        Task::none()
    }

    pub(super) fn on_git_subscribed(
        &mut self,
        project_id: i64,
        request: u64,
        token: dozer_git_runtime::SubscriptionToken,
    ) -> Task<Msg> {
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

    pub(super) fn on_project_focus_frame(&mut self, id: i64) -> Task<Msg> {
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

    pub(super) fn on_project(&mut self, m: dozer_panel_project::Message) -> Task<Msg> {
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
            PM::OpenLink(path) => return self.preview_open(ViewerPanel::Project, &path, None),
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

    pub(super) fn on_project_link_picked(
        &mut self,
        target: dozer_panel_project::links::LinkTarget,
        picked: Option<PathBuf>,
    ) -> Task<Msg> {
        match (target, picked) {
            (target, Some(path)) => {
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
            (_, None) => Task::none(),
        }
    }

    pub(super) fn on_native_memory(
        &mut self,
        event: crate::adapters::memory_web::Event,
    ) -> Task<Msg> {
        let Some(event) = self.memory_web.update(event) else {
            return Task::none();
        };
        let Some(pid) = self.projects.current_project_id() else {
            return Task::none();
        };
        let tasks: Vec<_> = self
            .project
            .memory_messages(pid, event)
            .into_iter()
            .map(|message| self.on_project(message))
            .collect();
        Task::batch(tasks)
    }

    pub(super) fn on_project_pointer_down(&mut self) -> Task<Msg> {
        let Some(project) = self.projects.current_project().cloned() else {
            return Task::none();
        };
        if self.project.is_editing(project.id) {
            self.project.blur_editors(&project);
            self.flush_project_notices();
        }
        Task::none()
    }

    pub(super) fn on_project_delete_done(
        &mut self,
        project_id: i64,
        deregistered: bool,
        errors: Vec<String>,
    ) -> Task<Msg> {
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

    pub(super) fn on_markdown(&mut self, message: crate::markdown::Message) -> Task<Msg> {
        match message {
            crate::markdown::Message::HostTransitionReady(token, result) => {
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
            m => {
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
        }
    }

    pub(super) fn on_edit_writing_file(&mut self, pid: i64, path: PathBuf) -> Task<Msg> {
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
}

/// 页面 IPC 里的缩放请求翻成产品的缩放动作。
fn zoom_action_of(
    message: &dozer_panel_preview::host_ipc::IpcMessage,
) -> Option<super::zoom::ZoomAction> {
    use dozer_panel_preview::host_ipc::IpcMessage;
    match message {
        IpcMessage::ZoomIn => Some(super::zoom::ZoomAction::In),
        IpcMessage::ZoomOut => Some(super::zoom::ZoomAction::Out),
        IpcMessage::ZoomReset => Some(super::zoom::ZoomAction::Reset),
        _ => None,
    }
}

#[cfg(test)]
mod zoom_ipc_tests {
    use super::*;
    use dozer_panel_preview::host_ipc::IpcMessage;

    #[test]
    fn page_zoom_ipc_becomes_a_product_zoom_action() {
        use super::super::zoom::ZoomAction;
        assert_eq!(zoom_action_of(&IpcMessage::ZoomIn), Some(ZoomAction::In));
        assert_eq!(zoom_action_of(&IpcMessage::ZoomOut), Some(ZoomAction::Out));
        assert_eq!(
            zoom_action_of(&IpcMessage::ZoomReset),
            Some(ZoomAction::Reset)
        );
        assert_eq!(zoom_action_of(&IpcMessage::Focus), None);
    }
}
