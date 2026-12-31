//! 模态对话框的独立窗口(与 Dozer 一致):确认框、移动 / 重命名、新建群聊不再画在主窗口里,而是各自开一个
//! 透明、无标题栏、盖满父窗口客户区的**原生子窗口**,里面画半透明遮罩和居中卡片。
//!
//! 原因:wry 网页是原生子视图,永远在 iced 绘制之上。画在主窗口里的弹窗要靠"把所有网页停放"才不被盖住,
//! 页面会消失;独立子窗口天然在网页之上,页面不用动。机制与设置窗口相同(`bytehost_desktop::dialog`
//! 的父子绑定 + `settings::presentation` 的"先隐藏、对齐、等第一帧再显示"),弹窗本身很轻,生命周期只有一个小状态机。
//!
//! 右键菜单、Agent 选择器下拉等不是模态对话框,保持在界面内并显式停放网页(Dozer 同样如此)。

use super::*;

/// 现在应该开着哪一种弹窗。带项目 id 的,卡片内容和关闭消息要用它。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ModalKind {
    FilesDelete,
    FilesMove,
    AgentClose(i64),
    GroupCreate(i64),
    ProjectCreate,
    /// 任务详情弹窗。优先级最低:确认框和创建表单都盖在它上面。
    TodoDetail(i64),
}

/// 弹窗窗口的槽位:同一时刻最多一个窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Slot {
    #[default]
    None,
    /// 已发出创建,窗口句柄已占位(视图可能先于 `Created` 被要求)。
    Opening(window::Id),
    /// 已对齐并挂到父窗口,仍隐藏,等第一帧。
    Bound(window::Id),
    /// 已显示。
    Shown(window::Id),
    /// 已发出关闭,等 iced 的 `Closed` 事件确认真的销毁了。
    Closing(window::Id),
}

impl Slot {
    pub(super) fn id(self) -> Option<window::Id> {
        match self {
            Slot::None => None,
            Slot::Opening(id) | Slot::Bound(id) | Slot::Shown(id) | Slot::Closing(id) => Some(id),
        }
    }
}

/// 这一轮要做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plan {
    Nothing,
    Open,
    Close(window::Id),
}

/// 期望与槽位对账。关闭中的窗口先等它真的销毁(`Closed`),之后再对账一次,所以关了又开不会叠两个窗口。
pub(super) fn plan(desired: Option<ModalKind>, slot: Slot) -> Plan {
    match (desired.is_some(), slot) {
        (true, Slot::None) => Plan::Open,
        (false, Slot::Opening(id) | Slot::Bound(id) | Slot::Shown(id)) => Plan::Close(id),
        _ => Plan::Nothing,
    }
}

/// 弹窗窗口的产品状态。
#[derive(Debug, Default)]
pub(super) struct ModalWindow {
    pub(super) slot: Slot,
    /// 第一帧探针只发一次,可能比"绑定完成"先到;先到的记在这里,绑定成功后再显示。
    pub(super) first_frame_early: bool,
}

/// 计划日期日历窗口的产品状态:`state` 为 Some 表示"想要开着日历",
/// 窗口存在与否由 `sync_calendar_window` 对账(机制同 `ModalWindow`)。
#[derive(Debug, Default)]
pub(super) struct CalendarWindow {
    pub(super) slot: Slot,
    pub(super) state: Option<crate::adapters::todo_date_picker::CalendarState>,
    /// 同 `ModalWindow::first_frame_early`。
    pub(super) first_frame_early: bool,
}

/// 这个平台能不能用独立弹窗窗口(目前只有 macOS);不能就退回画在主窗口里的旧办法。
pub(super) fn enabled() -> bool {
    bytehost_desktop::dialog::supported()
}

/// 弹窗窗口:不可见占位、透明、无标题栏;frame 由父窗口决定(同设置窗)。
fn window_settings() -> window::Settings {
    window::Settings {
        visible: false,
        size: Size::new(800.0, 600.0),
        min_size: Some(Size::new(1.0, 1.0)),
        resizable: false,
        minimizable: false,
        closeable: false,
        decorations: false,
        transparent: true,
        exit_on_close_request: false,
        position: window::Position::Centered,
        ..Default::default()
    }
}

/// 弹窗窗口第一次按父窗口尺寸重绘时发一个消息,之后才显示(避免占位帧 / 未就绪的 GPU 面一闪)。
pub(super) struct FirstFrame {
    pub(super) id: window::Id,
    pub(super) expected: Size,
    /// true 时发日历窗口的第一帧消息(默认发弹窗窗口的)。
    pub(super) calendar: bool,
}

