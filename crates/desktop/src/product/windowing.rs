//! 窗口状态、项目页签与布局保存、原生视图同步、退出流程。

use super::*;

/// A native menu can unfocus the window without minimizing it. Events only ask
/// for an OS sample; the guarded response changes review visibility.
pub(super) fn window_state_event(
    event: iced::Event,
    _: iced::event::Status,
    id: window::Id,
) -> Option<Msg> {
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

impl ProductShell {
    /// 落盘当前骨架状态(退出 / 布局变化时调用)。失败不 panic,记入 boot_note。
    /// 磁盘上是**不支持的高版本**布局时**拒绝回写**(复盘发现 4:绝不覆盖原文件)。
    ///
    /// 有当前项目时布局写到该项目自己的文件,窗口大小仍写全局 `shell.json`;没有项目时整份写全局。
    pub(super) fn save_shell(&mut self) {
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
    pub(super) fn project_shell_path_for(&self, id: i64) -> Option<PathBuf> {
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

    /// 当前项目从 `before` 换成了现在这个(页签点击 / 关闭 / 删除 / 列表修剪都走这里):
    /// 把**旧**项目的布局落到它自己的文件(`save_old`,已删除的项目不写),换上新项目的布局,
    /// 并让 Project 面板跟到新项目。当前项目没变时什么都不做。
    pub(super) fn on_current_project_changed(&mut self, before: Option<i64>, save_old: bool) {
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
    pub(super) fn query_window_state(&mut self) -> Task<Msg> {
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

    /// 浏览器原生层这一帧的输入:范围、承载它的骨架与面板、以及面板内容矩形。
    ///
    /// 首页浏览器在 `home_shell` 的右区,工作区浏览器在 `shell` 的 `digger.browser`
    /// 面板里——这是"首页浏览器的网页位置对得上"的唯一来源,单独成函数方便钉死。
    pub(super) fn browser_native_inputs(&self) -> crate::adapters::browser::NativeInputs {
        let metrics = if self.page == Page::Home {
            super::home::home_metrics()
        } else {
            metrics_from_theme()
        };
        let content_of = |model: &ShellModel, panel: &PanelId| -> Option<Rect> {
            let side = model.side_of(panel)?;
            if model.selected(side) != panel {
                return None;
            }
            model.rects(&metrics).content(side).map(|rect| {
                crate::panel_surface::content_rect(
                    rect,
                    crate::panel_surface::is_maximized(model, side),
                )
            })
        };
        let closing = self.closing;
        let (shell, panel, content, native_radius) = if self.page == Page::Home {
            let panel = shell::home_browser_id();
            let content = content_of(&self.home_shell, &panel);
            (
                Some(self.home_shell.clone()),
                panel,
                content,
                crate::panel_surface::native_radius(false),
            )
        } else {
            let panel = shell::browser_id();
            let content = content_of(&self.shell, &panel);
            (
                Some(self.shell.clone()),
                panel,
                content,
                crate::panel_surface::native_radius(self.shell.maximized().is_some()),
            )
        };
        crate::adapters::browser::NativeInputs {
            shell,
            panel,
            metrics,
            scope: self.browser_scope(),
            content,
            corner_radius: native_radius,
            window_active: !closing && !self.window_minimized,
            overlay_open: if self.page == Page::Home {
                self.home_overlay_open()
            } else {
                self.chat_overlay_open()
            },
        }
    }

    /// 原生 webview 的位置与可见性:矩形取自骨架的面板内容矩形(外框 − 外边距 − 内边距;放大态是放大盒子),
    /// 再各自减掉面板自己头部占的高度。**骨架负责"在哪、看不看得见",面板只负责自己头部多高。**
    pub(super) fn sync_native(&mut self) -> Task<Msg> {
        if let Some(state) = self.todo.current_state() {
            self.group_chat.composer_height_px = state.add_input_height();
        }
        let Some(window) = self.window else {
            return Task::none();
        };
        let rects = self.shell.rects(&metrics_from_theme());
        let content_of = |panel: &PanelId| -> Option<Rect> {
            // 首页盖住整个窗口:工作区面板的原生网页一律停放。
            if self.page == Page::Home {
                return None;
            }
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
        let memory_rect = content_of(&shell::project_id()).and_then(|body| {
            let side = self.shell.side_of(&shell::project_id())?;
            let slot = shell::pair_rects(&self.shell, side)?.second;
            let header = super::routing::MEMORY_HEADER_HEIGHT;
            let rect = Rect::new(slot.x, slot.y + header, slot.w, (slot.h - header).max(1.0));
            Some(logical(crate::panel_surface::native_rect(
                rect,
                body,
                native_radius,
            )))
        });
        let memory_payload = self
            .projects
            .current_project_id()
            .filter(|_| !closing && !self.window_minimized)
            .and_then(|pid| self.project.memory_payload(pid, now_ms()));
        let memory_task = self
            .memory_web
            .sync(window, memory_rect, chat_overlay, memory_payload)
            .map(Msg::NativeMemory);
        let browser_inputs = self.browser_native_inputs();
        let browser_task = self.browser.sync_native(window, browser_inputs);
        let preview_tasks = self.sync_preview_native(&rects, closing);
        Task::batch([
            browser_task,
            chat_task,
            usage_task,
            markdown_task,
            todo_task,
            memory_task,
            review_task,
            Task::batch(preview_tasks),
        ])
    }

    pub(super) fn begin_exit(&mut self) -> Task<Msg> {
        if self.closing {
            return Task::none();
        }
        self.closing = true;
        self.save_shell();
        self.apps.prepare_shutdown();
        // 关窗口只 detach:abort 转发,会话随 `diggerd` 存活。
        self.agent.prepare_shutdown();
        let parent_closed = self.settings.parent_closed();
        let settings = self.apply_settings_effects(parent_closed);
        // 退出时弹窗窗口不能留下:`desired_modal` 在 `closing` 时为空,对账会把它关掉。
        Task::batch([settings, self.sync_modal_window()])
    }

    pub(super) fn finish_shutdown_if_safe(&mut self) -> Task<Msg> {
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

    pub(super) fn on_window_ready(&mut self, id: window::Id, size: Size) -> Task<Msg> {
        self.window = Some(id);
        crate::set_main_window(Some(id));
        self.window_minimized = false;
        self.install_browser_menus();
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

    pub(super) fn on_window_animation_focus(&mut self, id: window::Id, focused: bool) -> Task<Msg> {
        if self.window == Some(id) && !self.closing {
            self.animation_focused = focused;
            if !focused {
                self.settings_button_hovered = false;
                self.home_button_hovered = false;
            }
            Task::batch([self.restyle_window(), self.query_window_state()])
        } else {
            Task::none()
        }
    }

    pub(super) fn on_window_state_refresh(&mut self, id: window::Id) -> Task<Msg> {
        if self.window == Some(id) && !self.closing {
            Task::batch([
                self.restyle_window(),
                self.query_window_state(),
                self.sync_settings_overlay(),
                self.sync_modal_overlay(),
            ])
        } else {
            Task::none()
        }
    }

    pub(super) fn on_window_state_sample(
        &mut self,
        id: window::Id,
        request: u64,
        minimized: Option<bool>,
        size: Option<Size>,
    ) -> Task<Msg> {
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

    pub(super) fn on_window_closed(&mut self, id: window::Id) -> Task<Msg> {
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
                return task.chain(Task::done(Msg::Settings(crate::settings::Message::Open(
                    None,
                ))));
            }
            task
        } else if self.is_calendar_window(id) {
            // 计划日期日历窗口真的销毁了。
            self.on_calendar_closed(id)
        } else {
            // 模态对话框窗口真的销毁了。
            self.on_modal_closed(id)
        }
    }

    pub(super) fn on_lifecycle(&mut self, phase: crate::lifecycle_selftest::Phase) -> Task<Msg> {
        let Some(mut driver) = self.lifecycle.take() else {
            return Task::none();
        };
        let task = driver.advance(self, phase);
        self.lifecycle = Some(driver);
        task
    }

    pub(super) fn on_close_requested(&mut self, id: window::Id) -> Task<Msg> {
        if self.settings.window == Some(id) {
            self.close_settings()
        } else if self.window == Some(id) {
            self.begin_exit()
        } else {
            Task::none()
        }
    }

    pub(super) fn on_projects(&mut self, m: crate::projects::Message) -> Task<Msg> {
        #[cfg(target_os = "macos")]
        if matches!(m, crate::projects::Message::AddMenu) {
            return self.show_native_add_menu();
        }
        // 打开/切换项目:若「项目」面板此刻就在眼前,立刻把它切到新项目
        // (否则要等下一次切入才拉数据——用户刚打开的项目看着是空的)。
        let before = self.projects.current_project_id();
        let open_before: Vec<i64> = self.projects.open_ids().to_vec();
        // 这些消息成功之后要离开首页;`Close` / 首次读回注册表之后可能反过来要进首页。
        let leaves_home = matches!(
            &m,
            crate::projects::Message::Activate(_) | crate::projects::Message::Opened(Ok(Some(_)))
        );
        let maybe_enter_home = matches!(
            &m,
            crate::projects::Message::Close(_) | crate::projects::Message::Listed(Ok(_))
        );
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
        let was_home = leaves_home && self.page == Page::Home;
        if leaves_home {
            self.leave_home();
        }
        self.on_current_project_changed(before, true);
        let task = if was_home {
            Task::batch([task, self.activate_visible_after_home()])
        } else {
            task
        };
        // 自检夹具没有项目也应留在工作区:首页会停放原生 webview,夹具就读不到真实状态。
        if maybe_enter_home
            && !self.writing_fixture
            && should_enter_home(self.projects.open_ids().len(), self.page)
        {
            return Task::batch([task, self.enter_home()]);
        }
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

    pub(super) fn on_tick(&mut self) -> Task<Msg> {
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

    pub(super) fn on_left_button(&mut self, down: bool) -> Task<Msg> {
        self.left_down = down;
        if !down && self.files.tree_drag_active() {
            let project_id = self.projects.current_project_id();
            let (shift, command) = (self.modifiers.shift(), self.modifiers.command());
            return self.files.release_tree_drag(shift, command, project_id);
        }
        Task::none()
    }
}

#[cfg(target_os = "macos")]
impl ProductShell {
    /// 顶栏"＋"的原生菜单(与 Dozer 一致):当前页签置顶,历史项目,分隔线,"打开项目文件夹…"。
    /// 历史项目走 `FolderPicked`:重新登记同一路径并开页签,不另起一条打开路径。
    fn show_native_add_menu(&mut self) -> Task<Msg> {
        use byteui::interaction::icons::IconKind;
        use byteui::native_menu::Item;
        let tokens = byteui::theme::color::current();
        let mut items: Vec<Item<Msg>> = Vec::new();
        let projects = self.projects.add_menu_projects();
        for p in &projects {
            if p.active {
                items.push(Item::Entry {
                    icon: Some(IconKind::ChevronRight),
                    icon_color: Some(tokens.cream),
                    label: p.name.clone(),
                    color: tokens.cream,
                    enabled: true,
                    msg: Msg::Projects(crate::projects::Message::Activate(p.id)),
                });
            } else {
                items.push(Item::Entry {
                    icon: None,
                    icon_color: None,
                    label: p.name.clone(),
                    color: tokens.body,
                    enabled: !p.missing,
                    msg: Msg::Projects(crate::projects::Message::FolderPicked(Some(
                        p.path.clone(),
                    ))),
                });
            }
        }
        if !items.is_empty() {
            items.push(Item::Separator);
        }
        items.push(Item::entry(
            Some(IconKind::FolderOpenDot),
            "打开项目文件夹…",
            Msg::Projects(crate::projects::Message::PickFolder),
        ));
        items.push(Item::entry(
            Some(IconKind::FolderPlus),
            "创建项目…",
            Msg::Projects(crate::projects::Message::NewProject),
        ));
        let at = (self.last_cursor.x, self.last_cursor.y);
        crate::adapters::native_menu::show_task(self.window, items, at, false)
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
