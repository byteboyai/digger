//! 设置窗口:打开 / 关闭 / Esc、消息处理与各设置页视图。

use super::*;
use iced::widget::column;

impl ProductShell {
    /// 共享设置页文案:Digger 本期没有 i18n,统一用共享层英文回退。
    fn settings_text() -> bytehost_settings_ui::Text<'static> {
        bytehost_settings_ui::Text::new(&crate::settings::shared_text)
    }

    /// 打开设置窗口(或激活已存在的窗口)。`target` 不可用时由注册表回退。
    ///
    /// 生命周期由共享 `DialogController` 决定:产品只执行 `Create` / `Activate` /
    /// `Destroy`,并把原生结果回灌。重复打开不会创建第二个窗口。
    pub(super) fn open_settings(&mut self, target: Option<bytehost_settings::PageId>) -> Task<Msg> {
        let effects = self.settings.open(target.as_ref());
        let activate = self.activate_settings_page();
        Task::batch([activate, self.apply_settings_effects(effects)])
    }

    /// 执行共享对话框命令。`Create` 建 iced 窗口后立即挂成主窗的 AppKit 子窗口;
    /// `Destroy` 关闭句柄并回报 `Closed`,保证控制器不会停在 Closing。
    pub(super) fn apply_settings_effects(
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
    pub(super) fn sync_settings_overlay(&self) -> Task<Msg> {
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

    pub(super) fn close_settings(&mut self) -> Task<Msg> {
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

    pub(super) fn update_settings(&mut self, msg: crate::settings::Message) -> Task<Msg> {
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
    pub(super) fn settings_failure_banner(&self) -> Option<Element<'_, Msg>> {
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

    pub(super) fn on_settings_escape(&mut self, id: window::Id) -> Task<Msg> {
        if self.settings.window == Some(id) {
            self.escape_settings()
        } else {
            // 模态对话框窗口的 Esc:取消这个弹窗。
            self.on_modal_escape(id)
        }
    }

    pub(super) fn on_apps(&mut self, message: crate::apps::Message) -> Task<Msg> {
        match message {
            crate::apps::Message::OpenSettings => {
                self.open_settings(Some(crate::settings::apps_page_id()))
            }
            m => {
                let task = self.apps.update(m).map(Msg::Apps);
                let finish = if self.closing {
                    self.finish_shutdown_if_safe()
                } else {
                    Task::none()
                };
                Task::batch([task, finish])
            }
        }
    }
}
