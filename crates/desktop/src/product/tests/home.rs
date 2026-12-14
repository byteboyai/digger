use super::*;

fn project(id: i64, name: &str, updated: u64) -> dozer_model::ProjectInfo {
    dozer_model::ProjectInfo {
        id,
        path: format!("/tmp/digger-home-{id}"),
        name: name.into(),
        last_active_ms: updated,
        created_ms: updated,
        updated_ms: updated,
    }
}

#[test]
fn home_is_entered_only_when_no_project_is_open_and_not_already_there() {
    assert!(should_enter_home(0, Page::Workspace));
    assert!(!should_enter_home(0, Page::Home));
    assert!(!should_enter_home(1, Page::Workspace));
}

#[test]
fn the_editor_selftest_stays_in_the_workspace_so_its_webview_keeps_running() {
    // 首页会盖住工作区并停放写作台 webview;停放的 webview 不跑动画帧,harness 就卡住。
    let mut selftest = fresh("home-writing-selftest");
    selftest.writing_selftest = true;
    send(
        &mut selftest,
        Msg::Projects(crate::projects::Message::Listed(Ok(
            crate::projects::Listing::scan(vec![]),
        ))),
    );
    assert_eq!(selftest.page, Page::Workspace);

    // 普通会话没有项目时仍然自动进首页。
    let mut ordinary = fresh("home-writing-ordinary");
    send(
        &mut ordinary,
        Msg::Projects(crate::projects::Message::Listed(Ok(
            crate::projects::Listing::scan(vec![]),
        ))),
    );
    assert_eq!(ordinary.page, Page::Home);
}

#[test]
fn the_home_shell_ignores_everything_that_would_move_or_resize_a_panel() {
    use bytehost_chrome::{Divider, Side};
    for msg in [
        ShellMsg::DividerPress(Divider::Zones),
        ShellMsg::Maximize(Side::Left),
        ShellMsg::TogglePane(shell::home_projects_id()),
        ShellMsg::RailDragMove {
            side: Side::Left,
            index: 0,
        },
    ] {
        assert!(matches!(home_lift(msg), Msg::Shell(ShellMsg::Noop)));
    }
    assert!(matches!(
        home_lift(ShellMsg::PanelPress {
            panel: shell::home_recents_id()
        }),
        Msg::HomeShell(ShellMsg::PanelPress { .. })
    ));
}

#[test]
fn search_matches_the_name_ignoring_case_and_an_empty_query_keeps_everything() {
    let ps = [project(1, "Digger", 1), project(2, "notes", 2)];
    assert_eq!(filter_projects_by_search(&ps, "dig").len(), 1);
    assert_eq!(filter_projects_by_search(&ps, "DIG")[0].id, 1);
    assert_eq!(filter_projects_by_search(&ps, "").len(), 2);
    assert!(filter_projects_by_search(&ps, "zzz").is_empty());
    assert_eq!(
        filter_projects_by_search(&[project(3, "写作", 3)], "作").len(),
        1,
        "中文子串"
    );
}

#[test]
fn projects_are_listed_newest_first_five_per_page() {
    let ps: Vec<_> = (1..=12)
        .map(|i| project(i, &format!("p{i}"), i as u64))
        .collect();
    let page1 = paginate_recent_projects(&ps, 1);
    assert_eq!(
        page1.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![12, 11, 10, 9, 8]
    );
    assert_eq!(
        paginate_recent_projects(&ps, 3).len(),
        12,
        "三页最多 15 条,这里只有 12"
    );
    assert_eq!(paginate_recent_projects(&[], 1).len(), 0);
}

#[test]
fn a_new_search_goes_back_to_the_first_page() {
    let mut shell = fresh("home-search-pages");
    send(&mut shell, Msg::GoHome);
    for _ in 0..2 {
        send(&mut shell, Msg::Home(HomeMsg::MoreProjects));
    }
    assert_eq!(shell.home.pages, 3);
    send(&mut shell, Msg::Home(HomeMsg::SearchInput("dig".into())));
    assert_eq!(shell.home.search, "", "输入中还没提交");
    send(&mut shell, Msg::Home(HomeMsg::SearchSubmit));
    assert_eq!(shell.home.search, "dig");
    assert_eq!(shell.home.pages, 1);
}

