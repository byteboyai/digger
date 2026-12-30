//! 启动:boot 与异步句柄接线。

use super::*;

/// 应用初始化:确保产品数据根、设置 ByteBoy2077 主题,异步取窗口尺寸。
pub fn boot() -> (ProductShell, Task<Msg>) {
    if let Err(e) = paths::ensure_data_root() {
        // 数据根不可用不 panic:产品壳仍可打开,只是无法持久化布局。
        // (转为可见提示由产品壳承载。)
        eprintln!("digger: 数据根不可用: {e}"); // cli-output
    }
    // 读回上次退出前的界面缩放;`BYTEUI_ICON_SCALE` 环境变量仍是显式覆盖(自检与探针靠它)。
    icon_size::init_scale(&paths::ui_scale_path());
    color::set_theme(color::ColorTokens::byteboy2077());
    font::set_theme(font::FontTokens::byteboy2077());

    let mut shell = ProductShell::new();
    // 用户上次选的主题(缺失 → 保持上面的默认值;损坏 → 回退并显示提示)。
    shell.settings.load_theme();
    shell.settings.load_language();
    // 写作台的源码 / 预览与大纲偏好也是全局的,和主题 / 语言同一处读盘。
    shell.markdown.load_view_prefs(paths::writing_view_path());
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
    let todo_task = boot_receiver_task(shell.todo.take_receiver(), Msg::Todo);
    let todo_detail_task = boot_receiver_task(shell.todo.take_detail_receiver(), Msg::TodoDetail);
    let native_todo = boot_receiver_task(shell.todo.native.take_receiver(), |event| {
        Msg::NativeTodo(event)
    });
    let native_todo_detail =
        boot_receiver_task(shell.todo.detail_native.take_receiver(), |event| {
            Msg::NativeTodoDetail(event)
        });
    let native_memory = boot_receiver_task(shell.memory_web.take_receiver(), |event| {
        Msg::NativeMemory(event)
    });
    let markdown_task = boot_receiver_task(shell.markdown.take_receiver(), Msg::Markdown);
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
        Msg::PreviewEvent,
    );
    // 非 Git 目录的旧式监听(只树刷新;Git 目录走 runtime)。
    let fs_task = boot_receiver_task(shell.files.take_fs_receiver(), Msg::FilesFsChanged);
    // GitRuntime 回投:订阅完成 / 监听批次 / 快照。
    let git_task = boot_receiver_task(shell.git_rx.lock().unwrap().take(), |message| message);
    // 「删除项目」的后台结果回流(库的 `spawn_delete_project` 在结束回调里投递)。
    let delete_task = boot_receiver_task(shell.take_delete_receiver(), |next| next);
    // S6a:守护进程拉起。异步调 ensure,结果转成 Msg::AgentShell::Ensured。
    let daemon_task = daemon_ensure_task();
    // Agent 面板的后台回投(输出/状态/Attached/失败):一条持续到进程结束的 iced 流。
    let agent_task = boot_receiver_task(shell.agent.take_receiver(), |(pid, m)| Msg::Agent(pid, m));
    let group_chat_task = boot_receiver_task(shell.group_chat.take_receiver(), Msg::GroupChat);
    let conversations_task = boot_receiver_task(shell.conversations.take_receiver(), |(pid, m)| {
        Msg::Conversations(pid, m)
    });
    let browser_native_task = boot_receiver_task(shell.browser.native.take_receiver(), |event| {
        Msg::BrowserNative(event)
    });
    let browser_find_task = boot_receiver_task(shell.browser.take_find_shortcut_receiver(), |()| {
        Msg::BrowserFindShortcut
    });
    let browser_zoom_task = boot_receiver_task(
        shell.browser.take_zoom_shortcut_receiver(),
        Msg::BrowserZoomShortcut,
    );
    let browser_task = boot_receiver_task(shell.browser.take_receiver(), |(scope, m)| {
        Msg::Browser(scope, m)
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
            todo_detail_task,
            native_todo,
            native_todo_detail,
            native_memory,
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
            browser_zoom_task,
            browser_native_task,
            conversations_import_task,
            review_native_task,
            group_chat_native_task,
            preview_cmds_task,
            Task::batch(initial),
        ]),
    )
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

/// 入口用:初始窗口尺寸 = 上次退出时保存的尺寸(没有就是默认尺寸)。
pub fn default_window_size_for_boot() -> Size {
    let (w, h) = shell::load(&paths::shell_path()).model().window();
    Size::new(w, h)
}

/// 拉起/连接 `diggerd`(boot 与「重试」共用同一条路径)。
fn daemon_ensure_task() -> Task<Msg> {
    daemon_ensure_shell_task().map(Msg::AgentShell)
}
