use super::*;

/// 全部生产源码;`product.rs` 在最前。按源码文本做"只出现一次 / 完全不出现"
/// 的断言必须读它,否则代码搬进子模块后断言会变成空检查。
const PRODUCTION_SOURCES: &[(&str, &str)] = &[
    ("product.rs", include_str!("../../product.rs")),
    ("settings.rs", include_str!("../settings.rs")),
    ("agent.rs", include_str!("../agent.rs")),
    ("preview.rs", include_str!("../preview.rs")),
    ("panels.rs", include_str!("../panels.rs")),
    ("windowing.rs", include_str!("../windowing.rs")),
    ("boot.rs", include_str!("../boot.rs")),
    ("routing.rs", include_str!("../routing.rs")),
    ("subscriptions.rs", include_str!("../subscriptions.rs")),
    ("zoom.rs", include_str!("../zoom.rs")),
];

fn production_source() -> String {
    PRODUCTION_SOURCES.iter().map(|(_, s)| *s).collect()
}

#[test]
fn production_sources_cover_every_product_module() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/product");
    let mut on_disk: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    on_disk.push("product.rs".into());
    on_disk.sort();
    let mut listed: Vec<String> = PRODUCTION_SOURCES
        .iter()
        .map(|(n, _)| (*n).into())
        .collect();
    listed.sort();
    assert_eq!(listed, on_disk);
}

#[test]
fn language_settings_renders_all_three_choices_in_the_actual_settings_shell() {
    use iced_core::{Layout, Pixels, Rectangle, Size, layout, widget};
    #[derive(Default)]
    struct Texts(Vec<String>);
    impl widget::Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn widget::Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&widget::Id>, _: Rectangle, text: &str) {
            self.0.push(text.into());
        }
    }
    let mut shell = fresh("language-settings-view");
    shell
        .settings
        .open(Some(&crate::settings::language_page_id()));
    let mut view = shell.settings_view();
    let renderer = iced_renderer::fallback::Renderer::Secondary(iced_tiny_skia::Renderer::new(
        iced::Font::DEFAULT,
        Pixels(14.),
    ));
    let mut tree = widget::Tree::new(view.as_widget());
    let node = view.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, Size::new(800., 600.)),
    );
    let mut texts = Texts::default();
    view.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
    for (key, fallback) in [
        ("settings.language.title", "Language"),
        ("settings.language.follow_system", "Follow system"),
        ("settings.language.english", "English"),
        ("settings.language.simplified_chinese", "简体中文"),
    ] {
        let expected = crate::settings::shared_text(key, fallback);
        assert!(
            texts.0.iter().any(|text| text == &expected),
            "Missing {expected}: {:?}",
            texts.0
        );
    }
}

#[test]
fn stale_binding_failure_cannot_close_the_current_dialog() {
    use bytehost_settings::dialog::Phase;
    let mut shell = fresh("stale-dialog-bind");
    shell.settings.open(None);
    let old = shell.settings.key().unwrap();
    let old_window = iced::window::Id::unique();
    assert!(shell.settings.on_native_opened(old, old_window));
    shell.settings.on_bound(old);
    shell.settings.close();
    shell.settings.on_native_closed(old_window);

    shell.settings.open(None);
    let current = shell.settings.key().unwrap();
    let current_window = iced::window::Id::unique();
    assert!(shell.settings.on_native_opened(current, current_window));
    assert!(shell.settings.on_bound(current).is_empty());
    assert_ne!(old.session, current.session);

    let _ = shell.update_settings(crate::settings::Message::Bound(
        old,
        Err("synthetic stale bind failure".into()),
    ));
    assert_eq!(shell.settings.window, Some(current_window));
    assert_eq!(shell.settings.key(), Some(current));
    assert!(matches!(shell.settings.phase(), Phase::Open));
    assert!(shell.settings.bind_error.is_none());
}

#[test]
fn current_binding_failure_keeps_a_retryable_visible_state() {
    use bytehost_settings::dialog::Phase;
    let mut shell = fresh("current-dialog-bind");
    shell.settings.open(None);
    let key = shell.settings.key().unwrap();
    let window = iced::window::Id::unique();
    assert!(shell.settings.on_native_opened(key, window));

    let _ = shell.update_settings(crate::settings::Message::Bound(
        key,
        Err("synthetic current bind failure".into()),
    ));
    assert!(matches!(shell.settings.phase(), Phase::Failed(_)));
    assert_eq!(shell.settings.key(), Some(key));
    assert!(shell.settings.window.is_none());
    assert_eq!(
        shell.settings.bind_error.as_deref(),
        Some("synthetic current bind failure")
    );
    assert!(shell.settings_failure_banner().is_some());

    let _ = shell.update_settings(crate::settings::Message::Retry);
    assert!(matches!(shell.settings.phase(), Phase::Opening));
    assert!(
        shell
            .settings
            .key()
            .is_some_and(|new| { new.session == key.session && new.attempt == key.attempt + 1 })
    );
    assert!(shell.settings.bind_error.is_none());
}

#[test]
fn settings_message_debug_does_not_expose_token_input() {
    const MARKER: &str = "SYNTHETIC-NOT-A-REAL-TOKEN";
    let message = crate::settings::Message::GitToken(
        bytehost_git_accounts::GitProvider::GitHub,
        bytehost_git_accounts::SecretToken::new(MARKER),
    );
    assert!(!format!("{message:?}").contains(MARKER));
    // 外层 `Msg` 没有派生 Debug;即使将来加,也只应看到打码后的内层。
    assert!(format!("{message:?}").contains("***"));
}

#[tokio::test]
async fn unified_settings_created_prepares_hidden_child_before_resize_and_binding() {
    use iced::futures::StreamExt;
    use iced_runtime::window::Action as WindowAction;
    let mut shell = fresh("settings-created-effects");
    let parent = window::Id::unique();
    let child = window::Id::unique();
    shell.window = Some(parent);
    shell.settings.open(None);
    let key = shell.settings.key().unwrap();
    let task = shell.update_settings(crate::settings::Message::Created(key, child));
    let mut actions = iced_runtime::task::into_stream(task).unwrap();
    match actions.next().await.unwrap() {
        iced_runtime::Action::Window(WindowAction::GetSize(id, reply)) => {
            assert_eq!(id, parent);
            let _ = reply.send(iced::Size::new(1000.0, 800.0));
        }
        _ => panic!("expected parent size query"),
    }
    assert!(
        matches!(actions.next().await,
        Some(iced_runtime::Action::Window(WindowAction::Run(id, _))) if id == child),
        "prepare the hidden child before resize/attachment can order it"
    );
}

#[tokio::test]
async fn unified_settings_timeout_closes_the_retired_instance_without_touching_its_replacement() {
    use iced::futures::StreamExt;
    use iced_runtime::window::Action as WindowAction;
    let mut shell = fresh("settings-timeout-effects");
    shell.settings.open(None);
    let key = shell.settings.key().unwrap();
    let old = window::Id::unique();
    shell.settings.on_native_opened(key, old);
    shell.settings.on_bound(key);
    shell.settings.close();
    let task = shell.update_settings(crate::settings::Message::DestroyTimedOut(key));
    let mut actions = iced_runtime::task::into_stream(task).unwrap();
    assert!(matches!(actions.next().await,
        Some(iced_runtime::Action::Window(WindowAction::Close(id))) if id == old));
    assert!(
        actions.next().await.is_none(),
        "forced cleanup must not rearm a timeout loop"
    );
    assert!(shell.settings.owns_window(old));
    shell.settings.open(None);
    let new_key = shell.settings.key().unwrap();
    let replacement = window::Id::unique();
    shell.settings.on_native_opened(new_key, replacement);
    shell.settings.on_bound(new_key);
    assert!(shell.settings.on_native_closed(old).is_empty());
    assert!(!shell.settings.owns_window(old));
    assert_eq!(shell.settings.window, Some(replacement));
    assert_eq!(shell.settings.key(), Some(new_key));
}

#[test]
fn hidden_paths_do_not_trigger_a_tree_reread_but_source_paths_do() {
    let root = std::path::Path::new("/repo");
    assert!(!digger_path_visible(
        root,
        std::path::Path::new("/repo/target/x")
    ));
    assert!(!digger_path_visible(
        root,
        std::path::Path::new("/repo/a/node_modules/y")
    ));
    assert!(digger_path_visible(
        root,
        std::path::Path::new("/repo/src/main.rs")
    ));
}
use bytehost_desktop::HostSurfaceEvent;

use dozer_services::{MemoryService, ProjectService};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default, Clone)]
struct MemoryCalls(Arc<AtomicUsize>);

struct FakeMemory(MemoryCalls);

fn fake_unavailable() -> dozer_services::ServiceError {
    dozer_services::ServiceError::new(dozer_services::ServiceErrorKind::Unavailable, "test")
}

impl MemoryService for FakeMemory {
    fn list_memories(
        &self,
        _: i64,
    ) -> dozer_services::BoxFuture<
        '_,
        Result<Vec<dozer_model::MemoryInfo>, dozer_services::ServiceError>,
    > {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Vec::new()) })
    }
    fn get_memory(
        &self,
        _: i64,
        _: i64,
    ) -> dozer_services::BoxFuture<
        '_,
        Result<dozer_model::MemoryDetail, dozer_services::ServiceError>,
    > {
        Box::pin(async { Err(fake_unavailable()) })
    }
    fn write_memory(
        &self,
        _: i64,
        _: String,
        _: String,
        _: String,
        _: String,
        _: String,
    ) -> dozer_services::BoxFuture<
        '_,
        Result<dozer_model::MemoryDetail, dozer_services::ServiceError>,
    > {
        Box::pin(async { Err(fake_unavailable()) })
    }
    fn delete_memory(
        &self,
        _: i64,
        _: i64,
        _: String,
    ) -> dozer_services::BoxFuture<'_, Result<(), dozer_services::ServiceError>> {
        Box::pin(async { Err(fake_unavailable()) })
    }
}

struct FakeProjects;

impl ProjectService for FakeProjects {
    fn rename_project(
        &self,
        _: i64,
        _: String,
    ) -> dozer_services::BoxFuture<
        '_,
        Result<Option<dozer_model::ProjectInfo>, dozer_services::ServiceError>,
    > {
        Box::pin(async { Ok(None) })
    }
    fn remove_project(
        &self,
        _: i64,
    ) -> dozer_services::BoxFuture<'_, Result<(), dozer_services::ServiceError>> {
        Box::pin(async { Ok(()) })
    }
    fn open_project(
        &self,
        _: String,
    ) -> dozer_services::BoxFuture<
        '_,
        Result<Option<dozer_model::ProjectInfo>, dozer_services::ServiceError>,
    > {
        Box::pin(async { Ok(None) })
    }
    fn list_projects(
        &self,
    ) -> dozer_services::BoxFuture<
        '_,
        Result<Vec<dozer_model::ProjectInfo>, dozer_services::ServiceError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
}

fn info(id: i64) -> dozer_model::ProjectInfo {
    dozer_model::ProjectInfo {
        id,
        path: format!("/tmp/digger-s6e2-{id}"),
        name: format!("p{id}"),
        last_active_ms: 1,
        created_ms: 1,
        updated_ms: 1,
    }
}

fn fake_host(calls: MemoryCalls) -> digger_store::ProjectHost {
    digger_store::ProjectHost {
        projects: Arc::new(FakeProjects),
        memory: Arc::new(FakeMemory(calls)),
    }
}

/// 壳 + 假 Project 面板(已切入并建好项目状态),返回内存调用计数。
fn shell_with_fake_project(tag: &str, project_id: i64) -> (ProductShell, MemoryCalls) {
    let calls = MemoryCalls::default();
    let mut shell = fresh(tag);
    let project = info(project_id);
    shell.projects.seed_for_test(project.clone());
    press(&mut shell, &shell::project_id());
    shell.project = crate::adapters::project::ProjectPanel::new(Some(&fake_host(calls.clone())));
    shell
        .project
        .attach_handle(tokio::runtime::Handle::current());
    shell.project.seed_state(&project);
    (shell, calls)
}

