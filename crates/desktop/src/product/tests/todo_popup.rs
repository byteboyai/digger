// 任务详情弹窗的产品层测试(与 Dozer 弹窗行为对齐):弹窗是独立模态窗口、
// 优先级低于确认框;Esc 分层关闭;点遮罩不关弹窗、草稿不丢;计划日期日历
// 开在弹窗之上,Esc 先关日历,弹窗关了日历跟着关。
use crate::adapters::agent::tests::{make_panel, session, FakeSessions};
use crate::adapters::todo::tests::{
    detail_panel_with_fake, drain, show_detail_file, todo_item, FakeTodo,
};

use super::super::modal_window::ModalKind;

fn host(shell: &mut ProductShell, msg: Msg) -> Task<Msg> {
    update_host(shell, HostMessage::Product(msg))
}

/// 项目 7、详情弹窗已打开的产品壳;对账一次后弹窗窗口应已被想要。
/// 服务替身一起交出来,供断言落库调用。
fn todo_shell(
    tag: &str,
) -> (
    ProductShell,
    tokio::runtime::Runtime,
    std::sync::Arc<FakeTodo>,
) {
    let (panel, rt, fake) = detail_panel_with_fake(vec![todo_item(1, 7, "第一条任务")]);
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
    (shell, rt, fake)
}

/// 点弹窗里的日期按钮:产品要一个盖在弹窗上的日历窗口。
fn open_calendar(shell: &mut ProductShell) {
    let _ = host(
        shell,
        Msg::Todo(dozer_panel_todo::Message::DetailMenuToggle(
            dozer_panel_todo::DetailMenu::Calendar,
        )),
    );
    assert!(shell.calendar_wanted(), "夹具:点日期按钮后日历该被想要");
}