#[test]
fn more_projects_adds_a_page_and_entering_home_resets_everything() {
    let mut shell = fresh("home-reset");
    send(&mut shell, Msg::GoHome);
    send(&mut shell, Msg::Home(HomeMsg::MoreProjects));
    assert_eq!(shell.home.pages, 2);
    send(&mut shell, Msg::Home(HomeMsg::SearchInput("x".into())));
    send(&mut shell, Msg::Home(HomeMsg::SearchSubmit));
    assert_eq!(shell.home.search, "x");
    // 切到"最近"再进首页:左栏回到项目列表。
    send(
        &mut shell,
        Msg::HomeShell(ShellMsg::PanelPress {
            panel: shell::home_recents_id(),
        }),
    );
    assert_eq!(shell.home.left, HomeLeftView::Recents);
    // 离开再进入才重置(已在首页时再点首页什么都不做)。
    shell.projects.seed_for_test(info(1));
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(1)),
    );
    send(&mut shell, Msg::GoHome);
    assert_eq!(shell.home.pages, 1);
    assert!(shell.home.search.is_empty());
    assert!(shell.home.search_draft.is_empty());
    assert_eq!(shell.home.left, HomeLeftView::ProjectList);
    assert_eq!(
        shell.home_shell.selected(bytehost_chrome::Side::Left),
        &shell::home_projects_id()
    );
}

#[tokio::test]
async fn opening_a_project_card_opens_its_folder_and_leaves_home() {
    use iced::futures::StreamExt;
    let mut shell = fresh("home-open-card");
    let info = project(1, "Digger", 1);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Listed(Ok(
            crate::projects::Listing::scan(vec![info.clone()]),
        ))),
    );
    assert_eq!(shell.page, Page::Home, "没有已开项目:自动进首页");
    let task = shell.on_home(HomeMsg::OpenProject(1));
    let mut stream = iced_runtime::task::into_stream(task).expect("打开项目任务");
    let mut opened = None;
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(m) = action {
            opened = Some(m);
        }
    }
    assert!(matches!(
        opened,
        Some(Msg::Projects(crate::projects::Message::FolderPicked(Some(ref p))))
            if p == std::path::Path::new(&info.path)
    ));
    // 打开成功的回包之后离开首页。
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Opened(Ok(Some(info)))),
    );
    assert_eq!(shell.page, Page::Workspace);
}

#[test]
fn a_card_whose_folder_is_gone_shows_the_open_notice_and_stays_on_home() {
    let mut shell = fresh("home-open-missing");
    let missing = project(9, "gone", 9);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Listed(Ok(
            crate::projects::Listing::scan(vec![missing]),
        ))),
    );
    assert_eq!(shell.page, Page::Home);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Opened(Ok(None))),
    );
    assert_eq!(shell.page, Page::Home, "打不开的项目不离开首页");
    assert!(
        shell
            .projects
            .notice()
            .is_some_and(|text| text.contains("不是可打开的文件夹")),
        "给出打开失败的提示"
    );
}

#[test]
fn entering_home_requests_recents_for_the_five_latest_projects() {
    // 取数任务本身在后台跑;这里钉住"用哪五个项目"这一半(纯函数)。
    let projects: Vec<_> = (1..=8)
        .map(|id| project(id, &format!("p{id}"), id as u64))
        .collect();
    let picked = crate::adapters::home_recents::recent_projects_for_home(&projects);
    assert_eq!(picked.len(), 5.min(projects.len()));
    assert_eq!(
        picked.iter().map(|p| p.id).collect::<Vec<_>>(),
        [8, 7, 6, 5, 4]
    );
    // 进入首页会推进代次并清空上一次的数据。
    let mut shell = fresh("home-recents-generation");
    send(&mut shell, Msg::GoHome);
    let first = shell.home.recents_generation;
    shell.projects.seed_for_test(info(1));
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(1)),
    );
    send(&mut shell, Msg::GoHome);
    assert!(shell.home.recents_generation > first);
    assert!(shell.home.recents.is_none());
}

#[test]
fn a_late_recents_result_after_leaving_home_is_ignored_and_not_applied_to_a_later_visit() {
    use crate::adapters::home_recents::HomeRecents;
    let mut shell = fresh("home-recents-stale");
    shell.projects.seed_for_test(info(1));
    send(&mut shell, Msg::GoHome);
    let stale_generation = shell.home.recents_generation;
    // 离开首页,再回来:旧结果属于上一次访问。
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(1)),
    );
    assert_eq!(shell.page, Page::Workspace);
    send(&mut shell, Msg::GoHome);
    let current_generation = shell.home.recents_generation;
    assert_ne!(stale_generation, current_generation);
    send(
        &mut shell,
        Msg::Home(HomeMsg::RecentsLoaded(
            stale_generation,
            HomeRecents::default(),
        )),
    );
    assert!(shell.home.recents.is_none(), "旧结果被丢弃");
    send(
        &mut shell,
        Msg::Home(HomeMsg::RecentsLoaded(
            current_generation,
            HomeRecents::default(),
        )),
    );
    assert!(shell.home.recents.is_some(), "本次结果被采用");
}