impl iced_widget::canvas::Program<Msg> for FirstFrame {
    type State = bool;

    fn update(
        &self,
        sent: &mut bool,
        event: &iced_core::Event,
        bounds: iced::Rectangle,
        _: iced::mouse::Cursor,
    ) -> Option<iced_widget::canvas::Action<Msg>> {
        if !*sent
            && matches!(
                event,
                iced_core::Event::Window(window::Event::RedrawRequested(_))
            )
            && (bounds.width - self.expected.width).abs() <= 0.5
            && (bounds.height - self.expected.height).abs() <= 0.5
        {
            *sent = true;
            Some(iced_widget::canvas::Action::publish(if self.calendar {
                Msg::CalendarFirstFrame(self.id)
            } else {
                Msg::ModalFirstFrame(self.id)
            }))
        } else {
            None
        }
    }

    fn draw(
        &self,
        _: &bool,
        _: &iced::Renderer,
        _: &iced::Theme,
        _: iced::Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<iced_widget::canvas::Geometry> {
        vec![]
    }
}

impl ProductShell {
    /// 现在应该开着哪种弹窗(同时只有一个;确认框优先,再群聊,再文件)。
    pub(super) fn desired_modal(&self) -> Option<ModalKind> {
        if !enabled() || self.closing || self.window.is_none() {
            return None;
        }
        // 用户从首页或"＋"主动打开的,与当前面板无关。
        if self.projects.create_form().is_some() {
            return Some(ModalKind::ProjectCreate);
        }
        let pid = self.projects.current_project_id();
        if self.panel_visible(&shell::agent_id())
            && let Some(pid) = pid
            && self.agent.confirm_is_open(Some(pid))
            && self.agent_close_confirm_card().is_some()
        {
            return Some(ModalKind::AgentClose(pid));
        }
        if let Some(pid) = pid
            && self
                .group_chat
                .state(pid)
                .is_some_and(|s| s.new_group_dialog_open())
        {
            return Some(ModalKind::GroupCreate(pid));
        }
        if self.panel_visible(&shell::files_id()) {
            if self.files.delete_confirm().is_some() {
                return Some(ModalKind::FilesDelete);
            }
            if self.files.move_card().is_some() {
                return Some(ModalKind::FilesMove);
            }
        }
        // 任务详情弹窗:与 Dozer 一样属于整个工作区,不看面板可见性(会话面板里也能打开它)。
        if self.todo.detail_open()
            && let Some(pid) = self.todo.current_project()
        {
            return Some(ModalKind::TodoDetail(pid));
        }
        None
    }

    /// 关页签确认卡片(库的 `close_confirm_spec`,只有 Running / AwaitingInput 才产生)。
    fn agent_close_confirm_card(&self) -> Option<Element<'_, Msg>> {
        let pid = self.projects.current_project_id()?;
        let state = self.agent.states.get(&pid)?;
        dozer_panel_agent::picker::close_confirm_spec(state, "en", |m| Msg::Agent(pid, m))
            .map(byteui::feedback::dialog::confirm)
    }

