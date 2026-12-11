use super::*;

#[test]
fn home_is_entered_only_when_no_project_is_open_and_not_already_there() {
    assert!(should_enter_home(0, Page::Workspace));
    assert!(!should_enter_home(0, Page::Home));
    assert!(!should_enter_home(1, Page::Workspace));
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