#[tokio::test]
async fn clicking_a_recent_card_opens_its_project() {
    use iced::futures::StreamExt;
    let mut shell = fresh("home-open-recent");
    let info = project(1, "Digger", 1);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Listed(Ok(
            crate::projects::Listing::scan(vec![info.clone()]),
        ))),
    );
    let task = shell.on_home(HomeMsg::OpenRecent(1));
    let mut stream = iced_runtime::task::into_stream(task).expect("打开项目任务");
    let mut opened = None;
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(m) = action {
            opened = Some(m);
        }
    }
    assert!(matches!(
        opened,
        Some(Msg::Projects(crate::projects::Message::FolderPicked(Some(ref p))))
            if p == std::path::Path::new(&info.path)
    ));
}

#[test]
fn the_browser_scope_follows_the_page() {
    use crate::adapters::browser_scope::BrowserScope;
    let mut shell = fresh("home-browser-scope");
    assert_eq!(shell.browser_scope(), None, "工作区且没有项目");
    shell.projects.seed_for_test(info(7));
    assert_eq!(shell.browser_scope(), Some(BrowserScope::Project(7)));
    send(&mut shell, Msg::GoHome);
    assert_eq!(shell.browser_scope(), Some(BrowserScope::Home));
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(7)),
    );
    assert_eq!(shell.browser_scope(), Some(BrowserScope::Project(7)));
    shell.closing = true;
    assert_eq!(shell.browser_scope(), None, "关闭中不给任何范围");
}

#[tokio::test]
async fn entering_home_creates_the_home_browser_once() {
    use crate::adapters::browser_scope::BrowserScope;
    let mut shell = fresh("home-browser-once");
    shell
        .browser
        .attach_handle(tokio::runtime::Handle::current());
    send(&mut shell, Msg::GoHome);
    let before = shell
        .browser
        .state(BrowserScope::Home)
        .expect("首页浏览器已建")
        .tab_count();
    assert_eq!(before, 1, "初始只有一个 byteboy.ai 页签");
    send(
        &mut shell,
        Msg::Browser(
            BrowserScope::Home,
            dozer_panel_browser::Message::OpenUrl("https://example.com/".into()),
        ),
    );
    send(&mut shell, Msg::GoHome);
    assert_eq!(
        shell.browser.state(BrowserScope::Home).unwrap().tab_count(),
        2,
        "两次进入之间用户开的页签还在"
    );
}

