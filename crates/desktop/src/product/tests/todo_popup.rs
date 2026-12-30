// 任务详情弹窗的产品层测试(与 Dozer 弹窗行为对齐):弹窗是独立模态窗口、
// 优先级低于确认框;Esc 分层关闭;点遮罩不关弹窗、草稿不丢。
use crate::adapters::todo::tests::{detail_panel, show_detail_file, todo_item};

use super::super::modal_window::ModalKind;

fn host(shell: &mut ProductShell, msg: Msg) -> Task<Msg> {
    update_host(shell, HostMessage::Product(msg))
}

/// 项目 7、详情弹窗已打开的产品壳;对账一次后弹窗窗口应已被想要。
fn todo_shell(tag: &str) -> (ProductShell, tokio::runtime::Runtime) {
    let (panel, rt) = detail_panel(vec![todo_item(1, 7, "第一条任务")]);
    let mut shell = fresh(tag);
    shell.projects.seed_for_test(info(7));
    shell.todo = panel;
    shell.agent.attach_handle(rt.handle().clone());
    shell.agent.shell.status = crate::adapters::agent::Status::Ready;
    shell.window = Some(window::Id::unique());
    let _ = host(&mut shell, Msg::Shell(ShellMsg::Noop));
    assert_eq!(
        shell.desired_modal(),
        Some(ModalKind::TodoDetail(7)),
        "夹具:详情弹窗该想要一个窗口"
    );
    (shell, rt)
}

/// 详情弹窗优先级最低:确认框(以关闭 Agent 会话为例)弹出来时盖在它上面,
/// 取消确认框后详情弹窗回到台前。
#[test]
fn the_task_popup_yields_to_confirm_dialogs() {
    let (mut shell, rt) = todo_shell("todo-popup-yields");
    let _ = host(
        &mut shell,
        Msg::Shell(ShellMsg::PanelPress {
            panel: shell::agent_id(),
        }),
    );
    let _ = host(
        &mut shell,
        Msg::Shell(ShellMsg::RailDragMove {
            side: Side::Left,
            index: 0,
        }),
    );
    let _ = host(&mut shell, Msg::Shell(ShellMsg::PointerReleased));
    let mut state = dozer_panel_agent::state::AgentPanelState::new();
    {
        let _guard = rt.enter();
        crate::adapters::agent::tests::insert_tab(
            &mut state,
            "running",
            dozer_model::AgentKind::Claude,
        );
    }
    state.tabs[0].agent_state = dozer_model::AgentState::Running;
    shell.agent.states.insert(7, state);
    let _ = host(
        &mut shell,
        Msg::Agent(7, dozer_panel_agent::update::Message::CloseTab(0)),
    );
    assert_eq!(
        shell.desired_modal(),
        Some(ModalKind::AgentClose(7)),
        "确认框盖过详情弹窗"
    );
    let _ = host(
        &mut shell,
        Msg::Agent(7, dozer_panel_agent::update::Message::CloseCancel),
    );
    assert_eq!(
        shell.desired_modal(),
        Some(ModalKind::TodoDetail(7)),
        "确认框取消后详情弹窗回来"
    );
}

/// Esc 分层:先取消删除确认,再关文件视图,最后才关弹窗(与 Dozer 一致)。
#[test]
fn escape_closes_the_delete_confirm_then_the_file_view_then_the_popup() {
    let (mut shell, _rt) = todo_shell("todo-popup-escape");
    show_detail_file(
        &mut shell.todo,
        7,
        dozer_panel_todo::DetailFileView {
            abs_path: "/tmp/digger-todo-popup/x.md".into(),
            rel_path: "x.md".into(),
            line: Some(3),
            text: Some("正文".into()),
            notice: None,
            kind: "markdown",
        },
    );
    let _ = host(
        &mut shell,
        Msg::Todo(dozer_panel_todo::Message::DetailDeleteRequest),
    );
    assert!(
        matches!(
            shell.dismiss_message(),
            Some(Msg::Todo(dozer_panel_todo::Message::DetailDeleteCancel))
        ),
        "第一层 Esc 该取消删除确认"
    );
    let first = shell.dismiss_message().unwrap();
    let _ = host(&mut shell, first);
    assert!(
        matches!(
            shell.dismiss_message(),
            Some(Msg::Todo(dozer_panel_todo::Message::DetailCloseFile))
        ),
        "第二层 Esc 该关文件视图"
    );
    let second = shell.dismiss_message().unwrap();
    let _ = host(&mut shell, second);
    assert!(
        matches!(
            shell.dismiss_message(),
            Some(Msg::Todo(dozer_panel_todo::Message::DetailClose))
        ),
        "第三层 Esc 该关弹窗"
    );
    let third = shell.dismiss_message().unwrap();
    let _ = host(&mut shell, third);
    assert_eq!(shell.desired_modal(), None, "弹窗关掉后不再想要窗口");
}

/// 点遮罩不关弹窗(Dozer 的遮罩没有 on_press):有草稿时草稿不丢。
#[test]
fn clicking_the_backdrop_keeps_a_draft() {
    let (mut shell, _rt) = todo_shell("todo-popup-backdrop");
    let _ = host(
        &mut shell,
        Msg::Todo(dozer_panel_todo::Message::DetailReplyInput(
            "写了一半的回复".into(),
        )),
    );
    let backdrop = shell.todo_detail_backdrop_msg();
    let _ = host(&mut shell, backdrop);
    assert_eq!(
        shell.desired_modal(),
        Some(ModalKind::TodoDetail(7)),
        "点遮罩不关弹窗"
    );
    assert_eq!(
        shell.todo.state(7).map(|s| s.detail_reply_draft().to_owned()),
        Some("写了一半的回复".to_owned()),
        "草稿还在"
    );
}