#[tokio::test]
async fn turn_ended_refreshes_memories_only_when_the_project_panel_is_visible_and_the_project_is_current()
 {
    // 四个条件全满足 → 1 次。
    let (mut shell, calls) = shell_with_fake_project("t4-all", 7);
    shell.on_agent_turn_ended(7);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(calls.0.load(Ordering::SeqCst), 1);

    // Project 面板不可见 → 不刷新。
    press(&mut shell, &shell::markdown_id());
    shell.on_agent_turn_ended(7);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(calls.0.load(Ordering::SeqCst), 1);

    // 不是当前项目 → 不刷新。这里只改骨架选中态,不触发 on_visible 的切入刷新。
    shell::update(
        &mut shell.shell,
        ShellMsg::PanelPress {
            panel: shell::project_id(),
        },
    );
    shell.projects.seed_for_test(info(8));
    shell.on_agent_turn_ended(7);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(calls.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn turn_ended_for_a_background_project_does_not_refresh_the_current_one() {
    let (mut shell, calls) = shell_with_fake_project("t4-bg", 7);
    shell.projects.seed_for_test(info(8));
    assert_eq!(shell.projects.current_project_id(), Some(8));
    shell.on_agent_turn_ended(7);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(calls.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn turn_ended_without_a_project_panel_state_does_nothing() {
    let (mut shell, calls) = shell_with_fake_project("t4-nostate", 7);
    // 当前项目 9 已开页签但从未 seed 过面板状态。
    shell.projects.seed_for_test(info(9));
    assert_eq!(shell.projects.current_project_id(), Some(9));
    assert!(!shell.project.has_state(9));
    shell.on_agent_turn_ended(9);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(calls.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn state_changed_events_do_not_refresh() {
    let (mut shell, calls) = shell_with_fake_project("t4-state", 7);
    shell.agent.push_host_event_for_test(
        7,
        dozer_panel_agent::adapter::AgentHostEvent::StateChanged {
            tab_id: 0,
            agent: dozer_model::AgentKind::Claude,
            state: dozer_model::AgentState::Running,
            transcript_path: None,
        },
    );
    let task = update_host(&mut shell, HostMessage::Product(Msg::Tick));
    drop(task);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(calls.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn repeated_turn_ended_events_do_not_stack_refreshes() {
    let (mut shell, calls) = shell_with_fake_project("t4-repeat", 7);
    for _ in 0..5 {
        shell.on_agent_turn_ended(7);
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let n = calls.0.load(Ordering::SeqCst);
    assert!((1..=5).contains(&n), "刷新请求不应无限堆叠: {n}");
}

/// N1b:预览展示上下文不能每帧泄漏。
///
/// 以前 `preview_pane` 每帧 `Box::leak` 一份 `PreviewDisplay`(60fps 下
/// 两份/帧,无界增长)。现在由 `ProductShell::preview_displays` 持有、
/// 原地 `Cell::set`;`preview_pane` 里不该再出现任何 leak 写法。
#[test]
fn preview_display_is_not_leaked_every_frame() {
    let source = include_str!("../preview.rs");
    let start = source.find("fn preview_pane").expect("找不到 preview_pane");
    let rest = &source[start..];
    let end = rest.find("fn markdown_view").expect("找不到下一个函数");
    let body = &rest[..end];
    assert!(
        !body.contains("leak"),
        "`preview_pane` 又在按帧泄漏展示上下文了"
    );
}

/// N1:预览的建 / 挪 / 销毁任务必须真的把窗口动作交给 iced 运行时。
/// 用运行时同款的 `task::into_stream` 取出 Task 的动作流:`window::run(..)` 被构造后丢掉
/// (此前 `async` 块里 `let _ = window::run(..)` 的写法)时流里一个窗口动作都没有。
fn first_window_action_count(task: Task<Msg>) -> usize {
    use iced::futures::StreamExt;
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return 0;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut count = 0;
        while let Ok(Some(action)) =
            tokio::time::timeout(std::time::Duration::from_millis(200), stream.next()).await
        {
            if matches!(action, iced_runtime::Action::Window(_)) {
                count += 1;
            }
        }
        count
    })
}

#[test]
fn the_native_sync_task_hands_a_window_action_to_the_runtime() {
    let host = crate::adapters::preview_native::Host::new(std::env::temp_dir());
    let id = window::Id::unique();
    // 空清单(无项目 / 关闭):销毁旧页面也必须真的发出动作。
    let task = native_preview_task(id, host.clone(), Vec::new(), Vec::new());
    assert!(
        first_window_action_count(task) >= 1,
        "同步任务没有产生任何窗口动作:预览页不会被创建或销毁"
    );
    // 有脚本要注入:同步在前,注入用 chain 排在它后面;至少同步这一步要发出。
    let task = native_preview_task(
        id,
        host,
        Vec::new(),
        vec![(1, "window.__x = 1;".to_string())],
    );
    assert!(first_window_action_count(task) >= 1);
}

/// 反面对照:`let _ = window::run(..)`(构造后丢弃)正好是 0 个窗口动作,上面的断言会因此失败。
#[test]
fn a_dropped_window_run_emits_nothing() {
    let id = window::Id::unique();
    let task: Task<Msg> = Task::stream(iced::futures::stream::once(async move {
        let _ = window::run(id, |_| ());
        Msg::Tick
    }));
    assert_eq!(first_window_action_count(task), 0);
}

/// 浮层开着时原生 webview 必须真隐藏(Dozer 同款),关掉后恢复;页签与页面都留着,不销毁。
#[test]
fn an_open_overlay_hides_every_preview_webview_and_closing_it_restores_them() {
    let rect = LogicalRect {
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 10.0,
    };
    let spec = |id: usize, park: bool| dozer_panel_preview::PreviewWebviewSpec {
        id,
        url: "dozer://flyfish/host.html".into(),
        visible: !park,
        editor_binding: None,
        reserve: None,
        loading_generation: None,
        park_offscreen: park,
    };
    let mut desired = vec![(spec(1, false), rect), (spec(2, true), rect)];
    hide_for_overlay(&mut desired, false);
    assert!(
        desired[0].0.visible && desired[1].0.park_offscreen,
        "无浮层不动"
    );
    hide_for_overlay(&mut desired, true);
    assert!(
        desired.iter().all(|(s, _)| !s.visible && !s.park_offscreen),
        "浮层开着:全部真隐藏,连停放中的也不能留在屏幕上"
    );
    // 清单项还在(没有销毁):`plan` 对已存在的句柄只会发 Update 不会发 Destroy。
    let live = std::collections::BTreeMap::from([(
        1usize,
        crate::adapters::preview_native::LiveView {
            url: "dozer://flyfish/host.html".into(),
            rect,
            visible: true,
        },
    )]);
    let ops = crate::adapters::preview_native::plan(&live, &desired[..1]);
    assert!(matches!(
        ops.as_slice(),
        [crate::adapters::preview_native::Op::Update {
            id: 1,
            visible: false,
            ..
        }]
    ));
}

#[tokio::test]
async fn settings_apps_start_the_existing_service_without_opening_the_panel() {
    use crate::settings::{Message as S, apps_page_id};
    for direct in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut shell = ProductShell::with_shell_path(dir.path().join("shell.json"));
        shell.apps = crate::apps::AppsState::with_ledger_path(dir.path().join("cleanups.json"));
        let mut rx = crate::apps::take_reply_receiver(&shell.apps.reply_receiver()).unwrap();
        let _ = shell.update_settings(S::Open(direct.then(apps_page_id)));
        if !direct {
            assert!(rx.try_recv().is_err(), "主题页不应启动应用服务");
            let _ = shell.update_settings(S::Select(apps_page_id()));
        }
        // 第二次激活必须复用本次启动，不能再创建 AppService 或争抢同根锁。
        let _ = shell.update_settings(S::Open(Some(apps_page_id())));
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(outcome, digger_app_host::effects::Outcome::ServiceReady(..)),
            "{outcome:?}"
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), rx.recv())
                .await
                .is_err()
        );
        let _ = shell
            .apps
            .update(crate::apps::Message::Outcome(Arc::new(outcome)));
        shell.apps.prepare_shutdown();
        shell.apps.shutdown().await.unwrap();
    }
}

#[test]
fn a_late_settings_open_reply_does_not_resurrect_a_closed_window() {
    let mut shell = fresh("settings-late-open");
    let id = window::Id::unique();
    let stale = bytehost_settings::dialog::DialogKey {
        owner: crate::settings::SETTINGS_OWNER,
        kind: bytehost_settings::dialog::DialogKind::Settings,
        session: 99,
        attempt: 1,
    };
    let _ = shell.update_settings(crate::settings::Message::Created(stale, id));
    assert!(!shell.settings.is_open());
}

fn test_temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "digger-product-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 测试用:项目布局文件放在测试目录下(生产是 `<config>/shell-projects/`)。
fn project_path_in(dir: &std::path::Path, id: i64) -> std::path::PathBuf {
    dir.join("shell-projects").join(format!("{id}.json"))
}

/// 带独立落盘路径的壳:互不干扰,也不碰真实配置目录。
fn fresh(tag: &str) -> ProductShell {
    ProductShell::with_shell_path(test_temp_dir(tag).join("shell.json"))
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn resizing_main_window_does_not_queue_traffic_light_window_actions() {
    use iced::futures::StreamExt;
    let mut shell = fresh("traffic-lights-sync-resize");
    shell.window = Some(window::Id::unique());
    let _ = shell.on_shell(ShellMsg::Resized { w: 1000., h: 700. });
    let task = shell.on_shell(ShellMsg::Resized { w: 1001., h: 701. });
    if let Some(mut stream) = iced_runtime::task::into_stream(task) {
        while let Some(action) = stream.next().await {
            assert!(
                !matches!(
                    action,
                    iced_runtime::Action::Window(iced_runtime::window::Action::Run(_, _))
                ),
                "AppKit handles traffic-light placement inline; resize must not queue a later reposition"
            );
        }
    }
}

#[tokio::test]
async fn visible_agent_starts_remaining_project_after_current_project_is_deleted() {
    use iced::futures::StreamExt;
    let mut shell = fresh("agent-reconcile-project");
    shell.agent = crate::adapters::agent::AgentPanel::with_services(
        Arc::new(crate::adapters::project::UnavailableService::new("test")),
        Arc::new(crate::adapters::agent_hooks::DiggerHooks::new()),
    );
    shell.agent.shell.status = crate::adapters::agent::Status::Ready;
    // The panel stays visible as deletion switches back to an unstarted project.
    let _ = shell.on_shell(ShellMsg::ShowPanel(shell::agent_id()));
    shell.projects.seed_for_test(info(7));
    shell.projects.seed_for_test(info(8));
    shell
        .agent
        .states
        .insert(8, dozer_panel_agent::state::AgentPanelState::new());
    assert!(shell.panel_visible(&shell::agent_id()));
    assert!(!shell.agent.pair_ready(Some(7)));
    let task = update_host(
        &mut shell,
        HostMessage::Product(Msg::ProjectDeleteDone {
            project_id: 8,
            deregistered: true,
            errors: Vec::new(),
        }),
    );
    assert_eq!(shell.projects.current_project_id(), Some(7));
    // Repeated updates while restoration is pending must not start it twice.
    assert!(
        iced_runtime::task::into_stream(shell.agent.ensure_started(&info(7), (80, 24))).is_none()
    );
    let mut stream = iced_runtime::task::into_stream(task).expect("restore task");
    let restored = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(Msg::AgentRestored(pid, _)) = action {
                return Some(pid);
            }
        }
        None
    })
    .await
    .expect("restore completes");
    assert_eq!(restored, Some(7));
}

#[test]
fn unsaved_cleanup_intent_blocks_exit_until_explicit_persistence_retry() {
    let mut shell = fresh("cleanup-exit-dirty");
    let root = test_temp_dir("cleanup-exit-dirty-path");
    let parent = root.join("blocked");
    shell.apps = crate::apps::AppsState::with_ledger_path(parent.join("cleanups.json"));
    std::fs::write(&parent, b"not a directory").unwrap();
    let _ = shell
        .apps
        .update(crate::apps::Message::RetryCleanup("notes".into()));
    assert!(shell.apps.store_dirty());
    shell.closing = true;
    shell.shutdown_result = Some(Ok(()));
    assert!(iced_runtime::task::into_stream(shell.finish_shutdown_if_safe()).is_none());
    assert!(
        shell
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains("清理台账尚未保存")
    );
    std::fs::remove_file(&parent).unwrap();
    std::fs::create_dir(&parent).unwrap();
    let _ = shell.apps.update(crate::apps::Message::FlushCleanups);
    assert!(!shell.apps.store_dirty());
    assert!(parent.join("cleanups.json").exists());
    let _ = shell.finish_shutdown_if_safe();
    assert!(shell.shutdown_error.is_none());
}

fn press(shell: &mut ProductShell, panel: &PanelId) {
    let _ = Product::update(
        shell,
        HostMessage::Product(Msg::Shell(ShellMsg::PanelPress {
            panel: panel.clone(),
        })),
    );
}

/// Review Focus 2:预览 webview 矩形是配对的第二块,下移页签条 + 内容区内边距,左右内缩同值。
#[test]
fn preview_rect_is_the_second_block_below_the_chrome() {
    let slot = Rect::new(600.0, 120.0, 400.0, 500.0);
    let inset = crate::adapters::preview_display::PreviewDisplay::content_padding();
    let chrome = byteui::theme::geometry::preview_chrome_top_px();
    let rect = preview_webview_rect(slot);
    assert_eq!(rect.x, 600.0 + inset);
    assert_eq!(rect.y, 120.0 + chrome + inset);
    assert_eq!(rect.w, 400.0 - inset * 2.0);
    // G-I2:`slot` 就是库 `view::pane` 的内容块(它自己已经 `padding(8)`)。
    // Dozer 的 `webview_geometry` 非放大态是 `y = 顶 + 38`、`h` 一直到
    // `content` 底边(`content` 已扣 padding 与 footbar),**底部不再缩**。
    // 旧实现底部又减了一个 `inset`,比 Dozer 矮 8px。
    assert_eq!(rect.h, 500.0 - chrome - inset);
    assert_eq!(
        rect.y + rect.h,
        slot.y + slot.h,
        "webview 底边必须贴齐内容块底边(G-I2)"
    );
    let style = {
        use dozer_panel_preview::display::PanelDisplay;
        preview_display(0.0, 1, 0).pane_style()
    };
    assert_eq!(
        style.padding,
        iced_widget::core::Padding::from(inset),
        "库拿到的 padding 就是这里用的 inset"
    );
}

/// G-M:`CURRENT_PANES` 是给 `PanelDisplay` 的只读快照,必须**每帧覆盖、不跨帧
/// 累积**:上报一份「Files 收起」的布局后,再上报一份「不收起」的布局,
/// 查询必须立刻反映新的那一份(而不是还记着旧的)。
#[test]
fn pane_snapshot_does_not_outlive_the_frame() {
    let files = crate::shell::files_id();
    let mut collapsed = bytehost_desktop::PaneStore::default();
    collapsed.ensure(&files, bytehost_desktop::PaneDims::new(0.5, true));
    collapsed.set_collapsed(&files, true, 0.5);
    let store = bytehost_desktop::PaneStore::default();
    publish_panes(&collapsed);
    assert!(pane_collapsed_of(&files), "本帧的收起态要能被读到");

    publish_panes(&store);
    assert!(
        !pane_collapsed_of(&files),
        "下一帧换回不收起:快照必须被覆盖,不能残留上一帧"
    );
}

/// G-M:`boot()` 里预览宿主的初始化顺序——必须先 `attach_handle`(进 iced
/// 运行时、有后台)再 `set_current_project` / `finish_startup`,否则启动时
/// 排出的库侧效果(`SaveFile` / `BuildLineIndex` / 恢复页签)会被静默丢弃。
#[test]
fn boot_attaches_the_runtime_handle_before_touching_the_preview_hub() {
    let src = include_str!("../boot.rs");
    // 只看 `boot()` 这一段(`Msg::Projects` 的处理里也有 set_current_project)。
    let boot = src
        .split_once("pub fn boot() -> (ProductShell, Task<Msg>) {")
        .expect("boot() 还在")
        .1;
    let boot = boot.split_once("\n}\n").expect("boot() 有结尾").0;
    let attach = boot
        .find("preview.attach_handle(")
        .expect("boot() 要给预览挂运行时句柄");
    let set_project = boot
        .find("preview.set_current_project(")
        .expect("boot() 要设当前项目");
    let finish = boot
        .find("preview.finish_startup(")
        .expect("boot() 要结束安全启动");
    assert!(
        attach < set_project && attach < finish,
        "顺序必须是 attach_handle → set_current_project → finish_startup"
    );
}

/// G-C5:没有当前项目 / 正在关闭时,预览必须同步空清单(销毁全部页面);
/// 只有"有项目且没在关闭"才服务页面。
#[test]
fn closing_the_last_project_tab_destroys_every_preview_webview() {
    use crate::adapters::preview_native::{LiveView, Op, plan};
    use bytehost_core::LogicalRect;
    use std::collections::BTreeMap;

    let project = dozer_model::ProjectInfo {
        id: 1,
        path: "/tmp/p1".into(),
        name: "p1".into(),
        last_active_ms: 0,
        created_ms: 0,
        updated_ms: 0,
    };
    assert!(preview_project(Some(&project), false).is_some());
    assert!(
        preview_project(None, false).is_none(),
        "关掉最后一个项目后没有当前项目"
    );
    assert!(
        preview_project(Some(&project), true).is_none(),
        "退出过程中不许再服务页面"
    );

    // 空清单在宿主侧就是"销毁全部":证明 G-C5 的同步目标形态成立。
    let mut live = BTreeMap::new();
    for id in [0usize, 1, 1001] {
        live.insert(
            id,
            LiveView {
                url: format!("dozer://editor/index.html?tab={id}"),
                rect: LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
                visible: true,
            },
        );
    }
    let ops = plan(&live, &[]);
    assert_eq!(ops.len(), 3, "三个页面都要销毁: {ops:?}");
    assert!(ops.iter().all(|op| matches!(op, Op::Destroy { .. })));
}

/// G-C5:退出时即使还开着项目,也要销毁全部预览页面(`closing == true`)。
#[test]
fn quitting_destroys_every_preview_webview() {
    let project = dozer_model::ProjectInfo {
        id: 1,
        path: "/tmp/p1".into(),
        name: "p1".into(),
        last_active_ms: 0,
        created_ms: 0,
        updated_ms: 0,
    };
    assert!(
        preview_project(Some(&project), true).is_none(),
        "退出时清单必须为空"
    );
}

#[test]
fn default_conversations_shell_matches_actual_dozer_native_geometry() {
    let d = shell::defaults();
    let mut model = ShellModel::new(d.rails, d.selected, d.left_width, (1200., 800.)).unwrap();
    let _ = shell::update(
        &mut model,
        ShellMsg::PanelPress {
            panel: shell::conversations_id(),
        },
    );
    let side = model.side_of(&shell::conversations_id()).unwrap();
    let content = model.rects(&metrics_from_theme()).content(side).unwrap();
    let actual = review_native_rect(&model, content, false, 0.);
    eprintln!("S7C_DIGGER_DEFAULT_REVIEW={actual:?} CONTENT={content:?}");
    for (a, b) in [
        (actual.x, 700.),
        (actual.y, 84.),
        (actual.w, 274.4),
        (actual.h, 690.),
    ] {
        assert!(
            (a - b).abs() <= 1.,
            "Digger {actual:?} differs from actual Dozer (700,84,274.4,690)"
        );
    }
    let collapsed = review_native_rect(&model, content, true, 0.);
    assert!(collapsed.w > actual.w);
    let notice = review_native_rect(
        &model,
        content,
        true,
        byteui::theme::geometry::preview_chrome_top_px(),
    );
    assert_eq!(
        notice.y,
        collapsed.y + byteui::theme::geometry::preview_chrome_top_px()
    );
    assert_eq!(
        notice.h,
        collapsed.h - byteui::theme::geometry::preview_chrome_top_px()
    );
    let _ = shell::update(&mut model, ShellMsg::Maximize(side));
    let content = model.rects(&metrics_from_theme()).content(side).unwrap();
    for collapsed in [false, true] {
        let actual = review_native_rect(&model, content, collapsed, 0.);
        let block = if collapsed {
            content
        } else {
            shell::pair_rects(&model, side).unwrap().second
        };
        assert!(actual.x >= block.x && actual.y >= block.y);
        assert!(actual.x + actual.w <= block.x + block.w);
        assert!(actual.y + actual.h <= block.y + block.h);
        assert_eq!(
            actual.y,
            block.y + byteui::theme::geometry::preview_chrome_top_px()
        );
        assert!(
            (actual.y + actual.h
                - (block.y + block.h
                    - crate::adapters::conversations_display::review_bottom_inset(1.)))
            .abs()
                < 0.01
        );
    }
}

/// G-C3:页签条可用宽度必须每帧取自 `PreviewHub` 的真实几何,不能是常量 0。
/// 库在用 `avail` 做翻页窗口数学,`0` 会让 50 个页签只剩 1 个可见。
#[test]
fn the_tab_bar_gets_the_real_available_width_each_frame() {
    use crate::adapters::preview_display::PreviewDisplay;
    use dozer_panel_preview::ViewerPanel;
    use dozer_panel_preview::display::PanelDisplay;

    let dir = std::env::temp_dir().join(format!("digger-tabbar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut shell = ProductShell::new();
    let project = dozer_model::ProjectInfo {
        id: 5,
        path: dir.to_string_lossy().into_owned(),
        name: "p5".into(),
        last_active_ms: 0,
        created_ms: 0,
        updated_ms: 0,
    };
    shell.preview = Some(crate::adapters::preview::PreviewHub::with_config_dir(
        crate::adapters::preview_native::Host::new(&dir),
        &dir,
    ));
    let hub = shell.preview.as_mut().expect("预览 hub 常在");
    hub.set_current_project(Some(&project));
    hub.set_tab_bar_width(640.0, 320.0);

    let display: PreviewDisplay<'_> = preview_display(
        shell
            .preview
            .as_ref()
            .unwrap()
            .tab_bar_px(ViewerPanel::Files),
        5,
        0,
    );
    assert_eq!(
        display.tab_bar_avail_px(ViewerPanel::Files),
        640.0,
        "文件面板的页签条宽度来自配对几何"
    );
    let display: PreviewDisplay<'_> = preview_display(
        shell
            .preview
            .as_ref()
            .unwrap()
            .tab_bar_px(ViewerPanel::Project),
        5,
        0,
    );
    assert_eq!(
        display.tab_bar_avail_px(ViewerPanel::Project),
        320.0,
        "Project 面板读自己那一份"
    );
    assert!(
        display.tab_bar_avail_px(ViewerPanel::Files) > 0.0,
        "宽度不许再是常量 0"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// G-C3:50 个页签时,页签条必须真的翻页(多于 1 个可见);宽度若恒为 0,
/// 库的 `tab_window` 只会保底放 1 个。
#[test]
fn fifty_tabs_show_more_than_one_tab_and_paginate() {
    use byteui::interaction::tab_strip::tab_window;
    use dozer_panel_preview::{TabKind, ViewerPanel};

    let dir = std::env::temp_dir().join(format!("digger-tab50-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut shell = ProductShell::new();
    let project = dozer_model::ProjectInfo {
        id: 6,
        path: dir.to_string_lossy().into_owned(),
        name: "p6".into(),
        last_active_ms: 0,
        created_ms: 0,
        updated_ms: 0,
    };
    shell.preview = Some(crate::adapters::preview::PreviewHub::with_config_dir(
        crate::adapters::preview_native::Host::new(&dir),
        &dir,
    ));
    let hub = shell.preview.as_mut().expect("预览 hub 常在");
    hub.set_current_project(Some(&project));
    hub.set_tab_bar_width(640.0, 320.0);
    for i in 0..50 {
        let path = dir.join(format!("file_{i:02}.txt"));
        std::fs::write(&path, "x\n").unwrap();
        hub.open(ViewerPanel::Files, &project, path, None);
    }
    let state = hub.state(ViewerPanel::Files, 6).expect("文件面板状态");
    let widths: Vec<f32> = state
        .pane
        .tabs()
        .iter()
        .map(|t| match &t.kind {
            TabKind::File(p) => crate::adapters::tab_chrome::tab_display_width(
                p.file_name().unwrap().to_string_lossy().as_ref(),
            ),
            _ => crate::adapters::tab_chrome::tab_display_width("Blank"),
        })
        .collect();
    let avail = hub.tab_bar_px(ViewerPanel::Files);
    let window = tab_window(&widths, 4.0, avail, 0);
    assert!(
        window.visible_end - window.first > 1,
        "50 个页签只放出 1 个(avail={avail}): {}..{}",
        window.first,
        window.visible_end
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// G-C3:页签条宽度确实由 `sync_native` 的接线写回 hub,而不是测试自己
/// 手动 `set_tab_bar_width`。走真实的 `collect_preview_desired`。
#[test]
fn syncing_the_native_pages_writes_back_the_tab_bar_width() {
    let dir = std::env::temp_dir().join(format!("digger-gc3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = shell::defaults();
    let mut shell =
        ShellModel::new(d.rails.clone(), d.selected.clone(), d.left_width, d.window).unwrap();
    let files_side = shell.side_of(&shell::files_id()).expect("文件面板在布局里");
    let _ = shell::update(
        &mut shell,
        ShellMsg::PanelPress {
            panel: shell::files_id(),
        },
    );
    let Some(pair) = shell::pair_rects(&shell, files_side).map(|p| p.second) else {
        panic!("选中文件面板后该有配对预览块");
    };
    let rects = shell.rects(&bytehost_chrome::metrics_from_theme());
    let mut hub = crate::adapters::preview::PreviewHub::with_config_dir(
        crate::adapters::preview_native::Host::new(&dir),
        &dir,
    );
    let project = dozer_model::ProjectInfo {
        id: 1,
        path: dir.display().to_string(),
        name: "p".into(),
        last_active_ms: 0,
        created_ms: 0,
        updated_ms: 0,
    };
    // 之前是 0:证明宽度不是构造时就有的。
    assert_eq!(hub.tab_bar_px(ViewerPanel::Files), 0.0);

    let _ = collect_preview_desired(&mut hub, &shell, &rects, &project, false);

    let expected = (pair.w - PREVIEW_CHROME_RESERVE_PX).max(0.0);
    assert!(expected > 0.0, "配对预览块得有宽度: {pair:?}");
    assert_eq!(
        hub.tab_bar_px(ViewerPanel::Files),
        expected,
        "sync 必须把页签条可用宽度写回 hub(G-C3)"
    );
    // 没有页签时不该有页面,但宽度照样写回。
    let _ = std::fs::remove_dir_all(&dir);
}

/// 原生菜单不再依赖进程级内容 view 登记:所有生产调用经
/// `native_menu::show_task` 借出当前窗口句柄,窗口 id 由产品状态提供。
#[cfg(target_os = "macos")]
#[test]
fn native_menu_calls_use_the_explicit_window_path() {
    let source = production_source();
    let forbidden = ["install", "content_view"].concat();
    assert!(
        !source.contains(&forbidden),
        "窗口就绪分支不应再登记全局内容 view"
    );
    assert!(
        source.contains("native_menu::show_task"),
        "产品菜单应经 show_task 借用显式窗口"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_preview_overflow_toggle_is_intercepted_into_a_native_menu_on_macos() {
    // 不拦截,库的溢出按钮(锚点 `(0,0)`)会出一个锚在左上角的 iced 下拉,并且藏掉页面。
    let source = include_str!("../preview.rs");
    let start = source
        .find("fn on_preview(")
        .expect("找不到 Msg::Preview 分支");
    let rest = &source[start..];
    let end = rest
        .find("fn on_preview_commands_fetched(")
        .expect("找不到下一分支");
    let arm = &rest[..end];
    assert!(arm.contains("TabOverflowToggle"));
    assert!(arm.contains("show_native_preview_overflow"));
}

#[cfg(target_os = "macos")]
#[test]
fn the_agent_overflow_toggle_is_intercepted_into_a_native_menu_on_macos() {
    // 与预览页签的溢出下拉同口径:macOS 一律走原生菜单。选中走 `SelectTabNoDrag`:从菜单选的
    // 不是"按下页签",不能武装拖拽(菜单吞掉了鼠标松开事件,拖拽会一直挂着)。
    let source = include_str!("../agent.rs");
    let start = source.find("fn on_agent(").expect("找不到 Msg::Agent 分支");
    let rest = &source[start..];
    let end = rest.find("fn on_agent_restored(").expect("找不到下一分支");
    let arm = &rest[..end];
    assert!(arm.contains("OverflowToggle"));
    assert!(arm.contains("show_native_agent_overflow"));
    let method = source
        .find("fn show_native_agent_overflow")
        .expect("找不到 show_native_agent_overflow");
    assert!(source[method..].contains("SelectTabNoDrag"));
}

#[test]
fn both_context_menu_messages_need_the_click_position() {
    // 库从 `last_right_click` 取菜单锚点,Digger 里没有窗口事件层替它记,不补就是 (0,0)。
    use dozer_panel_files::Message as F;
    use dozer_panel_files::adapter::PreviewKind;
    assert!(opens_a_context_menu(&F::ContextMenuOpen {
        path: "/x".into(),
        is_dir: false
    }));
    assert!(opens_a_context_menu(&F::TabContextMenuOpen {
        kind: PreviewKind::Files,
        path: "/x".into()
    }));
    assert!(!opens_a_context_menu(&F::ContextMenuClose));
    assert!(!opens_a_context_menu(&F::CopyPath(
        "/x".into(),
        dozer_panel_files::fs::PathKind::Absolute
    )));
}

#[test]
fn the_files_menu_is_drawn_for_either_panel() {
    assert!(files_menu_is_rendered(true, false));
    assert!(
        files_menu_is_rendered(false, true),
        "Project 面板的预览页签右键"
    );
    assert!(!files_menu_is_rendered(false, false));
}

#[test]
fn a_hover_is_dropped_when_the_tab_count_changes() {
    assert!(hover_survives_tab_change(Some(3), Some(3)));
    assert!(!hover_survives_tab_change(Some(3), Some(2)), "关了一个页签");
    assert!(
        !hover_survives_tab_change(Some(2), Some(3)),
        "新开了一个页签"
    );
    assert!(!hover_survives_tab_change(None, Some(1)), "状态刚建出来");
    assert!(hover_survives_tab_change(None, None));
}

#[test]
fn sync_native_asks_preview_project_before_desiring_anything() {
    let source = include_str!("../preview.rs");
    let start = source
        .find("fn sync_preview_native(")
        .expect("找不到 sync_preview_native");
    let rest = &source[start..];
    let end = rest
        .find("fn preview_native_tasks(")
        .expect("找不到下一个函数");
    let body = &rest[..end];
    assert!(
        body.contains("preview_project("),
        "sync_preview_native 必须先过 preview_project(G-C5)"
    );
    // 空清单分支必须真的同步(否则旧页面留在窗口上)。
    assert!(
        body.contains("native_preview_task(window, host, Vec::new(), Vec::new())"),
        "无项目 / 关闭中必须同步空清单,把旧页面销毁"
    );
    // 以及行为断言本身。
    let project = dozer_model::ProjectInfo {
        id: 7,
        path: "/tmp/p".into(),
        name: "p".into(),
        last_active_ms: 0,
        created_ms: 0,
        updated_ms: 0,
    };
    assert!(preview_project(Some(&project), false).is_some());
    assert!(
        preview_project(Some(&project), true).is_none(),
        "关闭中不服务"
    );
    assert!(preview_project(None, false).is_none(), "无项目不服务");
}

/// 只有被骨架选中、且在配对里的面板才该有预览块。
#[test]
fn the_pair_rects_exist_only_for_the_selected_paired_panels() {
    let d = shell::defaults();
    let mut shell =
        ShellModel::new(d.rails.clone(), d.selected.clone(), d.left_width, d.window).unwrap();
    let files_side = shell.side_of(&shell::files_id()).expect("文件面板在布局里");
    let _ = shell::update(
        &mut shell,
        ShellMsg::PanelPress {
            panel: shell::files_id(),
        },
    );
    assert!(shell::pair_rects(&shell, files_side).is_some());
    // 选中同侧的另一块(非配对)面板后,该侧不再是配对的可渲染状态。
    let other = [shell::project_id(), shell::todo_id()]
        .into_iter()
        .find(|id| shell.side_of(id) == Some(files_side))
        .expect("同侧总还有别的面板");
    let _ = shell::update(&mut shell, ShellMsg::PanelPress { panel: other });
    let chosen = shell
        .side_of(&shell::files_id())
        .is_some_and(|side| shell.selected(side) == &shell::files_id());
    assert!(!chosen);
}

#[test]
fn starts_without_project() {
    let shell = ProductShell::new();
    assert!(shell.boot_note.contains("尚未打开 Project"));
}

#[test]
fn a_project_opened_in_the_shell_is_current_and_comes_back_after_a_restart() {
    use crate::projects::Message as P;
    let dir = test_temp_dir("project-restore");
    let proj = dir.join("book");
    std::fs::create_dir(&proj).unwrap();
    let info = dozer_model::ProjectInfo {
        id: 1,
        path: proj.to_string_lossy().into_owned(),
        name: "book".into(),
        last_active_ms: 1,
        created_ms: 1,
        updated_ms: 1,
    };
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    send(&mut shell, Msg::Projects(P::Opened(Ok(Some(info.clone())))));
    assert_eq!(shell.projects.current_project_id(), Some(1));

    let mut again = ProductShell::with_shell_path(dir.join("shell.json"));
    send(
        &mut again,
        Msg::Projects(P::Listed(Ok(crate::projects::Listing::scan(vec![info])))),
    );
    assert_eq!(again.projects.current_project_id(), Some(1));
}

#[test]
fn project_messages_attach_the_writing_workbench_and_switch_documents_by_project() {
    use crate::projects::Message as P;
    let dir = test_temp_dir("markdown-project-switch");
    let a = dir.join("a");
    let b = dir.join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    {
        let mut workbench = crate::markdown::workbench::Workbench::new();
        workbench.open_project(a.clone()).unwrap();
        workbench.create("A 章", "a.md").unwrap();
    }
    let info = |id, name: &str, path: &std::path::Path| dozer_model::ProjectInfo {
        id,
        path: path.to_string_lossy().into_owned(),
        name: name.into(),
        last_active_ms: 1,
        created_ms: 1,
        updated_ms: 1,
    };
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    send(
        &mut shell,
        Msg::Projects(P::Opened(Ok(Some(info(1, "a", &a))))),
    );
    assert_eq!(
        shell
            .markdown
            .current_document()
            .map(|doc| doc.document.title.as_str()),
        Some("A 章")
    );
    send(
        &mut shell,
        Msg::Projects(P::Opened(Ok(Some(info(2, "b", &b))))),
    );
    assert!(shell.markdown.current_document().is_none());
    send(
        &mut shell,
        Msg::Projects(P::Opened(Ok(Some(info(1, "a", &a))))),
    );
    assert_eq!(
        shell
            .markdown
            .current_document()
            .map(|doc| doc.document.title.as_str()),
        Some("A 章")
    );
}

/// 布局按项目一份(Task 9):切项目页签换布局,窗口大小仍写全局。
#[test]
fn switching_project_tabs_swaps_the_layout_and_keeps_the_window_global() {
    use crate::projects::Message as P;
    let dir = test_temp_dir("project-scope");
    for name in ["a", "b"] {
        std::fs::create_dir(dir.join(name)).unwrap();
    }
    let info = |id: i64, name: &str| dozer_model::ProjectInfo {
        id,
        path: dir.join(name).to_string_lossy().into_owned(),
        name: name.into(),
        last_active_ms: id as u64,
        created_ms: 1,
        updated_ms: 1,
    };
    // 线程复用会让这个目录带着上一轮的残留(页签、项目库、项目布局都算):构造壳之前全清掉,
    // 再写 B 的项目布局。`project_tabs.json` 里残留的"当前项目"会让壳一启动就切到那个项目。
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
    std::fs::create_dir(dir.join("shell-projects")).unwrap();
    let mut b_saved = shell::defaults();
    b_saved.left_width = 400.0;
    let b_model = ShellModel::new(
        b_saved.rails.clone(),
        b_saved.selected.clone(),
        b_saved.left_width,
        b_saved.window,
    )
    .unwrap();
    bytehost_chrome::persist::save_atomic(&project_path_in(&dir, 2), &b_model).unwrap();
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    assert_eq!(shell.projects.current_project_id(), None);
    let a = info(1, "a");
    let b = info(2, "b");
    // `Opened` 的后续步骤是异步任务,测试里跑不到:直接用 `Listed` 建快照并打开这两个页签。
    send(
        &mut shell,
        Msg::Projects(P::Listed(Ok(crate::projects::Listing::scan(vec![
            a.clone(),
            b.clone(),
        ])))),
    );
    // 两张页签都开,但只让 A 当当前项目:B 此刻不该被任何一次保存碰到。
    shell.projects.add_tab_for_test(a.id);
    shell.projects.add_tab_for_test(b.id);
    send(&mut shell, Msg::Projects(P::Activate(a.id)));
    assert_eq!(shell.projects.current_project_id(), Some(a.id));

    let a_path = project_path_in(&dir, a.id);
    let b_path = project_path_in(&dir, b.id);

    // 在 A 里把左区拉宽:落到 A 的项目文件,不碰 B 的。
    send(
        &mut shell,
        Msg::Shell(ShellMsg::DividerPress(Divider::Zones)),
    );
    send(
        &mut shell,
        Msg::Shell(ShellMsg::CursorMoved { x: 544.0, y: 300.0 }),
    );
    send(&mut shell, Msg::Shell(ShellMsg::PointerReleased));
    assert_eq!(shell.shell.left_width(), 500.0);
    assert!(a_path.exists(), "A's drag is written to A's file");
    let b_before = std::fs::read(&b_path).unwrap();

    // 全局文件仍存在(窗口大小写在那里)。
    assert!(matches!(
        shell::load(&dir.join("shell.json")),
        Loaded::Restored(_)
    ));

    // 切到 B(第一次把它变成当前项目):B 自己的布局(400)回来,不是 A 的 500。
    send(&mut shell, Msg::Projects(P::Activate(b.id)));
    assert_eq!(shell.shell.left_width(), 400.0, "B's layout, not A's");
    assert_eq!(
        std::fs::read(&b_path).unwrap(),
        b_before,
        "B untouched by A"
    );

    // 切回 A:500 仍在。
    send(&mut shell, Msg::Projects(P::Activate(a.id)));
    assert_eq!(shell.shell.left_width(), 500.0, "A's layout comes back");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_no_project_the_layout_goes_to_the_global_file() {
    let dir = test_temp_dir("global-only");
    let path = dir.join("shell.json");
    let mut shell = ProductShell::with_shell_path(path.clone());
    press(&mut shell, &shell::files_id());
    assert!(path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn conversations_is_registered_as_a_native_panel() {
    let shell = fresh("conversations-catalog");
    let id = PanelId::new("digger.conversations").unwrap();
    let entry = shell.catalog.get(&id).expect("conversations registered");
    assert_eq!(entry.title, "会话");
    assert!(entry.surfaces.is_empty());
}

fn conversations_shell(
    tag: &str,
) -> (
    ProductShell,
    tokio::runtime::Runtime,
    Arc<crate::adapters::conversations::tests::FakeConversation>,
) {
    let rt = crate::adapters::conversations::tests::runtime();
    let (panel, fake, _) = crate::adapters::conversations::tests::panel(&rt);
    let mut shell = fresh(tag);
    shell.conversations = panel;
    shell.agent.shell.status = crate::adapters::agent::Status::Ready;
    (shell, rt, fake)
}

#[test]
fn conversations_import_start_is_limited_to_current_project_and_never_runs_during_exit() {
    use crate::adapters::conversations::tests::{FakeTranscript, import_panel, project};
    use crate::adapters::conversations_import::ImportEvent;
    let (mut shell, rt, _) = conversations_shell("conv-import-explicit-scope");
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeTranscript::default());
    shell.conversations = import_panel(&rt, &dir.path().join("marker.json"), fake.clone());
    let a = project(1, "/a");
    let b = project(2, "/b");
    shell.projects.seed_for_test(a.clone());
    shell.projects.seed_for_test(b.clone());
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(b.id)),
    );
    send(
        &mut shell,
        Msg::ConversationsImport(a.id, ImportEvent::Start),
    );
    rt.block_on(async { tokio::task::yield_now().await });
    assert!(fake.calls.lock().unwrap().is_empty());
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(a.id)),
    );
    shell.closing = true;
    send(
        &mut shell,
        Msg::ConversationsImport(a.id, ImportEvent::Start),
    );
    rt.block_on(async { tokio::task::yield_now().await });
    assert!(fake.calls.lock().unwrap().is_empty());
}

#[test]
fn conversations_results_route_to_the_token_project_even_while_it_is_unfocused() {
    use crate::adapters::conversations::tests::{project, row};
    use dozer_panel_conversations::Message as C;
    let (mut shell, _rt, _) = conversations_shell("conv-token-routing");
    let a = project(1, "/a");
    let b = project(2, "/b");
    shell.projects.seed_for_test(a.clone());
    shell.projects.seed_for_test(b.clone());
    shell.conversations.ensure_state(&a);
    shell.conversations.ensure_state(&b);
    let token = shell
        .conversations
        .state(a.id)
        .unwrap()
        .requests
        .begin(Some(a.id), "sessions");
    send(
        &mut shell,
        Msg::Conversations(
            b.id,
            C::AsyncResult(
                token,
                Box::new(C::SessionsRefreshed(a.id, Ok(vec![row("a")]))),
            ),
        ),
    );
    assert_eq!(
        shell.conversations.state(a.id).unwrap().sessions().unwrap()[0].conversation_id,
        "a"
    );
    assert!(
        shell
            .conversations
            .state(b.id)
            .unwrap()
            .sessions()
            .is_none()
    );
}

#[test]
fn conversations_tab_close_reclaims_state_and_drops_late_results() {
    use crate::adapters::conversations::tests::{project, row};
    use dozer_panel_conversations::Message as C;
    let (mut shell, _rt, _) = conversations_shell("conv-close");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    shell.conversations.ensure_state(&a);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Close(a.id)),
    );
    assert!(shell.conversations.state(a.id).is_none());
    send(
        &mut shell,
        Msg::Conversations(a.id, C::SessionsRefreshed(a.id, Ok(vec![row("late")]))),
    );
    assert!(shell.conversations.state(a.id).is_none());
}

#[test]
fn conversations_project_delete_reclaims_state() {
    use crate::adapters::conversations::tests::project;
    let (mut shell, _rt, _) = conversations_shell("conv-delete");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    shell.conversations.ensure_state(&a);
    send(
        &mut shell,
        Msg::ProjectDeleteDone {
            project_id: a.id,
            deregistered: true,
            errors: vec![],
        },
    );
    assert!(shell.conversations.state(a.id).is_none());
}

#[test]
fn conversations_shared_daemon_recovery_fetches_once_without_starting_another_lifecycle() {
    use crate::adapters::agent::{AgentShellMsg, Status};
    use crate::adapters::conversations::tests::{project, receive};
    let (mut shell, rt, fake) = conversations_shell("conv-recovery");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    shell.agent.shell.status = Status::Unavailable("offline".into());
    press(&mut shell, &shell::conversations_id());
    assert!(shell.conversations.state(a.id).is_some());
    assert!(fake.calls.lock().unwrap().is_empty());
    send(&mut shell, Msg::AgentShell(AgentShellMsg::Ensured(Ok(()))));
    let (pid, m) = receive(&mut shell.conversations, &rt);
    send(&mut shell, Msg::Conversations(pid, m));
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    assert!(
        shell
            .conversations
            .state(a.id)
            .unwrap()
            .sessions()
            .is_some()
    );
}

#[test]
fn conversations_project_switch_refreshes_the_visible_new_project_only() {
    use crate::adapters::conversations::tests::{project, receive};
    let (mut shell, rt, fake) = conversations_shell("conv-switch");
    let a = project(1, "/a");
    let b = project(2, "/a/b");
    shell.projects.seed_for_test(a.clone());
    shell.projects.seed_for_test(b.clone());
    press(&mut shell, &shell::conversations_id());
    let _ = receive(&mut shell.conversations, &rt);
    // The new project's persisted layout also has Conversations selected.
    let mut defaults = shell::defaults();
    defaults.selected[1] = shell::conversations_id();
    let layout = ShellModel::new(
        defaults.rails,
        defaults.selected,
        defaults.left_width,
        defaults.window,
    )
    .unwrap();
    let path = shell.project_shell_path_for(a.id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    bytehost_chrome::persist::save_atomic(&path, &layout).unwrap();
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(a.id)),
    );
    let _ = receive(&mut shell.conversations, &rt);
    let calls = fake.calls.lock().unwrap();
    assert_eq!(
        calls.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(),
        vec!["/a/b", "/a"]
    );
}

#[test]
fn conversations_deleting_the_current_project_refreshes_the_remaining_visible_project() {
    use crate::adapters::conversations::tests::{project, receive};
    let (mut shell, rt, fake) = conversations_shell("conv-delete-switch");
    let a = project(1, "/a");
    let b = project(2, "/a/b");
    shell.projects.seed_for_test(a.clone());
    shell.projects.seed_for_test(b.clone());
    press(&mut shell, &shell::conversations_id());
    let _ = receive(&mut shell.conversations, &rt);
    let mut defaults = shell::defaults();
    defaults.selected[1] = shell::conversations_id();
    let model = ShellModel::new(
        defaults.rails,
        defaults.selected,
        defaults.left_width,
        defaults.window,
    )
    .unwrap();
    let path = shell.project_shell_path_for(a.id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    bytehost_chrome::persist::save_atomic(&path, &model).unwrap();
    send(
        &mut shell,
        Msg::ProjectDeleteDone {
            project_id: b.id,
            deregistered: true,
            errors: vec![],
        },
    );
    assert!(shell.conversations.state(b.id).is_none());
    assert_eq!(shell.projects.current_project_id(), Some(a.id));
    let _ = receive(&mut shell.conversations, &rt);
    assert_eq!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.0.clone())
            .collect::<Vec<_>>(),
        vec!["/a/b", "/a"]
    );
}

type PendingUnavailableConversations = (
    ProductShell,
    tokio::runtime::Runtime,
    Arc<crate::adapters::conversations::tests::FakeConversation>,
    dozer_model::ProjectInfo,
    (i64, dozer_panel_conversations::Message),
);
fn pending_unavailable_conversations(tag: &str) -> PendingUnavailableConversations {
    use crate::adapters::conversations::tests::{project, receive};
    let (mut shell, rt, fake) = conversations_shell(tag);
    let project = project(1, "/a");
    shell.projects.seed_for_test(project.clone());
    *fake.error.lock().unwrap() = Some(dozer_services::ServiceError::new(
        dozer_services::ServiceErrorKind::Unavailable,
        "socket disconnected",
    ));
    press(&mut shell, &shell::conversations_id());
    let pending = receive(&mut shell.conversations, &rt);
    (shell, rt, fake, project, pending)
}

fn deliver_conversations_task(
    shell: &mut ProductShell,
    rt: &tokio::runtime::Runtime,
    pid: i64,
    message: dozer_panel_conversations::Message,
) {
    use iced::futures::StreamExt;
    let task = Product::update(
        shell,
        HostMessage::Product(Msg::Conversations(pid, message)),
    );
    if let Some(mut stream) = iced_runtime::task::into_stream(task) {
        let messages = rt.block_on(async {
            let mut messages = vec![];
            while let Some(action) = stream.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    messages.push(message);
                }
            }
            messages
        });
        for message in messages {
            send(shell, message);
        }
    }
}

#[test]
fn conversations_accepted_unavailable_changes_shared_status_and_retry_refetches() {
    use crate::adapters::agent::{AgentShellMsg, Status};
    use crate::adapters::conversations::tests::{receive, view_texts};
    let (mut shell, rt, fake, project, (pid, message)) =
        pending_unavailable_conversations("conv-accepted-unavailable");
    assert_eq!(shell.agent.shell.status, Status::Ready);
    deliver_conversations_task(&mut shell, &rt, pid, message);
    assert!(
        matches!(&shell.agent.shell.status, Status::Unavailable(reason) if reason.contains("socket disconnected"))
    );
    assert!(
        shell
            .conversations
            .notice
            .as_deref()
            .unwrap()
            .contains("socket disconnected")
    );
    let texts = view_texts(
        &shell.conversations,
        Some(&project),
        &shell.agent.shell,
        700.,
        false,
    );
    assert!(
        texts
            .iter()
            .any(|text| text.contains("socket disconnected")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == "重试"), "{texts:?}");
    assert!(
        !texts
            .iter()
            .any(|text| text.contains("没有会话") || text.contains("No conversations")),
        "{texts:?}"
    );
    let empty =
        dozer_panel_conversations::i18n::t("empty.no_sessions", "No conversations yet", "zh-CN");
    assert!(!texts.contains(&empty), "{texts:?}");
    *fake.error.lock().unwrap() = None;
    let retry = Product::update(
        &mut shell,
        HostMessage::Product(Msg::AgentShell(AgentShellMsg::Retry)),
    );
    assert_eq!(shell.agent.shell.status, Status::Checking);
    // Retry queues exactly the existing daemon ensure task; do not launch a daemon in this test.
    assert!(iced_runtime::task::into_stream(retry).is_some());
    send(&mut shell, Msg::AgentShell(AgentShellMsg::Ensured(Ok(()))));
    let (pid, message) = receive(&mut shell.conversations, &rt);
    deliver_conversations_task(&mut shell, &rt, pid, message);
    assert_eq!(shell.agent.shell.status, Status::Ready);
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    assert_eq!(
        shell
            .conversations
            .state(project.id)
            .unwrap()
            .sessions()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn conversations_stale_unavailable_does_not_change_shared_daemon_status() {
    use crate::adapters::agent::Status;
    let (mut shell, rt, _, project, (pid, message)) =
        pending_unavailable_conversations("conv-stale-unavailable");
    let _ = shell.conversations.activate(&project);
    deliver_conversations_task(&mut shell, &rt, pid, message);
    assert_eq!(shell.agent.shell.status, Status::Ready);
    assert!(shell.conversations.notice.is_none());
}

#[test]
fn conversations_closed_project_unavailable_does_not_change_shared_daemon_status() {
    use crate::adapters::agent::Status;
    let (mut shell, rt, _, project, (pid, message)) =
        pending_unavailable_conversations("conv-closed-unavailable");
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Close(project.id)),
    );
    deliver_conversations_task(&mut shell, &rt, pid, message);
    assert_eq!(shell.agent.shell.status, Status::Ready);
    assert!(shell.conversations.notice.is_none());
    assert!(shell.conversations.state(project.id).is_none());
}

#[test]
fn conversations_reopened_owner_unavailable_does_not_change_shared_daemon_status() {
    use crate::adapters::agent::Status;
    let (mut shell, rt, _, project, (pid, message)) =
        pending_unavailable_conversations("conv-reopened-unavailable");
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Close(project.id)),
    );
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Opened(Ok(Some(project.clone())))),
    );
    deliver_conversations_task(&mut shell, &rt, pid, message);
    assert_eq!(shell.agent.shell.status, Status::Ready);
    assert!(shell.conversations.notice.is_none());
    assert!(
        shell
            .conversations
            .state(project.id)
            .unwrap()
            .sessions()
            .is_none()
    );
}