#[tokio::test]
async fn the_home_browser_is_never_written_to_disk() {
    use crate::adapters::browser_scope::{BrowserScope, HOME_URL};
    let dir = test_temp_dir("home-browser-disk");
    let mut shell = ProductShell::with_shell_path(dir.join("shell.json"));
    shell
        .browser
        .attach_handle(tokio::runtime::Handle::current());
    send(&mut shell, Msg::GoHome);
    let unique = "https://unique-home-tab.example/";
    send(
        &mut shell,
        Msg::Browser(
            BrowserScope::Home,
            dozer_panel_browser::Message::OpenUrl(unique.into()),
        ),
    );
    assert_eq!(
        shell.browser.state(BrowserScope::Home).unwrap().tab_count(),
        2,
        "首页浏览器确实开了新页签"
    );
    // 保存布局与项目页签:首页浏览器的页签不得出现在任何落盘文件里。
    shell.save_shell();
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Listed(Ok(
            crate::projects::Listing::scan(Vec::new()),
        ))),
    );
    fn all_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                all_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    all_files(&dir, &mut files);
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            !text.contains(HOME_URL),
            "{} 不该包含首页浏览器网址",
            path.display()
        );
        assert!(
            !text.contains(unique),
            "{} 不该包含首页浏览器的页签",
            path.display()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_home_browser_native_rect_comes_from_the_home_shell() {
    use crate::adapters::browser_scope::BrowserScope;
    let mut shell = fresh("home-browser-rect");
    send(&mut shell, Msg::GoHome);
    let inputs = shell.browser_native_inputs();
    assert_eq!(inputs.scope, Some(BrowserScope::Home));
    assert_eq!(inputs.panel, shell::home_browser_id());
    let expected = {
        let metrics = home_metrics();
        let side = shell.home_shell.side_of(&shell::home_browser_id()).unwrap();
        shell
            .home_shell
            .rects(&metrics)
            .content(side)
            .expect("首页右区内容矩形")
    };
    assert_eq!(inputs.content, Some(expected));
    assert_eq!(
        shell.home_shell.selected(bytehost_chrome::Side::Right),
        &shell::home_browser_id()
    );

    // 工作区:输入取工作区骨架里的浏览器面板矩形。
    let mut workspace = fresh("home-browser-rect-workspace");
    workspace.projects.seed_for_test(info(1));
    press(&mut workspace, &shell::browser_id());
    let inputs = workspace.browser_native_inputs();
    assert_eq!(inputs.scope, Some(BrowserScope::Project(1)));
    assert_eq!(inputs.panel, shell::browser_id());
    let expected = {
        let metrics = metrics_from_theme();
        let side = workspace.shell.side_of(&shell::browser_id()).unwrap();
        workspace
            .shell
            .rects(&metrics)
            .content(side)
            .expect("工作区浏览器面板矩形")
    };
    assert_eq!(inputs.content, Some(expected));
}

#[test]
fn clicking_home_enters_it_and_resets_the_navigation_state() {
    let mut shell = fresh("home-enter");
    send(&mut shell, Msg::GoHome);
    assert_eq!(shell.page, Page::Home);
}

#[test]
fn selecting_a_project_tab_leaves_home() {
    let mut shell = fresh("home-tab-leave");
    shell.projects.seed_for_test(info(1));
    send(&mut shell, Msg::GoHome);
    assert_eq!(shell.page, Page::Home);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(1)),
    );
    assert_eq!(shell.page, Page::Workspace);
}

#[test]
fn closing_the_last_project_tab_enters_home() {
    let mut shell = fresh("home-tab-close");
    shell.projects.seed_for_test(info(1));
    assert_eq!(shell.page, Page::Workspace);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Close(1)),
    );
    assert_eq!(shell.page, Page::Home);
}

#[test]
fn no_workspace_panel_is_visible_while_home_is_current() {
    let mut shell = fresh("home-panels-hidden");
    send(&mut shell, Msg::GoHome);
    for panel in shell::all_panels() {
        assert!(!shell.panel_visible(&panel), "{panel} 不该在首页露出来");
    }
}

#[test]
fn agent_keys_are_blocked_on_home() {
    let mut shell = fresh("home-keys-blocked");
    send(&mut shell, Msg::GoHome);
    assert!(shell.agent_keys_blocked());
}

#[test]
fn the_preview_webviews_serve_no_project_while_home_is_showing() {
    let mut shell = fresh("home-preview-hidden");
    shell.projects.seed_for_test(info(1));
    assert!(shell.preview_project_now(false).is_some());
    send(&mut shell, Msg::GoHome);
    assert!(
        shell.preview_project_now(false).is_none(),
        "首页上要同步空清单,销毁文件/项目面板的预览页面"
    );
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(1)),
    );
    assert!(shell.preview_project_now(false).is_some());
    assert!(
        shell.preview_project_now(true).is_none(),
        "关闭中仍然不服务"
    );
}

#[test]
fn a_resize_while_minimized_or_unusable_is_ignored_on_home_too() {
    let mut shell = fresh("home-resize-guard");
    send(
        &mut shell,
        Msg::Shell(ShellMsg::Resized { w: 1200., h: 800. }),
    );
    send(&mut shell, Msg::GoHome);
    let size = shell.shell.window();
    shell.window_minimized = true;
    send(
        &mut shell,
        Msg::HomeShell(ShellMsg::Resized { w: 10., h: 10. }),
    );
    assert_eq!(shell.shell.window(), size, "最小化时的尺寸不进工作区骨架");
    assert_eq!(shell.home_shell.window(), size, "也不进首页骨架");
    shell.window_minimized = false;
    for (w, h) in [(0., 600.), (800., -1.), (f32::NAN, 600.)] {
        send(&mut shell, Msg::HomeShell(ShellMsg::Resized { w, h }));
        assert_eq!(shell.shell.window(), size);
        assert_eq!(shell.home_shell.window(), size);
    }
    send(
        &mut shell,
        Msg::HomeShell(ShellMsg::Resized { w: 1000., h: 700. }),
    );
    assert_eq!(shell.shell.window(), (1000., 700.));
    assert_eq!(shell.home_shell.window(), (1000., 700.));
}