    /// 文件删除确认卡片(库的 spec 换成产品消息)。
    pub(super) fn files_delete_card(&self) -> Option<Element<'_, Msg>> {
        self.files.delete_confirm().map(|spec| {
            byteui::feedback::dialog::confirm(byteui::feedback::dialog::ConfirmDialog {
                icon: spec.icon,
                title: spec.title,
                description: spec.description,
                cancel_label: spec.cancel_label,
                cancel_msg: Msg::Files(spec.cancel_msg),
                confirm_label: spec.confirm_label,
                confirm_msg: Msg::Files(spec.confirm_msg),
                close_msg: None,
                confirm_color: spec.confirm_color,
                content_spacing: spec.content_spacing,
            })
        })
    }

    /// "新建项目"卡片;弹窗窗口和窗内覆盖层共用。
    pub(super) fn project_create_card(&self) -> Option<Element<'_, Msg>> {
        self.projects.create_form().map(|form| {
            crate::projects::create::card(form)
                .map(|m| Msg::Projects(crate::projects::Message::Create(m)))
        })
    }

    /// 任务详情弹窗的卡片尺寸。数值照抄 Dozer `overlay_window/popup_size.rs` 的
    /// `tall_card_size(.., PopupWidth::Medium)`:宽 = 窗口宽一半;高 = 窗口高的 75%,
    /// 但不低于 280(窗口本身更矮时取窗口高)。
    pub(super) fn todo_detail_card_size(&self) -> (f32, f32) {
        let (w, h) = self.shell.window();
        (w * 0.5, (h * 0.75).max(280.0f32.min(h)))
    }

    /// 点遮罩派发的消息:Dozer 的弹窗遮罩没有 on_press(点了不关,避免误点丢掉
    /// 未发出的回复 / 未保存的编辑),这里对齐同一行为。
    pub(super) fn todo_detail_backdrop_msg(&self) -> Msg {
        Msg::Shell(ShellMsg::Noop)
    }

    /// 任务详情弹窗窗口里画的内容:整面遮罩 + 居中的固定尺寸卡片
    /// (结构照 bytehost `overlay_gpu::backdrop_card`)。正文区由 wry 子视图绘制,
    /// 矩形每轮对账时由 `sync_todo_detail_native` 算好推给它。
    fn todo_detail_card_view(&self, pid: i64) -> Option<Element<'_, Msg>> {
        let state = self.todo.state(pid)?;
        // 状态徽标的推导与 Dozer `todo_detail_overlay::detail_state` 一致:
        // "已派发"要会话还活着才算进行中。
        let display = state
            .detail_open_idx()
            .and_then(|i| state.items().get(i))
            .map(|item| {
                let alive = item
                    .dispatch_session_id
                    .as_deref()
                    .is_some_and(|sid| self.agent.session_alive(pid, sid));
                dozer_panel_todo::todo_display_state(item, alive)
            })
            .unwrap_or(dozer_panel_todo::TodoState::Pending);
        let card = dozer_panel_todo::view::todo_detail_card(
            state,
            crate::settings::language::code(),
            display,
        )
        .map(Msg::Todo);
        let (card_w, card_h) = self.todo_detail_card_size();
        let scrim: Element<'_, Msg> = iced_widget::mouse_area(
            container(iced_widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(|_t: &iced_widget::Theme| container::Style {
                    background: Some(
                        iced_widget::core::Color {
                            a: 0.35,
                            ..iced_widget::core::Color::BLACK
                        }
                        .into(),
                    ),
                    ..container::Style::default()
                }),
        )
        .on_press(self.todo_detail_backdrop_msg())
        .into();
        let centered: Element<'_, Msg> = container(
            container(card)
                .width(Length::Fixed(card_w))
                .height(Length::Fixed(card_h)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced_widget::core::alignment::Horizontal::Center)
        .align_y(iced_widget::core::alignment::Vertical::Center)
        .into();
        Some(iced_widget::stack![scrim, centered].into())
    }

    /// 弹窗窗口里画的内容:半透明遮罩 + 居中、宽度受限的卡片(与 Dozer 的独立弹窗同比例)。
    pub(super) fn modal_window_view(&self, id: window::Id) -> Element<'_, Msg> {
        let (width, height) = self.shell.window();
        let card = match self.desired_modal() {
            Some(ModalKind::FilesDelete) => self
                .files_delete_card()
                .map(|card| centered_modal(card, Msg::FilesMenuDismiss, width)),
            Some(ModalKind::FilesMove) => self
                .files
                .move_card()
                .map(|card| centered_modal(card, Msg::FilesMenuDismiss, width)),
            Some(ModalKind::AgentClose(pid)) => self.agent_close_confirm_card().map(|card| {
                centered_modal(
                    card,
                    Msg::Agent(pid, dozer_panel_agent::update::Message::CloseCancel),
                    width,
                )
            }),
            // 创建类表单:点遮罩不关闭(误点会丢掉已填的主题和已选 agent),只 Esc / 取消 / 创建。
            Some(ModalKind::GroupCreate(pid)) => self
                .group_chat
                .group_create_card(self.projects.current_project())
                .map(|card| {
                    let _ = pid;
                    centered_modal(card, Msg::Shell(ShellMsg::Noop), width)
                }),
            Some(ModalKind::ProjectCreate) => self
                .project_create_card()
                .map(|card| centered_modal(card, Msg::Shell(ShellMsg::Noop), width)),
            Some(ModalKind::TodoDetail(pid)) => self.todo_detail_card_view(pid),
            None => None,
        };
        let content: Element<'_, Msg> = card.unwrap_or_else(|| {
            iced::widget::Space::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        });
        // 只有还没显示出来的时候才需要第一帧探针。
        match self.modal.slot {
            Slot::Opening(slot_id) | Slot::Bound(slot_id) if slot_id == id => iced::widget::stack![
                content,
                iced_widget::canvas::Canvas::new(FirstFrame {
                    id,
                    expected: Size::new(width, height),
                    calendar: false,
                })
                .width(Length::Fill)
                .height(Length::Fill)
            ]
            .into(),
            _ => content,
        }
    }

    /// 这个窗口是不是弹窗窗口。
    pub(super) fn is_modal_window(&self, id: window::Id) -> bool {
        self.modal.slot.id() == Some(id)
    }

    /// 每条消息之后对账:期望有弹窗而没有窗口就开,期望没有而有窗口就关。
    pub(super) fn sync_modal_window(&mut self) -> Task<Msg> {
        let window = match plan(self.desired_modal(), self.modal.slot) {
            Plan::Nothing => Task::none(),
            Plan::Open => {
                let (id, open) = window::open(window_settings());
                // 视图可能先于 `Created` 被要求:先占位,它的第一份界面只能是弹窗。
                self.modal.slot = Slot::Opening(id);
                self.modal.first_frame_early = false;
                open.map(move |_| Msg::ModalCreated(id))
            }
            Plan::Close(id) => {
                self.modal.slot = Slot::Closing(id);
                window::close(id)
            }
        };
        Task::batch([
            window,
            self.sync_todo_detail_native(),
            self.sync_calendar_window(),
        ])
    }

    /// 任务详情弹窗的正文 webview 跟着弹窗窗口对账:窗口真的建好且当前种类是详情弹窗
    /// 才显示;种类切走(被确认框盖住)或窗口关闭时拆除。矩形与负载的算法与 Dozer
    /// `todo_detail_overlay::sync_web` 相同:`detail_web::web_rect`(卡片坐标)加上
    /// 卡片在窗口内的居中偏移。
    fn sync_todo_detail_native(&mut self) -> Task<Msg> {
        // Opening:窗口还没建好,挂不了子视图;None:窗口已销毁(拆除由 Closing 那轮
        // 负责,那时 live 已经清掉)。live 只可能在 Bound/Shown/Closing 期间为 true。
        let attached = match self.modal.slot {
            Slot::Bound(id) | Slot::Shown(id) | Slot::Closing(id) => Some(id),
            Slot::Opening(_) | Slot::None => None,
        };
        let detail = match self.desired_modal() {
            Some(ModalKind::TodoDetail(pid)) => Some(pid),
            _ => None,
        };
        let Some((id, pid)) = attached.zip(detail) else {
            let Some(id) = self.modal.slot.id() else {
                return Task::none();
            };
            return self
                .todo
                .detail_native
                .sync(id, false, bytehost_core::LogicalRect::ZERO, None)
                .map(Msg::NativeTodoDetail);
        };
        let (width, height) = self.shell.window();
        let (card_w, card_h) = self.todo_detail_card_size();
        // 先算负载再 sync:`state` 借用了 `self.todo`,不能跨 `detail_native.sync` 持有。
        let Some((has_conversation, payload)) = self.todo.state(pid).map(|state| {
            let conversation = state
                .detail_open_idx()
                .and_then(|i| state.items().get(i))
                .is_some_and(|item| {
                    item.assigned_agent.is_some() || item.dispatch_session_id.is_some()
                });
            (
                conversation,
                dozer_panel_todo::detail_web::payload_json(
                    state,
                    crate::settings::language::code(),
                ),
            )
        }) else {
            return Task::none();
        };
        let offset = bytehost_desktop::centered_card_offset(
            wry::dpi::LogicalSize::new(width, height),
            wry::dpi::LogicalSize::new(card_w, card_h),
        );
        let (x, y, w, h) = dozer_panel_todo::detail_web::web_rect(card_w, card_h, has_conversation);
        let rect = bytehost_core::LogicalRect {
            x: f64::from(x + offset.x),
            y: f64::from(y + offset.y),
            width: f64::from(w),
            height: f64::from(h),
        };
        self.todo
            .detail_native
            .sync(id, true, rect, payload)
            .map(Msg::NativeTodoDetail)
    }

    // —— 计划日期日历窗口:挂在弹窗窗口上、盖满弹窗整面(子窗口天然压在网页之上)——

    /// 现在是否"想要开着"日历。
    pub(super) fn calendar_wanted(&self) -> bool {
        self.calendar.state.is_some()
    }

    /// 这个窗口是不是日历窗口。
    pub(super) fn is_calendar_window(&self, id: window::Id) -> bool {
        self.calendar.slot.id() == Some(id)
    }

    /// 点弹窗里的日期按钮:开着就关,没开就按当前任务的计划日期打开。
    /// 对应 Dozer `todo_detail_overlay::toggle_date_picker`。
    pub(super) fn toggle_todo_calendar(&mut self) {
        if self.calendar.state.is_some() {
            self.calendar.state = None;
            return;
        }
        let selected = self
            .todo
            .current_project()
            .and_then(|pid| self.todo.state(pid))
            .and_then(|state| {
                state
                    .detail_open_idx()
                    .and_then(|i| state.items().get(i))
                    .and_then(|item| item.plan_date.clone())
            });
        self.calendar.state = Some(crate::adapters::todo_date_picker::CalendarState::new(
            selected.as_deref(),
            crate::settings::language::code(),
        ));
    }

    /// 日历左上角相对弹窗窗口客户区的坐标:锚在卡片右上日期按钮下方
    /// (公式与 Dozer `toggle_date_picker` 一致)。
    fn calendar_anchor(&self) -> (f32, f32) {
        let (win_w, win_h) = self.shell.window();
        let (card_w, card_h) = self.todo_detail_card_size();
        let offset = bytehost_desktop::centered_card_offset(
            wry::dpi::LogicalSize::new(win_w, win_h),
            wry::dpi::LogicalSize::new(card_w, card_h),
        );
        let (cal_w, cal_h) = crate::adapters::todo_date_picker::CALENDAR_LOGICAL_SIZE;
        // 贴在卡片右上日期按钮下方:靠卡片右缘、顶部行下。
        let x = offset.x + card_w - dozer_panel_todo::detail_web::CARD_PAD - cal_w;
        let y = (offset.y
            + dozer_panel_todo::detail_web::CARD_PAD
            + dozer_panel_todo::detail_web::chrome_row_h()
            + dozer_panel_todo::detail_web::CARD_GAP)
            .min((win_h - cal_h).max(0.0));
        (x.max(0.0), y.max(0.0))
    }

    /// 日历窗口对账:弹窗还在台前且想要日历才开窗,不想要了就关。
    /// 在 `sync_modal_window` 尾部顺带执行(每条消息之后都会走到)。
    fn sync_calendar_window(&mut self) -> Task<Msg> {
        // 弹窗关了、被确认框盖住、平台不支持子窗口或应用正在退出:日历一起关,不留孤儿窗口。
        if !matches!(self.desired_modal(), Some(ModalKind::TodoDetail(_))) {
            self.calendar.state = None;
        }
        match (self.calendar_wanted(), self.calendar.slot) {
            (true, Slot::None) => {
                let (id, open) = window::open(window_settings());
                // 视图可能先于 `Created` 被要求:先占位。
                self.calendar.slot = Slot::Opening(id);
                self.calendar.first_frame_early = false;
                open.map(move |_| Msg::CalendarCreated(id))
            }
            (false, Slot::Opening(id) | Slot::Bound(id) | Slot::Shown(id)) => {
                self.calendar.slot = Slot::Closing(id);
                window::close(id)
            }
            _ => Task::none(),
        }
    }

    /// 日历窗口创建完成:对齐并挂到**弹窗窗口**上,盖满弹窗整面(流程同 `on_modal_created`)。
    pub(super) fn on_calendar_created(&mut self, id: window::Id) -> Task<Msg> {
        if self.calendar.slot != Slot::Opening(id) {
            // 迟到的创建结果:只销毁它自己,不能覆盖当前槽位。
            return window::close(id);
        }
        let parent = match self.modal.slot {
            Slot::Bound(pid) | Slot::Shown(pid) => pid,
            _ => {
                // 弹窗窗口还没就绪(或已在关闭):日历没东西可盖。
                self.calendar.slot = Slot::Closing(id);
                return window::close(id);
            }
        };
        if !self.calendar_wanted() {
            self.calendar.slot = Slot::Closing(id);
            return window::close(id);
        }
        window::size(parent).then(move |size| {
            window::run(id, crate::settings::presentation::prepare_hidden).then(move |result| {
                if let Err(error) = result {
                    return Task::done(Msg::CalendarBound(id, Err(error)));
                }
                window::resize(id, size).chain(
                    bytehost_desktop::dialog::attach_child(parent, id).then(move |result| {
                        match result {
                            Err(error) => {
                                Task::done(Msg::CalendarBound(id, Err(error.to_string())))
                            }
                            Ok(()) => {
                                window::run(id, crate::settings::presentation::check_prepared)
                                    .map(move |result| Msg::CalendarBound(id, result))
                            }
                        }
                    }),
                )
            })
        })
    }

    /// 绑定结果。成功:等第一帧;失败:关掉日历(弹窗不受影响)。
    pub(super) fn on_calendar_bound(
        &mut self,
        id: window::Id,
        result: Result<(), String>,
    ) -> Task<Msg> {
        if self.calendar.slot != Slot::Opening(id) {
            return Task::none();
        }
        match result {
            Ok(()) => {
                self.calendar.slot = Slot::Bound(id);
                if std::mem::take(&mut self.calendar.first_frame_early) {
                    return self.on_calendar_first_frame(id);
                }
                Task::none()
            }
            Err(error) => {
                eprintln!("digger: 日历窗口绑定失败: {error}"); // cli-output
                self.calendar.slot = Slot::Closing(id);
                self.calendar.state = None;
                window::close(id)
            }
        }
    }

    /// 第一帧画好了:显示日历窗口。
    pub(super) fn on_calendar_first_frame(&mut self, id: window::Id) -> Task<Msg> {
        if self.calendar.slot == Slot::Opening(id) {
            // 探针比绑定结果先到:记下来,`on_calendar_bound` 成功后补做。
            self.calendar.first_frame_early = true;
            return Task::none();
        }
        if self.calendar.slot != Slot::Bound(id) {
            return Task::none();
        }
        window::run(id, crate::settings::presentation::reveal)
            .map(move |result| Msg::CalendarPresented(id, result))
    }

    pub(super) fn on_calendar_presented(
        &mut self,
        id: window::Id,
        result: Result<bool, String>,
    ) -> Task<Msg> {
        if self.calendar.slot != Slot::Bound(id) {
            return Task::none();
        }
        match result {
            Ok(true) => {
                self.calendar.slot = Slot::Shown(id);
                window::gain_focus(id)
            }
            Ok(false) => Task::none(),
            Err(error) => {
                eprintln!("digger: 日历窗口显示失败: {error}"); // cli-output
                self.calendar.slot = Slot::Closing(id);
                self.calendar.state = None;
                window::close(id)
            }
        }
    }

    /// iced 确认日历窗口销毁了:清槽位、把焦点还给弹窗窗口(没有就还主窗口),再对账。
    pub(super) fn on_calendar_closed(&mut self, id: window::Id) -> Task<Msg> {
        if self.calendar.slot.id() != Some(id) {
            return Task::none();
        }
        self.calendar.slot = Slot::None;
        let focus = self
            .modal
            .slot
            .id()
            .or(self.window)
            .map(window::gain_focus)
            .unwrap_or_else(Task::none);
        Task::batch([focus, self.sync_calendar_window()])
    }

    /// 日历里的消息:切月改状态;选日期关日历,并把 `DetailSetDate` 派给面板
    /// (与 Dozer `handle_calendar_input` 一致)。
    pub(super) fn on_todo_calendar(
        &mut self,
        msg: crate::adapters::todo_date_picker::CalMsg,
    ) -> Task<Msg> {
        use crate::adapters::todo_date_picker::CalMsg;
        match msg {
            CalMsg::Prev => {
                if let Some(state) = &mut self.calendar.state {
                    state.prev();
                }
                Task::none()
            }
            CalMsg::Next => {
                if let Some(state) = &mut self.calendar.state {
                    state.next();
                }
                Task::none()
            }
            CalMsg::Pick(date) => {
                self.calendar.state = None;
                self.on_todo(dozer_panel_todo::Message::DetailSetDate(date))
            }
        }
    }

    /// 日历窗口里画的内容:整面按下区(点空白关日历)+ 锚点处的日历卡片。
    /// 窗口透明、盖满弹窗,日历画在锚点坐标处(子窗口在网页之上,不用停放页面)。
    pub(super) fn calendar_window_view(&self, id: window::Id) -> Element<'_, Msg> {
        let (width, height) = self.shell.window();
        let content: Element<'_, Msg> = match &self.calendar.state {
            Some(state) => {
                let (x, y) = self.calendar_anchor();
                let (cal_w, cal_h) = crate::adapters::todo_date_picker::CALENDAR_LOGICAL_SIZE;
                let backdrop: Element<'_, Msg> = iced_widget::mouse_area(
                    container(iced_widget::Space::new())
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .on_press(Msg::TodoCalendarClose)
                .into();
                let card: Element<'_, Msg> = container(
                    crate::adapters::todo_date_picker::view(state).map(Msg::TodoCalendar),
                )
                .width(Length::Fixed(cal_w))
                .height(Length::Fixed(cal_h))
                .into();
                // 卡片按锚点坐标摆在窗口里;按钮会捕获按下,不会穿透到遮罩。
                let positioned: Element<'_, Msg> = container(card)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(iced::Padding {
                        top: y,
                        left: x,
                        right: 0.0,
                        bottom: 0.0,
                    })
                    .into();
                iced_widget::stack![backdrop, positioned].into()
            }
            None => iced_widget::Space::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
        };
        // 只有还没显示出来的时候才需要第一帧探针。
        match self.calendar.slot {
            Slot::Opening(slot_id) | Slot::Bound(slot_id) if slot_id == id => iced::widget::stack![
                content,
                iced_widget::canvas::Canvas::new(FirstFrame {
                    id,
                    expected: Size::new(width, height),
                    calendar: true,
                })
                .width(Length::Fill)
                .height(Length::Fill)
            ]
            .into(),
            _ => content,
        }
    }

    /// 窗口创建完成:先全透明、对齐到父窗口客户区、挂成子窗口,再等第一帧。
    pub(super) fn on_modal_created(&mut self, id: window::Id) -> Task<Msg> {
        if self.modal.slot != Slot::Opening(id) {
            // 迟到的创建结果:只销毁它自己,不能覆盖当前槽位。
            return window::close(id);
        }
        let Some(main) = self.window else {
            self.modal.slot = Slot::Closing(id);
            return window::close(id);
        };
        if self.desired_modal().is_none() {
            // 创建期间弹窗已经不需要了。
            self.modal.slot = Slot::Closing(id);
            return window::close(id);
        }
        window::size(main).then(move |size| {
            window::run(id, crate::settings::presentation::prepare_hidden).then(move |result| {
                if let Err(error) = result {
                    return Task::done(Msg::ModalBound(id, Err(error)));
                }
                window::resize(id, size).chain(
                    bytehost_desktop::dialog::attach_child(main, id).then(
                        move |result| match result {
                            Err(error) => Task::done(Msg::ModalBound(id, Err(error.to_string()))),
                            Ok(()) => {
                                window::run(id, crate::settings::presentation::check_prepared)
                                    .map(move |result| Msg::ModalBound(id, result))
                            }
                        },
                    ),
                )
            })
        })
    }

    /// 绑定结果。成功:槽位进入 `Bound`,等第一帧;失败:关掉窗口,并取消这个弹窗(避免状态卡在"开着")。
    pub(super) fn on_modal_bound(
        &mut self,
        id: window::Id,
        result: Result<(), String>,
    ) -> Task<Msg> {
        if self.modal.slot != Slot::Opening(id) {
            return Task::none();
        }
        match result {
            Ok(()) => {
                self.modal.slot = Slot::Bound(id);
                if std::mem::take(&mut self.modal.first_frame_early) {
                    return self.on_modal_first_frame(id);
                }
                Task::none()
            }
            Err(error) => {
                eprintln!("digger: 弹窗窗口绑定失败: {error}"); // cli-output
                self.modal.slot = Slot::Closing(id);
                Task::batch([window::close(id), self.dismiss_modal()])
            }
        }
    }

    /// 第一帧画好了:显示窗口。
    pub(super) fn on_modal_first_frame(&mut self, id: window::Id) -> Task<Msg> {
        if self.modal.slot == Slot::Opening(id) {
            // 探针比绑定结果先到:记下来,`on_modal_bound` 成功后补做。
            self.modal.first_frame_early = true;
            return Task::none();
        }
        if self.modal.slot != Slot::Bound(id) {
            return Task::none();
        }
        window::run(id, crate::settings::presentation::reveal)
            .map(move |result| Msg::ModalPresented(id, result))
    }

    pub(super) fn on_modal_presented(
        &mut self,
        id: window::Id,
        result: Result<bool, String>,
    ) -> Task<Msg> {
        if self.modal.slot != Slot::Bound(id) {
            return Task::none();
        }
        match result {
            Ok(true) => {
                self.modal.slot = Slot::Shown(id);
                window::gain_focus(id)
            }
            Ok(false) => Task::none(),
            Err(error) => {
                eprintln!("digger: 弹窗窗口显示失败: {error}"); // cli-output
                self.modal.slot = Slot::Closing(id);
                Task::batch([window::close(id), self.dismiss_modal()])
            }
        }
    }

    /// iced 确认窗口真的销毁了:清槽位、把键盘焦点还给主窗口,再对账(关了又要开的情况)。
    pub(super) fn on_modal_closed(&mut self, id: window::Id) -> Task<Msg> {
        if self.modal.slot.id() != Some(id) {
            return Task::none();
        }
        self.modal.slot = Slot::None;
        let focus = self
            .window
            .map(window::gain_focus)
            .unwrap_or_else(Task::none);
        Task::batch([focus, self.sync_modal_window()])
    }

    /// 主窗口移动 / 缩放 / 跨屏后,把弹窗窗口重新对齐到父窗口客户区。
    pub(super) fn sync_modal_overlay(&self) -> Task<Msg> {
        match (self.window, self.modal.slot) {
            (Some(main), Slot::Bound(child) | Slot::Shown(child)) => {
                bytehost_desktop::dialog::sync_child(main, child).discard()
            }
            _ => Task::none(),
        }
    }

    /// Esc:先关日历(与 Dozer 的 Esc 分层一致),否则取消当前弹窗。
    pub(super) fn on_modal_escape(&mut self, id: window::Id) -> Task<Msg> {
        if self.is_calendar_window(id)
            || (self.calendar_wanted() && self.modal.slot.id() == Some(id))
        {
            // 只清"想要开着";窗口销毁由消息尾部的对账负责。
            self.calendar.state = None;
            return Task::none();
        }
        if self.modal.slot.id() != Some(id) {
            return Task::none();
        }
        self.dismiss_modal()
    }

    /// 取消当前弹窗要派发的消息:和卡片上"取消"同一条,让库自己清状态。
    pub(super) fn dismiss_message(&self) -> Option<Msg> {
        match self.desired_modal()? {
            ModalKind::FilesDelete | ModalKind::FilesMove => Some(Msg::FilesMenuDismiss),
            ModalKind::AgentClose(pid) => Some(Msg::Agent(
                pid,
                dozer_panel_agent::update::Message::CloseCancel,
            )),
            ModalKind::GroupCreate(pid) => Some(Msg::GroupChat(
                dozer_panel_group_chat::Message::NewGroupDialogCancel(pid),
            )),
            ModalKind::ProjectCreate => Some(Msg::Projects(crate::projects::Message::Create(
                crate::projects::create::Message::Cancel,
            ))),
            ModalKind::TodoDetail(pid) => self.todo.state(pid).map(|s| {
                // 与 Dozer 的 Esc 分层一致:先取消删除确认,再关文件视图,最后关弹窗本身。
                if s.detail_delete_confirm_open() {
                    Msg::Todo(dozer_panel_todo::Message::DetailDeleteCancel)
                } else if s.detail_file.is_some() {
                    Msg::Todo(dozer_panel_todo::Message::DetailCloseFile)
                } else {
                    Msg::Todo(dozer_panel_todo::Message::DetailClose)
                }
            }),
        }
    }

    fn dismiss_modal(&mut self) -> Task<Msg> {
        self.dismiss_message()
            .map(Task::done)
            .unwrap_or_else(Task::none)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> window::Id {
        window::Id::unique()
    }

    #[test]
    fn a_wanted_modal_opens_one_window_and_never_a_second() {
        let w = id();
        let wanted = Some(ModalKind::FilesMove);
        assert_eq!(plan(wanted, Slot::None), Plan::Open);
        for slot in [
            Slot::Opening(w),
            Slot::Bound(w),
            Slot::Shown(w),
            Slot::Closing(w),
        ] {
            assert_eq!(plan(wanted, slot), Plan::Nothing, "{slot:?}");
        }
    }

    #[test]
    fn an_unwanted_modal_closes_whatever_stage_its_window_is_in() {
        let w = id();
        assert_eq!(plan(None, Slot::None), Plan::Nothing);
        for slot in [Slot::Opening(w), Slot::Bound(w), Slot::Shown(w)] {
            assert_eq!(plan(None, slot), Plan::Close(w), "{slot:?}");
        }
        assert_eq!(
            plan(None, Slot::Closing(w)),
            Plan::Nothing,
            "已在关闭,等 Closed"
        );
    }

    #[test]
    fn a_window_that_is_closing_is_not_reopened_until_it_is_gone() {
        // 弹窗关掉又立刻要开另一个:Closing 期间不开,`Closed` 回来后槽位清空才开。
        let w = id();
        assert_eq!(
            plan(Some(ModalKind::FilesDelete), Slot::Closing(w)),
            Plan::Nothing
        );
        assert_eq!(plan(Some(ModalKind::FilesDelete), Slot::None), Plan::Open);
    }

    #[test]
    fn slot_ids_identify_the_window_in_every_stage() {
        let w = id();
        assert_eq!(Slot::None.id(), None);
        for slot in [
            Slot::Opening(w),
            Slot::Bound(w),
            Slot::Shown(w),
            Slot::Closing(w),
        ] {
            assert_eq!(slot.id(), Some(w));
        }
    }
}