#[test]
fn browser_is_registered_as_a_native_panel_without_surfaces() {
    let shell = fresh("browser-catalog");
    let entry = shell
        .catalog
        .get(&shell::browser_id())
        .expect("browser registered");
    assert_eq!(entry.title, "浏览器");
    assert!(entry.surfaces.is_empty());
}

/// 面板被切入时建当前项目的状态;已经显示时切项目,新项目也立刻有状态(不是空白);
/// 关掉项目清理它的状态。
#[test]
fn browser_state_follows_the_visible_panel_and_the_current_project() {
    use crate::projects::Message as P;
    let dir = test_temp_dir("browser-project-follow");
    for name in ["a", "b"] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    let project = |id: i64, name: &str| dozer_model::ProjectInfo {
        id,
        path: dir.join(name).to_string_lossy().into_owned(),
        name: name.into(),
        last_active_ms: id as u64,
        created_ms: 1,
        updated_ms: 1,
    };
    let (a, b) = (project(1, "a"), project(2, "b"));
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    send(
        &mut shell,
        Msg::Projects(P::Listed(Ok(crate::projects::Listing::scan(vec![
            a.clone(),
            b.clone(),
        ])))),
    );
    shell.projects.add_tab_for_test(a.id);
    shell.projects.add_tab_for_test(b.id);
    send(&mut shell, Msg::Projects(P::Activate(a.id)));
    assert!(shell.browser.state(a.id).is_none(), "面板没显示:不建状态");
    press(&mut shell, &shell::browser_id());
    assert!(shell.panel_visible(&shell::browser_id()));
    assert!(
        shell.browser.state(a.id).is_some(),
        "切入面板:当前项目有状态"
    );
    assert!(shell.browser.state(b.id).is_none());
    send(&mut shell, Msg::Projects(P::Activate(b.id)));
    assert!(
        shell.browser.state(b.id).is_some(),
        "面板已显示时切项目:新项目立刻有状态"
    );
    // 项目 A 的页签保留(切回来还在),不因为切走就丢。
    assert!(shell.browser.state(a.id).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Msg::Browser` 按信封里的项目路由,不按此刻聚焦的项目:迟到的 A 的消息不能改到 B 身上。
#[test]
fn browser_messages_route_to_the_project_that_sent_them() {
    let mut shell = fresh("browser-routing");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    shell.browser.attach_handle(rt.handle().clone());
    let (a, b) = (info(1), info(2));
    shell.browser.ensure_state(&a);
    shell.browser.ensure_state(&b);
    // 这两个项目没有真的打开(测试壳里没有项目页签):消息被丢弃,状态原样。
    send(
        &mut shell,
        Msg::Browser(
            1,
            dozer_panel_browser::Message::OpenUrl("https://x.com/".into()),
        ),
    );
    assert_eq!(shell.browser.state(1).unwrap().tab_count(), 1);
    assert_eq!(shell.browser.state(2).unwrap().tab_count(), 1);
}

/// 关掉项目时,浏览器状态与排队的导航一并清掉。
#[test]
fn closing_a_project_clears_its_browser_state() {
    let mut shell = fresh("browser-close");
    let a = info(1);
    shell.browser.ensure_state(&a);
    shell.browser.close_project(a.id);
    assert!(shell.browser.state(a.id).is_none());
}

/// ⌘F:启动时装一次菜单项;信号通道接进事件流;更新里打开当前项目的查找条并同步原生层。
#[test]
fn the_find_shortcut_is_installed_once_and_handled() {
    let prod = production_source();
    assert_eq!(prod.matches("install_find_shortcut(").count(), 1);
    for required in [
        "take_find_shortcut_receiver()",
        "Msg::BrowserFindShortcut",
        "self.browser.open_find(pid)",
    ] {
        assert!(prod.contains(required), "缺少 {required}");
    }
}

/// 浏览器第一次显示时必须装 Edit 菜单(没有它 webview 里 ⌘A/⌘C/⌘V/⌘X 全不能用,探针实测)。
/// 装菜单要主线程 + 真实 NSApplication,测试里调不得;这里钉住调用没被删掉、且只在浏览器分支里。
#[test]
fn showing_the_browser_installs_the_edit_menu() {
    let prod = production_source();
    let branch_start = prod
        .find("if *panel == shell::browser_id() {")
        .expect("browser on_visible branch");
    let branch = &prod[branch_start..branch_start + 900];
    assert!(branch.contains("install_standard_edit_menu()"));
    assert_eq!(prod.matches("install_standard_edit_menu()").count(), 1);
}

#[test]
fn registers_product_panels() {
    let shell = ProductShell::new();
    for id in shell::all_panels() {
        assert!(shell.catalog.contains(&id), "{id}");
    }
    assert_eq!(shell.catalog.len(), 9);
    // 编辑器声明一个主 Surface 槽位;纯 iced 原生面板不声明。
    assert_eq!(
        shell.catalog.get(&shell::markdown_id()).unwrap().surfaces,
        vec![bytehost_desktop::SurfaceSlot::MAIN]
    );
}

#[test]
fn dismiss_layer_press_closes_the_menu() {
    let mut shell = fresh("agent-overflow-dismiss");
    shell.agent.overflow = Some((7, (10.0, 10.0)));
    let _ = Product::update(&mut shell, HostMessage::Product(Msg::AgentOverflowDismiss));
    assert!(shell.agent.overflow.is_none());
}

#[test]
fn escape_closes_the_topmost_overlay_then_nothing_else() {
    use crate::adapters::agent::PickerMenu;
    let mut shell = fresh("agent-escape");
    shell.agent.open_picker(PickerMenu { pid: 7, at: None });
    let _ = Product::update(&mut shell, HostMessage::Product(Msg::AgentEscape));
    assert!(shell.agent.picker.is_none());
    shell.agent.overflow = Some((7, (10.0, 10.0)));
    let _ = Product::update(&mut shell, HostMessage::Product(Msg::AgentEscape));
    assert!(shell.agent.overflow.is_none());
    // 没有覆盖层时 Esc 什么都不做(不 panic)。
    let _ = Product::update(&mut shell, HostMessage::Product(Msg::AgentEscape));
    assert!(!shell.agent.overlay_is_open());
}

#[test]
fn confirm_dialog_blocks_terminal_keys() {
    use dozer_panel_agent::state::AgentPanelState;
    let mut shell = fresh("agent-confirm-blocks");
    assert!(!shell.agent_keys_blocked());
    let mut state = AgentPanelState::new();
    state.pending_close_tab = Some("s1".into());
    shell.agent.states.insert(7, state);
    assert!(shell.agent.confirm_is_open(Some(7)));
    // 覆盖层同样阻断键盘。
    shell.agent.open_overflow(7, (0.0, 0.0));
    assert!(shell.agent_keys_blocked());
}

fn focus_search(shell: &mut ProductShell, pid: i64, focused: bool) {
    let empty = dozer_panel_conversations::WorkspaceState::default();
    let state = shell.conversations.state(pid).unwrap_or(&empty);
    let token = state.requests.begin(Some(pid), "host-search-focus");
    send(shell, Msg::ConversationSearchFocused(pid, token, focused));
}

#[test]
fn conversations_hidden_filter_requests_are_drained_without_opening_or_changing_filter() {
    use crate::adapters::conversations::tests::project;
    use dozer_panel_conversations::Message as C;
    let (mut shell, _rt, _) = conversations_shell("conv-hidden-menu");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    shell.conversations.ensure_state(&a);
    send(
        &mut shell,
        Msg::Conversations(
            1,
            C::AgentFilterSelect(Some(dozer_model::AgentKind::Claude)),
        ),
    );
    send(
        &mut shell,
        Msg::Conversations(1, C::AgentFilterOpen { at: (0., 0.) }),
    );
    assert!(shell.conversations.take_requests().is_empty());
    assert!(!shell.conversations.state(1).unwrap().agent_picker_open());
    assert_eq!(
        shell.conversations.state(1).unwrap().agent_filter(),
        Some(dozer_model::AgentKind::Claude)
    );
}

#[test]
fn conversations_iced_fallback_closes_agent_overlays_and_agent_picker_closes_it() {
    use crate::adapters::agent::PickerMenu;
    use crate::adapters::conversations::tests::project;
    let (mut shell, rt, _) = conversations_shell("conv-iced-fallback");
    shell.agent.attach_handle(rt.handle().clone());
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    shell.conversations.ensure_state(&a);
    shell
        .agent
        .states
        .insert(1, dozer_panel_agent::state::AgentPanelState::new());
    shell.agent.open_picker(PickerMenu { pid: 1, at: None });
    shell.show_iced_conversation_filter(1);
    assert!(!shell.agent.overlay_is_open());
    assert!(shell.conversations.state(1).unwrap().agent_picker_open());
    send(
        &mut shell,
        Msg::Agent(1, dozer_panel_agent::update::Message::PickerToggle),
    );
    assert!(!shell.conversations.state(1).unwrap().agent_picker_open());
    assert!(shell.agent.picker.is_some());
    shell.agent.open_overflow(1, (0., 0.));
    shell.show_iced_conversation_filter(1);
    assert!(!shell.agent.overlay_is_open());
    assert!(shell.conversations.state(1).unwrap().agent_picker_open());
    assert!(shell.agent.states[&1].term_tab_overflow_anchor.is_none());
    assert!(!shell.agent.states[&1].agent_picker_open);
    send(
        &mut shell,
        Msg::Conversations(1, dozer_panel_conversations::Message::AgentFilterClose),
    );
    assert!(!shell.conversations.state(1).unwrap().agent_picker_open());
}

#[test]
fn overlays_stay_mutually_exclusive_with_the_agent_picker_and_overflow_menu() {
    use crate::adapters::agent::PickerMenu;
    let mut shell = fresh("conv-iced-overlay-exclusion");
    shell
        .agent
        .states
        .insert(1, dozer_panel_agent::state::AgentPanelState::new());
    shell.agent.open_picker(PickerMenu { pid: 1, at: None });
    assert!(shell.agent.picker.is_some() && shell.agent.overflow.is_none());
    shell.agent.open_overflow(1, (0., 0.));
    assert!(shell.agent.picker.is_none() && shell.agent.overflow.is_some());
    shell.agent.open_picker(PickerMenu { pid: 1, at: None });
    assert!(shell.agent.picker.is_some() && shell.agent.overflow.is_none());
    assert!(shell.agent_keys_blocked());
}

#[test]
fn conversations_real_focus_operation_updates_gain_and_loss_and_rejects_closed_owner() {
    use crate::adapters::conversations::tests::{project, search_focus_feedback};
    let (mut shell, rt, _) = conversations_shell("conv-real-focus");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    press(&mut shell, &shell::conversations_id());
    for focused in [true, false] {
        let task = Product::update(
            &mut shell,
            HostMessage::Product(Msg::ConversationSearchFocusFrame(1)),
        );
        let message = search_focus_feedback(&shell.conversations, &a, &rt, task, focused);
        send(&mut shell, message);
        assert_eq!(
            shell.conversations.state(1).unwrap().search_focused(),
            focused
        );
    }
    let task = Product::update(
        &mut shell,
        HostMessage::Product(Msg::ConversationSearchFocusFrame(1)),
    );
    let stale = search_focus_feedback(&shell.conversations, &a, &rt, task, true);
    shell.conversations.close_project(1);
    shell.conversations.ensure_state(&a);
    send(&mut shell, stale);
    assert!(
        !shell.conversations.state(1).unwrap().search_focused(),
        "closed owner's query must not focus a reopened state"
    );
}

#[test]
fn conversations_opposite_rail_allows_agent_keys_until_search_really_has_focus() {
    use crate::adapters::conversations::tests::project;
    let (mut shell, _rt, _) = conversations_shell("conv-both-rails");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a);
    press(&mut shell, &shell::conversations_id());
    send(
        &mut shell,
        Msg::Shell(ShellMsg::RailDragMove {
            side: Side::Left,
            index: 0,
        }),
    );
    send(&mut shell, Msg::Shell(ShellMsg::PointerReleased));
    assert!(shell.panel_visible(&shell::conversations_id()));
    assert!(shell.panel_visible(&shell::agent_id()));
    assert!(!shell.agent_keys_blocked());
    focus_search(&mut shell, 1, true);
    assert!(shell.agent_keys_blocked());
    let _ = update_host(
        &mut shell,
        HostMessage::Product(Msg::Shell(ShellMsg::TogglePane(shell::conversations_id()))),
    );
    assert!(!shell.conversations.state(1).unwrap().search_focused());
    assert!(!shell.agent_keys_blocked());
}

#[test]
fn conversations_state_changed_alone_does_not_refresh() {
    use crate::adapters::conversations::tests::project;
    let (mut shell, rt, fake) = conversations_shell("conv-state-event");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    shell.conversations.ensure_state(&a);
    shell.agent.push_host_event_for_test(
        1,
        dozer_panel_agent::adapter::AgentHostEvent::StateChanged {
            tab_id: 0,
            agent: dozer_model::AgentKind::Claude,
            state: dozer_model::AgentState::Running,
            transcript_path: None,
        },
    );
    let _ = update_host(&mut shell, HostMessage::Product(Msg::Tick));
    rt.block_on(async { tokio::task::yield_now().await });
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(shell.conversations.dirty.is_empty());
}

#[test]
fn conversations_host_turn_events_respect_readiness_visibility_and_current_project() {
    use crate::adapters::agent::Status;
    use crate::adapters::conversations::tests::{project, receive};
    use dozer_panel_agent::adapter::AgentHostEvent;
    let (mut shell, rt, fake) = conversations_shell("conv-turn-events");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    shell.conversations.ensure_state(&a);
    // Hidden event defers work.
    shell
        .agent
        .push_host_event_for_test(1, AgentHostEvent::TurnEnded { tab_id: 0 });
    let _ = update_host(&mut shell, HostMessage::Product(Msg::Tick));
    assert!(shell.conversations.dirty.contains(&1));
    press(&mut shell, &shell::conversations_id());
    let _ = receive(&mut shell.conversations, &rt);
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    assert!(!shell.conversations.dirty.contains(&1));
    // Visible current ready event refreshes immediately.
    shell
        .agent
        .push_host_event_for_test(1, AgentHostEvent::TurnEnded { tab_id: 0 });
    let _ = update_host(&mut shell, HostMessage::Product(Msg::Tick));
    let _ = receive(&mut shell.conversations, &rt);
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    shell.agent.shell.status = Status::Unavailable("offline".into());
    shell
        .agent
        .push_host_event_for_test(1, AgentHostEvent::TurnEnded { tab_id: 0 });
    let _ = update_host(&mut shell, HostMessage::Product(Msg::Tick));
    rt.block_on(async { tokio::task::yield_now().await });
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    shell.agent.shell.status = Status::Ready;
    shell.projects.seed_for_test(project(2, "/b"));
    shell
        .agent
        .push_host_event_for_test(1, AgentHostEvent::TurnEnded { tab_id: 0 });
    shell
        .agent
        .push_host_event_for_test(2, AgentHostEvent::TurnEnded { tab_id: 0 });
    let _ = update_host(&mut shell, HostMessage::Product(Msg::Tick));
    rt.block_on(async { tokio::task::yield_now().await });
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    assert!(shell.conversations.state(2).is_none());
}

#[test]
fn conversations_search_focus_blocks_keys_and_late_hidden_focus_is_ignored() {
    use crate::adapters::conversations::tests::project;
    let (mut shell, _rt, _) = conversations_shell("conv-focus-routing");
    let a = project(1, "/a");
    shell.projects.seed_for_test(a.clone());
    press(&mut shell, &shell::conversations_id());
    focus_search(&mut shell, 1, true);
    assert!(shell.conversations.state(1).unwrap().search_focused());
    assert!(shell.agent_keys_blocked());
    focus_search(&mut shell, 1, false);
    assert!(!shell.conversations.state(1).unwrap().search_focused());
    press(&mut shell, &shell::agent_id());
    focus_search(&mut shell, 1, true);
    assert!(!shell.conversations.state(1).unwrap().search_focused());
    assert!(!shell.agent_keys_blocked());
    press(&mut shell, &shell::conversations_id());
    focus_search(&mut shell, 2, true);
    assert!(!shell.conversations.state(1).unwrap().search_focused());
    shell.conversations.close_project(1);
    focus_search(&mut shell, 1, true);
    assert!(shell.conversations.state(1).is_none());
}

#[test]
fn conversations_selected_with_agent_hidden_blocks_uncaptured_terminal_keys() {
    let mut shell = fresh("conv-hidden-keys");
    assert!(!shell.agent_keys_blocked());
    press(&mut shell, &shell::conversations_id());
    assert!(!shell.panel_visible(&shell::agent_id()));
    assert!(shell.agent_keys_blocked());
}

#[test]
fn captured_key_events_never_reach_the_terminal() {
    let event = iced::keyboard::Event::KeyPressed {
        key: iced::keyboard::Key::Character("x".into()),
        modified_key: iced::keyboard::Key::Character("x".into()),
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        location: iced::keyboard::Location::Standard,
        modifiers: iced::keyboard::Modifiers::default(),
        text: Some("x".into()),
        repeat: false,
    };
    assert!(agent_key_message(iced::event::Status::Captured, &event).is_none());
    assert!(matches!(
        agent_key_message(iced::event::Status::Ignored, &event),
        Some(Msg::AgentKey(_))
    ));
}

#[test]
fn escape_and_outside_click_close_the_picker_without_creating() {
    use crate::adapters::agent::PickerMenu;
    let mut shell = fresh("agent-picker-close");
    let mut state = dozer_panel_agent::state::AgentPanelState::new();
    state.agent_picker_open = true;
    shell.agent.states.insert(7, state);
    shell.agent.picker = Some(PickerMenu { pid: 7, at: None });
    let _ = Product::update(&mut shell, HostMessage::Product(Msg::AgentPickerClose));
    assert!(shell.agent.picker.is_none());
    assert!(!shell.agent.states[&7].agent_picker_open);
    assert!(
        shell.agent.states[&7].tabs.is_empty(),
        "nothing was created"
    );
}

#[test]
fn the_agent_panel_is_registered_in_the_catalog_and_its_messages_reach_the_shell() {
    let mut shell = fresh("agent-catalog");
    let entry = shell.catalog.get(&shell::agent_id()).expect("registered");
    assert_eq!(entry.title, "Agent");
    // S6a:默认状态改为 Unknown(启动序列开始时置 Checking)。
    assert!(shell.agent.shell.status == crate::adapters::agent::Status::Unknown);
    let _ = Product::update(
        &mut shell,
        HostMessage::Product(Msg::AgentShell(
            crate::adapters::agent::AgentShellMsg::Ensured(Err("x".into())),
        )),
    );
    assert_eq!(
        shell.agent.shell.status,
        crate::adapters::agent::Status::Unavailable("x".into())
    );
}

#[test]
fn the_default_shell_shows_the_editor_on_the_left_and_the_agent_on_the_right() {
    let shell = fresh("default");
    assert!(shell.panel_visible(&shell::markdown_id()));
    assert!(shell.panel_visible(&shell::agent_id()));
}

#[test]
fn a_panel_is_not_visible_when_its_zone_is_collapsed_or_covered_by_the_other_sides_maximize() {
    let mut shell = fresh("visible");
    press(&mut shell, &shell::markdown_id()); // collapses the left zone
    assert!(!shell.panel_visible(&shell::markdown_id()));
    press(&mut shell, &shell::markdown_id()); // expands it again
    assert!(shell.panel_visible(&shell::markdown_id()));
    let _ = Product::update(
        &mut shell,
        HostMessage::Product(Msg::Shell(ShellMsg::Maximize(Side::Right))),
    );
    assert!(
        !shell.panel_visible(&shell::markdown_id()),
        "covered by the right side's maximize"
    );
    assert!(shell.panel_visible(&shell::agent_id()));
}

#[test]
fn a_shell_change_is_saved_and_restored_on_the_next_start() {
    let dir = test_temp_dir("saved");
    let path = dir.join("shell.json");
    let mut shell = ProductShell::with_shell_path(path.clone());
    press(&mut shell, &shell::files_id());
    assert!(path.exists(), "a layout change is written right away");
    let again = ProductShell::with_shell_path(path);
    assert_eq!(again.shell.selected(Side::Left), &shell::files_id());
}

/// 复盘发现 4:高版本布局文件退出时**不得覆盖**。
#[test]
fn a_newer_schema_shell_file_is_never_overwritten() {
    let dir = test_temp_dir("newer");
    let path = dir.join("shell.json");
    let original = r#"{ "schema_version": 999, "left": ["digger.info"], "right": [] }"#;
    std::fs::write(&path, original).unwrap();
    let mut shell = ProductShell::with_shell_path(path.clone());
    press(&mut shell, &shell::files_id());
    let _ = Product::update(&mut shell, HostMessage::Product(Msg::Exit));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        original,
        "the original file stays byte for byte"
    );
    assert!(shell.boot_note.contains("布局未保存"));
}

#[test]
fn the_native_rect_loses_exactly_the_panel_header_and_never_goes_below_one_pixel() {
    let r = below_header(Rect::new(10.0, 100.0, 300.0, 400.0), 96.0);
    assert_eq!((r.x, r.y, r.w, r.h), (10.0, 196.0, 300.0, 304.0));
    assert_eq!(below_header(Rect::new(0.0, 0.0, 50.0, 40.0), 96.0).h, 1.0);
}

/// 评审关注点 4:库的 `update` 对 `ToggleListCollapse` / `CollapseHover` 是 `unreachable!`(它们必须由宿主拦截)。
/// 任何一条漏进去都会让进程崩溃,所以产品在 `Msg::Usage` 入口先拦截。
#[test]
fn library_messages_that_the_kernel_must_intercept_never_reach_the_library() {
    let mut shell = fresh("intercept");
    let _ = Product::update(
        &mut shell,
        HostMessage::Product(Msg::Usage(dozer_panel_usage::Message::CollapseHover(true))),
    );
    assert!(
        shell.shell.panes().get(&shell::usage_id()).is_none(),
        "hover changes nothing"
    );
    let _ = Product::update(
        &mut shell,
        HostMessage::Product(Msg::Usage(dozer_panel_usage::Message::ToggleListCollapse)),
    );
    assert_eq!(
        shell
            .shell
            .panes()
            .get(&shell::usage_id())
            .map(|d| d.collapsed),
        Some(true),
        "the library's toggle is routed to the shell"
    );
}

#[test]
fn a_successful_rename_updates_the_tab_title() {
    use crate::projects::Message as P;
    let dir = test_temp_dir("rename");
    std::fs::create_dir(dir.join("old-name")).unwrap();
    let old = dozer_model::ProjectInfo {
        id: 7,
        path: dir.join("old-name").to_string_lossy().into_owned(),
        name: "old-name".into(),
        last_active_ms: 1,
        created_ms: 1,
        updated_ms: 1,
    };
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    send(
        &mut shell,
        Msg::Projects(P::Listed(Ok(crate::projects::Listing::scan(vec![
            old.clone(),
        ])))),
    );
    shell.projects.open_tab_for_test(old.id);
    send(&mut shell, Msg::Projects(P::Activate(old.id)));
    assert_eq!(shell.projects.current_project().unwrap().name, "old-name");

    let mut renamed = old.clone();
    renamed.name = "new-name".into();
    send(
        &mut shell,
        Msg::Project(dozer_panel_project::Message::NameRenamed(
            old.id,
            Ok(renamed),
        )),
    );
    assert_eq!(
        shell.projects.current_project().unwrap().name,
        "new-name",
        "the registry is the only source of names, so the tab title follows it"
    );
}

/// 用户反馈(2026-10-20):Digger 的 Files 单击文件名就崩溃。根因:库对 `TreeRowPress` /
/// `TreeDragRelease` / `TreeRowDoubleClick` 的 `update` 是 `unreachable!`("由内核拦截"),
/// Digger 把它们原样交给了库。单击 = 按下 + 松开,必须只选中、不打开预览;双击才打开。
#[test]
fn a_single_click_on_a_file_only_selects_it_and_a_double_click_opens_the_preview() {
    use crate::projects::Message as P;
    use dozer_panel_files::Message as F;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let dir = test_temp_dir("click");
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(repo.join("a.txt"), "hello").unwrap();
    let file = repo.join("a.txt");
    let info = dozer_model::ProjectInfo {
        id: 3,
        path: repo.to_string_lossy().into_owned(),
        name: "repo".into(),
        last_active_ms: 1,
        created_ms: 1,
        updated_ms: 1,
    };
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    shell.files.attach_handle(rt.handle().clone());
    shell.preview = Some(crate::adapters::preview::PreviewHub::with_config_dir(
        crate::adapters::preview_native::Host::new(&dir),
        &dir,
    ));
    send(
        &mut shell,
        Msg::Projects(P::Listed(Ok(crate::projects::Listing::scan(vec![
            info.clone(),
        ])))),
    );
    shell.projects.open_tab_for_test(info.id);
    send(&mut shell, Msg::Projects(P::Activate(info.id)));
    // `open_tab_for_test` 已经让它成了当前项目,切换钩子不会再跑:手动指向树根。
    shell.files.set_project(Some(&info));
    if let Some(hub) = shell.preview.as_mut() {
        hub.set_current_project(Some(&info));
    }

    // 单击 = 按下 + 松开:只选中,不打开预览,不崩溃。
    send(
        &mut shell,
        Msg::Files(F::TreeRowPress {
            path: file.clone(),
            is_dir: false,
        }),
    );
    send(
        &mut shell,
        Msg::Files(F::TreeDragRelease {
            shift: false,
            command: false,
        }),
    );
    assert_eq!(shell.files.selected_paths(), vec![file.clone()]);
    assert!(
        !preview_has_tab_for(&shell, &file),
        "单击不应该打开预览(双击才打开)"
    );

    // 双击文件:在预览里打开。
    send(
        &mut shell,
        Msg::Files(F::TreeRowDoubleClick {
            path: file.clone(),
            is_dir: false,
        }),
    );
    assert!(preview_has_tab_for(&shell, &file), "双击文件应在预览里打开");

    // 双击目录:展开 / 折叠,不是预览。
    send(
        &mut shell,
        Msg::Files(F::TreeRowDoubleClick {
            path: repo.join("sub"),
            is_dir: true,
        }),
    );
}

/// 同一类崩溃的整类防护:库里"必须由宿主拦截"的每一条消息,经产品入口发进去都不能 panic。
#[test]
fn every_library_message_the_host_must_intercept_is_survivable() {
    use crate::projects::Message as P;
    use dozer_panel_files::Message as F;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let dir = test_temp_dir("intercepts");
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let file = repo.join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let info = dozer_model::ProjectInfo {
        id: 4,
        path: repo.to_string_lossy().into_owned(),
        name: "repo".into(),
        last_active_ms: 1,
        created_ms: 1,
        updated_ms: 1,
    };
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    shell.files.attach_handle(rt.handle().clone());
    send(
        &mut shell,
        Msg::Projects(P::Listed(Ok(crate::projects::Listing::scan(vec![
            info.clone(),
        ])))),
    );
    shell.projects.open_tab_for_test(info.id);
    send(&mut shell, Msg::Projects(P::Activate(info.id)));
    shell.files.set_project(Some(&info));
    for m in [
        F::TreeRowPress {
            path: file.clone(),
            is_dir: false,
        },
        F::TreeDragRelease {
            shift: false,
            command: false,
        },
        F::TreeRowDoubleClick {
            path: file.clone(),
            is_dir: false,
        },
        F::TreeRowDoubleClick {
            path: repo.clone(),
            is_dir: true,
        },
        F::CopyPath(file.clone(), dozer_panel_files::fs::PathKind::Relative),
        F::TextInputMenuOpen(dozer_panel_files::adapter::TextInputTarget {
            id: iced::widget::Id::new("x"),
            secure: false,
        }),
        F::FileHistoryRollbackPrevious(file.clone()),
        F::RequestSendToAgentTerminal {
            is_dir: false,
            relative: "a.txt".into(),
        },
    ] {
        send(&mut shell, Msg::Files(m));
    }
    // 左键松开(全局事件)也一样:没有拖拽在进行时是空操作。
    send(&mut shell, Msg::LeftButton(true));
    send(&mut shell, Msg::LeftButton(false));
}

/// 单击不是拖拽:按住时间太短或位移不够都不能推进到 `Dragging`;真拖拽两道阈值都要过。
#[test]
fn a_quick_click_never_becomes_a_drag_but_a_held_move_does() {
    use crate::projects::Message as P;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let dir = test_temp_dir("dragthreshold");
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let file = repo.join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let info = dozer_model::ProjectInfo {
        id: 5,
        path: repo.to_string_lossy().into_owned(),
        name: "repo".into(),
        last_active_ms: 1,
        created_ms: 1,
        updated_ms: 1,
    };
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    shell.files.attach_handle(rt.handle().clone());
    send(
        &mut shell,
        Msg::Projects(P::Listed(Ok(crate::projects::Listing::scan(vec![
            info.clone(),
        ])))),
    );
    shell.projects.open_tab_for_test(info.id);
    send(&mut shell, Msg::Projects(P::Activate(info.id)));
    shell.files.set_project(Some(&info));

    shell.files.set_window_probe((800.0, 600.0), (100.0, 100.0));
    shell.files.arm_tree_drag(file.clone(), false);
    // 位移够远但按住时间太短(trackpad 快速点按):不是拖拽。
    shell.files.set_window_probe((800.0, 600.0), (160.0, 100.0));
    assert!(!shell.files.maybe_confirm_tree_drag(true));
    // 按住够久但没动:也不是。
    std::thread::sleep(std::time::Duration::from_millis(350));
    shell.files.set_window_probe((800.0, 600.0), (100.0, 100.0));
    assert!(!shell.files.maybe_confirm_tree_drag(true));
    // 两道都过:才是拖拽。
    shell.files.set_window_probe((800.0, 600.0), (160.0, 100.0));
    assert!(shell.files.maybe_confirm_tree_drag(true));
    // 左键其实没按着却残留拖拽:自愈清空。
    assert!(!shell.files.maybe_confirm_tree_drag(false));
    assert!(!shell.files.tree_drag_active());
}

fn preview_has_tab_for(shell: &ProductShell, path: &std::path::Path) -> bool {
    let Some(project) = shell.projects.current_project() else {
        return false;
    };
    shell
        .preview
        .as_ref()
        .and_then(|hub| hub.state(ViewerPanel::Files, project.id))
        .is_some_and(|state| {
            state
                .pane
                .tabs()
                .iter()
                .any(|tab| matches!(&tab.kind, dozer_panel_preview::TabKind::File(p) if p == path))
        })
}

mod review_lifecycle {
    use super::*;
    include!("review.rs");
}

mod chat_lifecycle {
    use super::*;
    include!("chat.rs");
}

fn send(shell: &mut ProductShell, m: Msg) {
    let _ = Product::update(shell, HostMessage::Product(m));
    shell.markdown.settle_load_for_test();
}

include!("usage.rs");
include!("writing.rs");
include!("surface.rs");
include!("settings_presentation.rs");
include!("rail_pointer.rs");

fn load_sample_rows(shell: &mut ProductShell) {
    let scope = PathBuf::from("/sample/project");
    shell.usage.set_scope(Some(scope.clone()));
    let (scope, epoch) = shell.usage.scope_identity().expect("sample scope");
    send(
        shell,
        Msg::UsageResult(crate::adapters::usage::UsageResult {
            scope,
            epoch,
            message: crate::adapters::usage::sample_loaded_message(),
        }),
    );
}

#[test]
fn usage_layout_has_three_states() {
    let mut shell = fresh("layout3");
    assert_eq!(
        shell.usage_layout(),
        UsageLayout::ContentOnly,
        "no data yet: nothing to pair"
    );
    load_sample_rows(&mut shell);
    assert_eq!(shell.usage_layout(), UsageLayout::Paired);
    send(
        &mut shell,
        Msg::Shell(ShellMsg::TogglePane(shell::usage_id())),
    );
    assert_eq!(shell.usage_layout(), UsageLayout::Collapsed);
    send(
        &mut shell,
        Msg::Shell(ShellMsg::TogglePane(shell::usage_id())),
    );
    assert_eq!(shell.usage_layout(), UsageLayout::Paired);
}

#[test]
fn usage_route_rejects_stale_result_across_close_and_reopen() {
    let mut shell = fresh("usage-route-stale");
    let path = PathBuf::from("/projects/a");
    shell.usage.set_scope(Some(path.clone()));
    let (scope, epoch) = shell.usage.scope_identity().expect("first lifecycle");
    let stale = crate::adapters::usage::UsageResult {
        scope,
        epoch,
        message: crate::adapters::usage::sample_loaded_message(),
    };

    // 关闭全部项目后重新打开同一路径:生命周期变了,旧回包必须被拒绝。
    shell.usage.set_scope(None);
    shell.usage.set_scope(Some(path));
    send(&mut shell, Msg::UsageResult(stale));
    assert!(!shell.usage.has_agent_filter(), "old result must not land");
    assert_eq!(shell.usage_layout(), UsageLayout::ContentOnly);

    // 新生命周期的结果走同一条产品路由,正常落地。
    let (scope, epoch) = shell.usage.scope_identity().expect("second lifecycle");
    send(
        &mut shell,
        Msg::UsageResult(crate::adapters::usage::UsageResult {
            scope,
            epoch,
            message: crate::adapters::usage::sample_loaded_message(),
        }),
    );
    assert!(shell.usage.has_agent_filter());
    assert_eq!(shell.usage_layout(), UsageLayout::Paired);
}

#[test]
fn usage_route_rejects_result_for_another_scope() {
    let mut shell = fresh("usage-route-other-scope");
    shell.usage.set_scope(Some(PathBuf::from("/projects/b")));
    let (_, epoch) = shell.usage.scope_identity().expect("current lifecycle");
    send(
        &mut shell,
        Msg::UsageResult(crate::adapters::usage::UsageResult {
            scope: PathBuf::from("/projects/a"),
            epoch,
            message: crate::adapters::usage::sample_loaded_message(),
        }),
    );
    assert!(!shell.usage.has_agent_filter());
    assert_eq!(shell.usage_layout(), UsageLayout::ContentOnly);
}

#[test]
fn usage_route_rejects_bare_loaded_message() {
    let mut shell = fresh("usage-route-bare-loaded");
    shell.usage.set_scope(Some(PathBuf::from("/projects/a")));
    send(
        &mut shell,
        Msg::Usage(crate::adapters::usage::sample_loaded_message()),
    );
    assert!(!shell.usage.has_agent_filter());
    assert_eq!(shell.usage_layout(), UsageLayout::ContentOnly);
}

/// 评审关注点 3:文件里写着 collapsed 但此刻没有数据 —— 不能显示成一个空列表占位。
#[test]
fn collapsed_without_data_is_content_only() {
    let dir = test_temp_dir("collapsed-nodata");
    let path = dir.join("shell.json");
    std::fs::write(
        &path,
        r#"{ "panes": { "digger.usage": { "split": 0.35, "collapsed": true } } }"#,
    )
    .unwrap();
    let mut shell = ProductShell::with_shell_path(path);
    assert_eq!(
        shell
            .shell
            .panes()
            .get(&shell::usage_id())
            .map(|d| d.collapsed),
        Some(true)
    );
    assert_eq!(shell.usage_layout(), UsageLayout::ContentOnly);
    load_sample_rows(&mut shell);
    assert_eq!(
        shell.usage_layout(),
        UsageLayout::Collapsed,
        "the stored state shows up as soon as there is data"
    );
}

/// 评审关注点 1、2、5:原生图表只占内容栏,且和 body 读同一个 `usage_layout()`。
#[test]
fn native_rect_follows_the_layout() {
    use bytehost_chrome::PairRects;
    let content = Rect::new(693.0, 47.0, 448.0, 700.0);
    // 右区默认:内容在左、列表在右
    let paired = PairRects {
        first: Rect::new(939.0, 47.0, 154.0, 700.0),
        second: Rect::new(693.0, 47.0, 286.0, 700.0),
        divider: Rect::new(979.0, 47.0, 8.0, 700.0),
    };
    assert_eq!(
        usage_native_rect(UsageLayout::Paired, content, Some(paired)),
        paired.second,
        "only the content pane carries the chart"
    );
    // 无数据 / 收起:整个内容区,即便此刻还拿得到一份旧的配对矩形
    assert_eq!(
        usage_native_rect(UsageLayout::ContentOnly, content, Some(paired)),
        content
    );
    assert_eq!(
        usage_native_rect(UsageLayout::Collapsed, content, Some(paired)),
        content
    );
    // 镜像(拖到左栏):列表在左、内容在右 —— 取的仍是 `second`,位置由骨架几何给出
    let mirrored = PairRects {
        first: Rect::new(693.0, 47.0, 154.0, 700.0),
        second: Rect::new(855.0, 47.0, 286.0, 700.0),
        divider: Rect::new(847.0, 47.0, 8.0, 700.0),
    };
    assert_eq!(
        usage_native_rect(UsageLayout::Paired, content, Some(mirrored)),
        mirrored.second
    );
    // 没有配对矩形(该侧不是用量)时回落到内容区,不 panic
    assert_eq!(
        usage_native_rect(UsageLayout::Paired, content, None),
        content
    );
}

#[tokio::test]
async fn the_usage_view_builds_in_every_layout_and_side() {
    let mut shell = fresh("usage-views");
    let _ = Product::view(&shell); // ContentOnly
    load_sample_rows(&mut shell);
    let _ = Product::view(&shell); // Paired
    send(
        &mut shell,
        Msg::Shell(ShellMsg::TogglePane(shell::usage_id())),
    );
    let _ = Product::view(&shell); // Collapsed
    send(
        &mut shell,
        Msg::Shell(ShellMsg::TogglePane(shell::usage_id())),
    );
    // 拖到左栏(镜像)与放大态
    send(
        &mut shell,
        Msg::Shell(ShellMsg::PanelPress {
            panel: shell::group_chat_id(),
        }),
    );
    send(&mut shell, Msg::Shell(ShellMsg::PointerReleased));
    send(
        &mut shell,
        Msg::Shell(ShellMsg::PanelPress {
            panel: shell::usage_id(),
        }),
    );
    send(
        &mut shell,
        Msg::Shell(ShellMsg::RailDragMove {
            side: Side::Left,
            index: 0,
        }),
    );
    send(&mut shell, Msg::Shell(ShellMsg::PointerReleased));
    assert_eq!(shell.shell.side_of(&shell::usage_id()), Some(Side::Left));
    let _ = Product::view(&shell);
    send(&mut shell, Msg::Shell(ShellMsg::Maximize(Side::Left)));
    let _ = Product::view(&shell);
}

/// 点到「应用」面板会触发探测任务(`tokio::spawn`),所以需要运行时。
#[tokio::test]
async fn the_view_builds_in_the_states_a_user_can_reach() {
    let mut shell = fresh("view");
    let _ = Product::view(&shell);
    for panel in shell::all_panels() {
        press(&mut shell, &panel);
        let _ = Product::view(&shell);
    }
    let _ = Product::update(
        &mut shell,
        HostMessage::Product(Msg::Shell(ShellMsg::Maximize(Side::Left))),
    );
    let _ = Product::view(&shell);
    let _ = Product::update(&mut shell, HostMessage::Product(Msg::Exit));
    let _ = Product::view(&shell);
}

/// 复盘发现 6:真实 `ProductShell` 的 Surface 事件经 `update_host` 单次路由,不得无限递归。
/// `Created`/`Resumed` → 一次 `on_activated`;`Destroyed` → 一次 `on_closed`;`Hidden` → 无回调。
/// 修复前本用例会因 `route_lifecycle` → `update` → `route_lifecycle` 递归至栈溢出。
#[test]
fn surface_events_route_once_without_recursion() {
    let slot = bytehost_desktop::SurfaceSlot(7);
    let mut shell = ProductShell::new();

    let _ = update_host(
        &mut shell,
        HostMessage::Surface(HostSurfaceEvent::Created { slot }),
    );
    assert_eq!(shell.surface_callbacks, vec![slot], "Created 触发一次激活");

    shell.surface_callbacks.clear();
    let _ = update_host(
        &mut shell,
        HostMessage::Surface(HostSurfaceEvent::Resumed { slot }),
    );
    assert_eq!(shell.surface_callbacks, vec![slot], "Resumed 触发一次激活");

    shell.surface_callbacks.clear();
    let _ = update_host(
        &mut shell,
        HostMessage::Surface(HostSurfaceEvent::Hidden { slot }),
    );
    assert!(
        shell.surface_callbacks.is_empty(),
        "Hidden 不触发生命周期回调"
    );

    shell.surface_callbacks.clear();
    let _ = update_host(
        &mut shell,
        HostMessage::Surface(HostSurfaceEvent::Destroyed { slot }),
    );
    assert_eq!(
        shell.surface_callbacks,
        vec![slot],
        "Destroyed 触发一次关闭"
    );

    // 直接投 Surface 给 `Product::update` 也不得递归(它只消费,不再重投)。
    shell.surface_callbacks.clear();
    let _ = Product::update(
        &mut shell,
        HostMessage::Surface(HostSurfaceEvent::Created { slot }),
    );
    assert!(
        shell.surface_callbacks.is_empty(),
        "Surface 只在 update_host 路由一次,Product::update 不再分发"
    );
}

/// Review Focus 3:待办 webview 的底边永远给新增输入框让位,顶边让开库的
/// 顶栏行;列表收起 / 宽窄窗口都不重叠。
#[test]
fn todo_native_rect_never_overlaps_the_add_input() {
    let top = dozer_panel_todo::adapter::top_row_inner_h_px();
    let add = dozer_panel_todo::ADD_INPUT_MIN_HEIGHT;
    for (content, second) in [
        (
            Rect::new(0.0, 0.0, 640.0, 800.0),
            Rect::new(260.0, 0.0, 380.0, 800.0),
        ),
        (
            Rect::new(0.0, 0.0, 1600.0, 900.0),
            Rect::new(500.0, 0.0, 1100.0, 900.0),
        ),
        (
            Rect::new(0.0, 0.0, 700.0, 500.0),
            Rect::new(300.0, 0.0, 400.0, 500.0),
        ),
    ] {
        let pair = PairRects {
            first: Rect::new(content.x, content.y, 0.0, content.h),
            second,
            divider: Rect::new(second.x, second.y, 0.0, second.h),
        };
        for pair in [Some(pair), None] {
            let rect = todo_native_rect(content, pair, add);
            let slot = pair.map(|p| p.second).unwrap_or(content);
            assert!(rect.x >= slot.x && rect.y >= slot.y + top);
            assert!(rect.x + rect.w <= slot.x + slot.w + 0.001);
            assert!(
                rect.y + rect.h + add <= slot.y + slot.h + 0.001,
                "webview must not cover the add input: {rect:?} vs {slot:?}"
            );
        }
    }
}

#[test]
fn todo_native_is_destroyed_when_the_panel_is_not_visible() {
    let mut shell = fresh("todo-destroy");
    shell.window = Some(window::Id::unique());
    shell.todo.set_project(Some(1));
    press(&mut shell, &shell::todo_id());
    let _ = shell.sync_native();
    assert!(shell.todo.native.is_live(), "visible todo builds the view");
    press(&mut shell, &shell::files_id());
    let _ = shell.sync_native();
    assert!(
        !shell.todo.native.is_live(),
        "switching away must destroy the native view"
    );
}

#[test]
fn the_poll_tick_is_subscribed_only_while_the_panel_is_visible() {
    let mut shell = fresh("todo-poll");
    assert!(!todo_poll_active(&shell), "todo is not selected by default");
    press(&mut shell, &shell::todo_id());
    assert!(todo_poll_active(&shell));
    press(&mut shell, &shell::files_id());
    assert!(!todo_poll_active(&shell));
    shell.closing = true;
    assert!(!todo_poll_active(&shell));
}

#[test]
fn todo_message_variants_route_into_the_panel() {
    let mut shell = fresh("todo-route");
    press(&mut shell, &shell::todo_id());
    assert!(!shell.pane_collapsed(&shell::todo_id()));
    let _ = Product::update(
        &mut shell,
        HostMessage::Product(Msg::Todo(dozer_panel_todo::Message::ToggleListCollapse)),
    );
    assert!(
        shell.pane_collapsed(&shell::todo_id()),
        "ToggleListCollapse must flip the shell PaneStore"
    );
}

#[test]
fn group_chat_poll_is_off_by_default_and_when_closing() {
    let mut shell = ProductShell::new();
    assert!(!group_chat_poll_active(&shell));
    shell.closing = true;
    assert!(!group_chat_poll_active(&shell));
}

/// 弹窗卡片(移动 / 重命名、删除确认、关闭 Agent 确认)的宽度跟窗口走(40%,限在 360..=640),不能撑满整个窗口:
/// 共享库和 byteui 的卡片本身是"撑满"的,Dozer 把它们放进按窗口 40% 算好的独立弹窗,Digger 盖在界面上,
/// 宽度要自己限。`centered_modal` 统一做这件事,所以调用它必须给窗口宽度。
#[test]
fn a_modal_card_is_a_bounded_share_of_the_window_not_the_whole_width() {
    assert_eq!(modal_card_width(1000.), 400.);
    assert_eq!(modal_card_width(500.), 360., "窄窗口不小于下限");
    assert_eq!(modal_card_width(3000.), 640., "宽窗口不超过上限");
    // 真正排版:一张"撑满"的卡片被收进这个宽度。
    use crate::adapters::scale_widget_checks::layout;
    let card: Element<'_, Msg> = iced::widget::container(iced::widget::text("x"))
        .width(Length::Fill)
        .into();
    let mut view = bounded_card(card, 1290.);
    let (_, node, _) = layout(&mut view, 1290.);
    assert_eq!(node.bounds().width, modal_card_width(1290.));
    assert!(node.bounds().width < 1290. / 2.);
}

/// 弹窗(新建群聊、移动 / 删除确认、关闭 Agent 确认)盖在界面上,而原生网页视图永远在界面绘制之上:
/// 任何一块原生视图留在弹窗下面,都会把弹窗截出一个洞。所以有弹窗时,**每一块**原生面板都要停放,
/// 不只是浏览器和群聊。
#[test]
fn every_native_panel_is_parked_while_a_modal_is_open() {
    // 有区域、没关闭、没弹窗:显示。
    assert!(native_panel_shown(true, false, false));
    // 弹窗打开:停放。
    assert!(!native_panel_shown(true, false, true));
    // 没区域 / 正在关闭:本来就不显示。
    assert!(!native_panel_shown(false, false, false));
    assert!(!native_panel_shown(true, true, false));
}

/// 钉住 `sync_native_panels` 里用量 / 写字台 / 待办 / 预览都读同一个弹窗判断(`chat_overlay_open`),
/// 防止以后再有一块原生视图漏掉它。
#[test]
fn the_native_panels_all_read_the_shared_modal_flag() {
    let windowing = include_str!("../windowing.rs");
    for needle in ["usage_task", "markdown_task", "todo_task", "review_task"] {
        let at = windowing
            .find(&format!("let {needle}"))
            .unwrap_or_else(|| panic!("{needle}"));
        // 只看这一块自己的调用:到它第一个 `.map(Msg::` 为止,别处的 `modal_open` 不算。
        let rest = &windowing[at..];
        let end = rest.find(".map(Msg::").expect("每块都有自己的 map");
        let block = &rest[..end];
        assert!(
            block.contains("native_panel_shown(") || block.contains("modal_open"),
            "{needle} 要按弹窗停放"
        );
    }
    let preview = include_str!("../preview.rs");
    assert!(
        preview.contains("self.chat_overlay_open()"),
        "预览的原生页面要按弹窗停放"
    );
}