#[tokio::test]
async fn returning_from_home_activates_the_panels_of_a_project_that_became_current_meanwhile() {
    use crate::adapters::browser_scope::BrowserScope;
    let mut shell = fresh("home-return-activates");
    shell
        .browser
        .attach_handle(tokio::runtime::Handle::current());
    shell.projects.seed_for_test(info(1));
    shell.projects.seed_for_test(info(2));
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(2)),
    );
    let _ = shell::update(&mut shell.shell, ShellMsg::ShowPanel(shell::browser_id()));
    send(&mut shell, Msg::GoHome);
    // 在首页上关掉当前页签:当前项目变成 1,但面板都不可见,没有任何切入动作。
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Close(2)),
    );
    assert_eq!(shell.projects.current_project_id(), Some(1));
    assert!(shell.browser.state(BrowserScope::Project(1)).is_none());
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::Activate(1)),
    );
    assert_eq!(shell.page, Page::Workspace);
    assert!(shell.panel_visible(&shell::browser_id()));
    assert!(
        shell.browser.state(BrowserScope::Project(1)).is_some(),
        "回到工作区时可见的浏览器面板要为项目 1 做切入动作"
    );
}

#[test]
fn the_workspace_hover_animation_settles_while_home_is_showing() {
    let mut shell = fresh("home-tick-settles");
    send(
        &mut shell,
        Msg::Shell(ShellMsg::Hover {
            panel: shell::browser_id(),
            hovered: true,
        }),
    );
    assert!(shell.shell.animating());
    send(&mut shell, Msg::GoHome);
    for _ in 0..12 {
        send(&mut shell, Msg::HomeShell(ShellMsg::Tick));
    }
    assert!(
        !shell.shell.animating(),
        "首页下的 Tick 也要推进工作区骨架,否则订阅一直转"
    );
}

#[test]
fn clicking_home_while_already_on_home_keeps_the_search_and_pages() {
    let mut shell = fresh("home-reclick");
    send(&mut shell, Msg::GoHome);
    send(&mut shell, Msg::Home(HomeMsg::SearchInput("x".into())));
    send(&mut shell, Msg::Home(HomeMsg::SearchSubmit));
    send(&mut shell, Msg::Home(HomeMsg::MoreProjects));
    let generation = shell.home.recents_generation;
    send(&mut shell, Msg::GoHome);
    assert_eq!(shell.home.pages, 2);
    assert_eq!(shell.home.search, "x");
    assert_eq!(shell.home.recents_generation, generation, "不重新加载最近");
}

#[test]
fn the_home_left_column_is_as_wide_as_dozers_fixed_sidebar() {
    let mut shell = fresh("home-left-width");
    send(
        &mut shell,
        Msg::Shell(ShellMsg::Resized { w: 1600., h: 900. }),
    );
    send(&mut shell, Msg::GoHome);
    let metrics = home_metrics();
    assert_eq!(
        shell.home_shell.effective_left_width(&metrics),
        byteui::theme::geometry::h0_sidebar_width(),
        "和 Dozer 的 h0_sidebar_width 一致,不是工作区的 320 下限"
    );
    // 工作区那份度量不受影响。
    assert!(metrics_from_theme().min_zone_width > metrics.min_zone_width);
}

#[test]
fn the_home_tab_is_built_in_every_state_with_the_project_tab_height() {
    // 两种页签共用同一份高度,顶边才对得齐;三种状态都能建出来。
    assert!(crate::projects::tab_view::tab_height() > 0.0);
    for (active, hovered) in [(false, false), (false, true), (true, false)] {
        let _ = crate::product::routing::home_tab(active, hovered);
    }
}

/// 拖动 / 缩放窗口时网页位置由原生层自己重算;首页用的是另一套栏宽下限,不能算错。
#[test]
fn a_live_window_resize_keeps_the_home_webview_where_iced_draws_the_panel() {
    let mut shell = fresh("home-browser-live-resize");
    send(&mut shell, Msg::GoHome);
    send(
        &mut shell,
        Msg::HomeShell(ShellMsg::Resized { w: 1400., h: 900. }),
    );
    let inputs = shell.browser_native_inputs();
    let (frame, live) = shell.browser.frame_and_live_rects(&inputs, 1400., 900.);
    assert!(frame.width > 1., "首页浏览器应该有可用矩形");
    assert_eq!(live, Some(frame));
}