/// 详情弹窗优先级最低:确认框(以关闭 Agent 会话为例)弹出来时盖在它上面,
/// 取消确认框后详情弹窗回到台前。
#[test]
fn the_task_popup_yields_to_confirm_dialogs() {
    let (mut shell, rt, _fake) = todo_shell("todo-popup-yields");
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
    let (mut shell, _rt, _fake) = todo_shell("todo-popup-escape");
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
    let (mut shell, _rt, _fake) = todo_shell("todo-popup-backdrop");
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

/// 选日期:日历关闭,`DetailSetDate` 以 `set_todo_plan_date` 落到服务。
#[test]
fn picking_a_date_sets_the_plan_date_and_closes_the_calendar() {
    use crate::adapters::todo_date_picker::CalMsg;
    let (mut shell, rt, fake) = todo_shell("todo-calendar-pick");
    open_calendar(&mut shell);
    let _ = host(
        &mut shell,
        Msg::TodoCalendar(CalMsg::Pick("2026-12-25".into())),
    );
    assert!(!shell.calendar_wanted(), "选完日期日历该关闭");
    drain(&mut shell.todo, &rt);
    assert!(
        fake.mutation_recorded("plan:1:Some(\"2026-12-25\")"),
        "DetailSetDate 该以 set_todo_plan_date 落到服务"
    );
    assert_eq!(
        shell.desired_modal(),
        Some(ModalKind::TodoDetail(7)),
        "选日期不动弹窗"
    );
}

/// Esc 先关日历,弹窗不动(与 Dozer `handle_key_input` 一致)。
#[test]
fn escape_closes_the_calendar_before_the_popup() {
    let (mut shell, _rt, _fake) = todo_shell("todo-calendar-escape");
    open_calendar(&mut shell);
    let cal_id = shell
        .calendar
        .slot
        .id()
        .expect("夹具:对账后日历窗口该已开槽");
    let _ = host(&mut shell, Msg::SettingsEscape(cal_id));
    assert!(!shell.calendar_wanted(), "Esc 先关日历");
    assert_eq!(
        shell.desired_modal(),
        Some(ModalKind::TodoDetail(7)),
        "日历关了弹窗不动"
    );
}

/// 弹窗关闭时日历一起关,不留孤儿窗口。
#[test]
fn closing_the_popup_closes_the_calendar() {
    let (mut shell, _rt, _fake) = todo_shell("todo-calendar-cascade");
    open_calendar(&mut shell);
    let _ = host(&mut shell, Msg::Todo(dozer_panel_todo::Message::DetailClose));
    assert!(!shell.calendar_wanted(), "弹窗关了日历要一起关");
    assert_eq!(shell.desired_modal(), None, "弹窗本身也关掉");
}

/// 驱动产品任务到完成,并把它发出的消息喂回产品(会话恢复等异步链路),
/// 然后给终端写入任务留出落地时间。
fn pump(shell: &mut ProductShell, rt: &tokio::runtime::Runtime, task: Task<Msg>) {
    use iced::futures::StreamExt;
    let mut queue = vec![task];
    while let Some(task) = queue.pop() {
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        let outputs = rt.block_on(async {
            let mut out = Vec::new();
            while let Ok(Some(action)) =
                tokio::time::timeout(std::time::Duration::from_millis(200), stream.next()).await
            {
                if let iced_runtime::Action::Output(message) = action {
                    out.push(message);
                }
            }
            out
        });
        for message in outputs {
            queue.push(host(shell, message));
        }
    }
    rt.block_on(async { tokio::time::sleep(std::time::Duration::from_millis(100)).await });
}

fn reference_was_written(fake: &FakeSessions) -> bool {
    fake.written()
        .iter()
        .any(|data| String::from_utf8_lossy(data).contains("#1"))
}

/// 右栏停在会话面板时从弹窗「发送给 Agent」:先把 Agent 面板显示出来,
/// 任务引用要进终端,不能关了弹窗就丢掉。
#[test]
fn sending_from_the_popup_shows_a_hidden_agent_panel_and_pastes() {
    let (mut shell, rt, _fake) = todo_shell("todo-popup-send-hidden");
    let sessions = FakeSessions::default();
    shell.agent = make_panel(&sessions);
    shell.agent.attach_handle(rt.handle().clone());
    let mut state = dozer_panel_agent::state::AgentPanelState::new();
    {
        let _guard = rt.enter();
        crate::adapters::agent::tests::insert_tab(
            &mut state,
            "running",
            dozer_model::AgentKind::Claude,
        );
    }
    shell.agent.states.insert(7, state);
    let _ = host(
        &mut shell,
        Msg::Shell(ShellMsg::ShowPanel(shell::conversations_id())),
    );
    assert!(!shell.panel_visible(&shell::agent_id()), "夹具:Agent 面板被盖住");

    let task = host(
        &mut shell,
        Msg::Todo(dozer_panel_todo::Message::DetailSendToAgent(1)),
    );
    pump(&mut shell, &rt, task);

    assert!(!shell.todo.detail_open(), "弹窗关闭");
    assert!(shell.panel_visible(&shell::agent_id()), "Agent 面板显示出来");
    assert!(reference_was_written(&sessions), "任务引用写进了终端");
}

/// Agent 面板从没启动过:显示它会触发会话恢复,引用在终端就绪后补粘。
#[test]
fn sending_from_the_popup_to_a_never_started_agent_pastes_once_ready() {
    let (mut shell, rt, _fake) = todo_shell("todo-popup-send-cold");
    let sessions = FakeSessions::default();
    sessions.push_session(session("s1", 7, true));
    shell.agent = make_panel(&sessions);
    shell.agent.attach_handle(rt.handle().clone());
    let _ = host(
        &mut shell,
        Msg::Shell(ShellMsg::ShowPanel(shell::conversations_id())),
    );

    let task = host(
        &mut shell,
        Msg::Todo(dozer_panel_todo::Message::DetailSendToAgent(1)),
    );
    pump(&mut shell, &rt, task);

    assert!(shell.panel_visible(&shell::agent_id()), "Agent 面板显示出来");
    assert!(reference_was_written(&sessions), "就绪后补粘任务引用");
}

/// 会话详情网页里点「相关任务」:待办面板从没载入过,也要打开弹窗,分类一并载入。
#[test]
fn clicking_a_related_task_in_a_conversation_opens_the_popup() {
    use crate::adapters::conversations::tests as conv;
    let (mut shell, rt, _fake) = todo_shell("todo-popup-related");
    let _ = host(
        &mut shell,
        Msg::Todo(dozer_panel_todo::Message::DetailClose),
    );
    // 换一个没载入过任何任务与分类的待办面板。
    let todos = std::sync::Arc::new(FakeTodo::new());
    todos.seed(7, vec![todo_item(5, 7, "修一下登录")]);
    shell.todo = crate::adapters::todo::tests::unloaded_panel(todos.clone(), &rt, 7);
    let _ = host(
        &mut shell,
        Msg::Shell(ShellMsg::ShowPanel(shell::conversations_id())),
    );
    shell.conversations = conv::detail_with_related_task(&rt, &info(7));
    conv::sync_review(&mut shell.conversations, Some(7));
    conv::load_native(&mut shell.conversations, &info(7));
    let (generation, nonce, page_url) = shell
        .conversations
        .native
        .document_identity()
        .expect("夹具:详情网页已建");

    let _ = host(
        &mut shell,
        Msg::ReviewNative(crate::adapters::review_native::Event::Request {
            generation,
            nonce,
            page_url,
            request: dozer_panel_conversations::assets::ReviewTraceEvent::OpenTodo { todo_id: 5 },
        }),
    );
    for _ in 0..3 {
        drain(&mut shell.todo, &rt);
    }

    assert!(shell.todo.detail_open(), "任务列表到位后弹窗打开");
    assert_eq!(
        shell.todo.current_state().unwrap().detail_open_id(),
        Some(5)
    );
    assert!(todos.category_calls() > 0, "分类菜单要用,一并载入");
}