/// 把一个任务产出的消息收齐(不含窗口动作)。
async fn outputs(task: iced::Task<Msg>) -> Vec<Msg> {
    use iced::futures::StreamExt;
    let mut out = Vec::new();
    if let Some(mut stream) = iced_runtime::task::into_stream(task) {
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(m) = action {
                out.push(m);
            }
        }
    }
    out
}

fn new_project(m: crate::projects::create::Message) -> Msg {
    Msg::Projects(crate::projects::Message::Create(m))
}

fn open_create_dialog(tag: &str) -> ProductShell {
    let mut shell = fresh(tag);
    shell.window = Some(window::Id::unique());
    send(&mut shell, Msg::GoHome);
    send(
        &mut shell,
        Msg::Projects(crate::projects::Message::NewProject),
    );
    shell
}

#[cfg(target_os = "macos")]
#[test]
fn the_new_project_dialog_is_a_modal_window_that_cancel_closes() {
    use crate::projects::create::Message as Create;
    let mut shell = open_create_dialog("create-open-cancel");
    assert!(shell.projects.create_form().is_some());
    assert_eq!(
        shell.desired_modal(),
        Some(super::super::modal_window::ModalKind::ProjectCreate)
    );
    assert!(matches!(
        shell.dismiss_message(),
        Some(Msg::Projects(crate::projects::Message::Create(
            Create::Cancel
        )))
    ));
    send(&mut shell, new_project(Create::Cancel));
    assert!(shell.projects.create_form().is_none());
    assert_eq!(shell.desired_modal(), None);
    assert_eq!(shell.page, Page::Home, "取消不离开首页");
}

#[test]
fn a_rejected_form_stays_open_and_a_running_create_ignores_cancel() {
    use crate::projects::create::Message as Create;
    let dir = test_temp_dir("create-busy-root");
    let mut shell = open_create_dialog("create-busy");
    send(&mut shell, new_project(Create::Submit));
    let form = shell.projects.create_form().expect("对话框还在");
    assert!(form.error.is_some());
    assert!(!form.busy);
    send(
        &mut shell,
        new_project(Create::RootDirPicked(Some(dir.clone()))),
    );
    // `send` 丢掉任务:停在"创建中"。
    send(&mut shell, new_project(Create::Submit));
    assert!(shell.projects.create_form().expect("对话框").busy);
    send(&mut shell, new_project(Create::Cancel));
    assert!(shell.projects.create_form().is_some(), "创建中不能关");
}

#[tokio::test]
async fn creating_a_project_closes_the_dialog_opens_its_tab_and_leaves_home() {
    use crate::projects::create::Message as Create;
    let dir = test_temp_dir("create-ok-root");
    let mut shell = open_create_dialog("create-ok");
    send(
        &mut shell,
        new_project(Create::RootDirPicked(Some(dir.clone()))),
    );
    send(&mut shell, new_project(Create::NameChanged("novel".into())));
    let mut queue = outputs(Product::update(
        &mut shell,
        HostMessage::Product(new_project(Create::Submit)),
    ))
    .await;
    // Done → Opened:各走一轮,其余(刷新列表等)不追。
    for _ in 0..2 {
        let mut next = Vec::new();
        for m in queue {
            if matches!(
                m,
                Msg::Projects(
                    crate::projects::Message::Create(_) | crate::projects::Message::Opened(_)
                )
            ) {
                next.extend(outputs(Product::update(&mut shell, HostMessage::Product(m))).await);
            }
        }
        queue = next;
    }
    assert!(shell.projects.create_form().is_none());
    assert_eq!(shell.page, Page::Workspace);
    assert_eq!(
        shell.projects.current_project().map(|p| p.name.as_str()),
        Some("novel")
    );
    assert!(dir.join("novel/README.md").is_file());
}

#[test]
fn a_failed_create_keeps_the_dialog_and_shows_the_reason() {
    use crate::projects::create::Message as Create;
    let mut shell = open_create_dialog("create-failed");
    send(
        &mut shell,
        new_project(Create::Done(Err("创建目录失败: 只读".into()))),
    );
    let form = shell.projects.create_form().expect("对话框还在");
    assert_eq!(form.error.as_deref(), Some("创建目录失败: 只读"));
    assert!(!form.busy);
}
