//! 写作台左侧栏:画法、行内输入、右键菜单与拖动,以及它们如何落到写作库。

use digger_store::writing::{GroupId, GroupKind};
use iced::{Element, Task};

use super::sidebar::{self, Action, Edit, Editing, Hover, MenuEntry};
use super::workbench::{self, OrganiseOp};
use super::{MarkdownPanel, Message, Transition};

/// 行内输入框的控件 id:`begin` 用它聚焦。
fn edit_field() -> iced::widget::Id {
    iced::widget::Id::new("writing-sidebar-edit")
}

impl MarkdownPanel {
    pub(super) fn on_sidebar(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::NewGroup(kind) => self.begin(Edit::NewGroup(kind), String::new()),
            Action::RenameGroup(id) => {
                let name = self
                    .workbench
                    .groups()
                    .iter()
                    .find(|group| group.id == id)
                    .map(|group| group.name.clone())
                    .unwrap_or_default();
                self.begin(Edit::RenameGroup(id), name)
            }
            Action::NewDocument(group) => self.begin(Edit::NewDocument(group), String::new()),
            Action::RenameDocument(id) => {
                let title = self.document(&id).map(|d| d.title.clone());
                self.begin(Edit::RenameDocument(id), title.unwrap_or_default())
            }
            Action::MoveFile(id) => {
                let path = self.document(&id).map(|d| d.relative_path.clone());
                self.begin(Edit::MoveFile(id), path.unwrap_or_default())
            }
            Action::Title(text) => {
                if let Some(editing) = &mut self.editing {
                    editing.text = text;
                }
                Task::none()
            }
            Action::Path(path) => {
                if let Some(editing) = &mut self.editing {
                    editing.path = Some(path);
                }
                Task::none()
            }
            Action::ShowPath => {
                if let Some(editing) = &mut self.editing {
                    let documents = self.workbench.documents();
                    editing.path = Some(sidebar::file_name_for(&editing.text, |name| {
                        documents.iter().any(|d| d.relative_path == name)
                    }));
                }
                Task::none()
            }
            Action::Confirm => self.confirm(),
            Action::Cancel => {
                self.editing = None;
                Task::none()
            }
            Action::SetKind(id, kind) => self.organise(OrganiseOp::SetKind(id, kind)),
            Action::DeleteGroup(id) => {
                let name = self
                    .workbench
                    .groups()
                    .iter()
                    .find(|group| group.id == id)
                    .map(|group| group.name.clone())
                    .unwrap_or_default();
                self.begin(Edit::DeleteGroup(id), name)
            }
            Action::MoveGroup(id, index) => self.organise(OrganiseOp::MoveGroup(id, index)),
            Action::SetStatus(id, status) => self.organise(OrganiseOp::SetStatus(id, status)),
            Action::Place(id, to) => self.organise(OrganiseOp::Place(id, to.group, to.index)),
            Action::Open(id) => self.update(Message::OpenDocument(id)),
            Action::Import => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .add_filter("Markdown", &["md", "markdown"])
                        .pick_file()
                        .await
                        .map(|file| file.path().to_path_buf())
                },
                |path| Message::Sidebar(Action::Imported(path)),
            ),
            Action::Imported(Some(path)) => self.update(Message::OpenFile(path)),
            Action::Imported(None) => Task::none(),
            Action::GroupMenu(id) => {
                let sections = self.sections();
                self.show_menu(sidebar::group_menu(&sections, &id))
            }
            Action::DocumentMenu(id) => {
                let sections = self.sections();
                self.show_menu(sidebar::document_menu(&sections, &id))
            }
            Action::Press(id) => {
                self.drag = Some((id.clone(), Some(Hover::Row(id)), false));
                Task::none()
            }
            Action::Enter(hover) => {
                if let Some((dragged, current, moved)) = &mut self.drag {
                    *moved |= hover != Hover::Row(dragged.clone());
                    *current = Some(hover);
                }
                Task::none()
            }
            Action::Leave => {
                self.drag = None;
                Task::none()
            }
            Action::Release => {
                let Some((dragged, hover, moved)) = self.drag.take() else {
                    return Task::none();
                };
                // 没离开过按下的行才算点击;拖出去又拖回来什么都不做。
                if !moved && hover == Some(Hover::Row(dragged.clone())) {
                    return self.update(Message::OpenDocument(dragged));
                }
                match sidebar::drop_placement(&self.sections(), &dragged, hover.as_ref()) {
                    Some(to) => self.organise(OrganiseOp::Place(dragged, to.group, to.index)),
                    None => Task::none(),
                }
            }
        }
    }

    fn sections(&self) -> Vec<sidebar::Section> {
        sidebar::sections(self.workbench.groups(), self.workbench.documents())
    }

    fn document(
        &self,
        id: &digger_store::writing::DocumentId,
    ) -> Option<&digger_store::writing::Document> {
        self.workbench.documents().iter().find(|d| &d.id == id)
    }

    /// 开始行内输入,并把焦点交给输入框(菜单点完后用户可以直接打字、回车)。
    fn begin(&mut self, kind: Edit, text: String) -> Task<Message> {
        self.editing = Some(Editing {
            kind,
            text,
            path: None,
        });
        use iced::widget::operation;
        Task::batch([
            operation::focus(edit_field()),
            operation::move_cursor_to_end(edit_field()),
        ])
    }

    fn confirm(&mut self) -> Task<Message> {
        let Some(editing) = self.editing.clone() else {
            return Task::none();
        };
        let text = editing.text.trim().to_owned();
        if text.is_empty() {
            return Task::none();
        }
        self.last_error = None;
        if let Edit::MoveFile(id) = &editing.kind {
            let unsaved = self.pending_save.is_some()
                || self
                    .workbench
                    .current()
                    .is_some_and(|doc| &doc.document.id == id && doc.dirty);
            if unsaved {
                self.last_error = Some("请先保存当前文稿，再移动它的文件".into());
                return Task::none();
            }
        }
        self.editing = None;
        match editing.kind {
            Edit::NewGroup(kind) if self.workbench.organiser().is_none() => {
                self.request_transition(Transition::NewGroup(text, kind))
            }
            Edit::NewGroup(kind) => self.organise(OrganiseOp::CreateGroup(text, kind)),
            Edit::RenameGroup(id) => self.organise(OrganiseOp::RenameGroup(id, text)),
            Edit::NewDocument(group) => self.request_transition(Transition::CreateIn {
                title: text,
                path: editing
                    .path
                    .map(|path| path.trim().to_owned())
                    .filter(|path| !path.is_empty()),
                group,
            }),
            Edit::RenameDocument(id) => self.organise(OrganiseOp::RenameDocument(id, text)),
            Edit::MoveFile(id) => self.organise(OrganiseOp::MoveFile(id, text)),
            Edit::DeleteGroup(id) => self.organise(OrganiseOp::DeleteGroup(id)),
        }
    }

    /// 在后台队列上执行一次组织类改动;结果带库身份回来。
    fn organise(&mut self, op: OrganiseOp) -> Task<Message> {
        let Some((scope, store)) = self.workbench.organiser() else {
            return Task::none();
        };
        match self
            .io
            .submit(move || workbench::organise(&store, op).map_err(|error| error.to_string()))
        {
            Ok(rx) => Task::perform(
                async move {
                    rx.await
                        .map_err(|error| error.to_string())
                        .and_then(|queued| queued)
                        .and_then(|done| done)
                },
                move |result| Message::Organized(scope.clone(), result),
            ),
            Err(error) => {
                self.last_error = Some(error);
                Task::none()
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn show_menu(&self, entries: Vec<MenuEntry>) -> Task<Message> {
        use byteui::native_menu::Item;
        let color = byteui::theme::color::current().body;
        let items = entries
            .into_iter()
            .map(|entry| match entry {
                Some((label, enabled, action)) => Item::Entry {
                    icon: None,
                    icon_color: None,
                    label,
                    color,
                    enabled,
                    msg: Message::Sidebar(action),
                },
                None => Item::Separator,
            })
            .collect();
        let at = crate::CURRENT_CURSOR.get();
        crate::adapters::native_menu::show_task(self.window, items, (at.x, at.y), true)
    }

    #[cfg(not(target_os = "macos"))]
    fn show_menu(&self, _entries: Vec<MenuEntry>) -> Task<Message> {
        Task::none()
    }

    /// 正在输入名称时的那一行(或两行)。
    pub(super) fn editor_row(&self) -> Option<Element<'_, Message>> {
        use iced::widget::{button, column, row, text_input};
        let editing = self.editing.as_ref()?;
        if matches!(editing.kind, Edit::DeleteGroup(_)) {
            let question = format!(
                "删除分组「{}」？里面的文稿回到未分组，章节顺序不会保留。",
                editing.text
            );
            let actions = row![
                button("删除").on_press(Message::Sidebar(Action::Confirm)),
                button("取消").on_press(Message::Sidebar(Action::Cancel))
            ]
            .spacing(6);
            return Some(
                column![iced::widget::text(question), actions]
                    .spacing(4)
                    .into(),
            );
        }
        let hint = match &editing.kind {
            Edit::NewGroup(GroupKind::Work) => "作品名",
            Edit::NewGroup(GroupKind::Column) => "栏目名",
            Edit::RenameGroup(_) => "分组名",
            Edit::NewDocument(_) => "标题",
            Edit::RenameDocument(_) => "新标题",
            Edit::MoveFile(_) => "新路径，如 book/01.md",
            // 删除确认在上面已经返回。
            Edit::DeleteGroup(_) => "",
        };
        let confirm = Message::Sidebar(Action::Confirm);
        let mut fields = column![
            text_input(hint, &editing.text)
                .id(edit_field())
                .on_input(|text| Message::Sidebar(Action::Title(text)))
                .on_submit(confirm.clone())
        ]
        .spacing(4);
        let mut actions = row![
            button("确定").on_press(confirm.clone()),
            button("取消").on_press(Message::Sidebar(Action::Cancel))
        ]
        .spacing(6);
        if matches!(editing.kind, Edit::NewDocument(_)) {
            match &editing.path {
                Some(path) => {
                    fields = fields.push(
                        text_input("文件路径", path)
                            .on_input(|path| Message::Sidebar(Action::Path(path)))
                            .on_submit(confirm),
                    );
                }
                None => {
                    actions =
                        actions.push(button("改路径").on_press(Message::Sidebar(Action::ShowPath)));
                }
            }
        }
        Some(fields.push(actions).into())
    }

    pub(super) fn sidebar_view(&self, width: f64) -> Element<'_, Message> {
        use iced::widget::{button, column, container, mouse_area, row, scrollable, text};
        let current = self.workbench.current().map(|doc| &doc.document.id);
        let mut list = column![
            row![
                button("＋作品").on_press(Message::Sidebar(Action::NewGroup(GroupKind::Work))),
                button("＋栏目").on_press(Message::Sidebar(Action::NewGroup(GroupKind::Column))),
                button("导入").on_press(Message::Sidebar(Action::Import)),
            ]
            .spacing(4)
        ]
        .spacing(2)
        .padding(6);
        if let Some(editor) = self.editor_row() {
            list = list.push(editor);
        }
        let sections = self.sections();
        // 只有拖动中才需要知道指针经过了哪一行;不拖时不挂 `on_enter`,
        // 光标划过侧栏就不会为每一行发一次消息、触发一次无用的重绘。
        let dragging = self.drag.is_some();
        // 拖动中指针停在某个分组标题上,而且松手真会放进去时,给这个标题画落点框。
        let drop_target = self.drag.as_ref().and_then(|(dragged, hover, _)| {
            sidebar::highlighted_group(&sections, dragged, hover.as_ref())
        });
        for section in sections {
            let key: Option<GroupId> = section.group.as_ref().map(|group| group.id.clone());
            let open = !self.collapsed.contains(&key);
            let name = section
                .group
                .as_ref()
                .map_or_else(|| "未分组".to_owned(), |group| group.name.clone());
            let marker = if open { "▾" } else { "▸" };
            let header = row![
                button(text(format!("{marker} {name}")))
                    .width(iced::Length::Fill)
                    .style(button::text)
                    .on_press(Message::ToggleSection(key.clone())),
                button("＋")
                    .style(button::text)
                    .on_press(Message::Sidebar(Action::NewDocument(key.clone()))),
            ];
            let header = if drop_target.as_ref() == Some(&key) {
                container(header).style(container::bordered_box)
            } else {
                container(header)
            };
            let mut area = mouse_area(header).on_release(Message::Sidebar(Action::Release));
            if dragging {
                area = area.on_enter(Message::Sidebar(Action::Enter(Hover::Group(key.clone()))));
            }
            if let Some(id) = &key {
                area = area.on_right_press(Message::Sidebar(Action::GroupMenu(id.clone())));
            }
            list = list.push(area);
            if !open {
                continue;
            }
            for entry in section.rows {
                let selected = current == Some(&entry.id);
                let hovered = matches!(
                    &self.drag,
                    Some((dragged, Some(Hover::Row(over)), _))
                        if over == &entry.id && dragged != &entry.id
                );
                let id = entry.id.clone();
                let line = container(text(sidebar::row_label(&entry)))
                    .width(iced::Length::Fill)
                    .padding([4, 10]);
                let line = if hovered {
                    line.style(container::bordered_box)
                } else if selected {
                    line.style(container::rounded_box)
                } else {
                    line
                };
                let mut area = mouse_area(line)
                    .on_press(Message::Sidebar(Action::Press(id.clone())))
                    .on_release(Message::Sidebar(Action::Release))
                    .on_right_press(Message::Sidebar(Action::DocumentMenu(id.clone())));
                if dragging {
                    area = area.on_enter(Message::Sidebar(Action::Enter(Hover::Row(id))));
                }
                list = list.push(area);
            }
        }
        mouse_area(
            scrollable(list)
                .width(iced::Length::Fixed(width as f32))
                .height(iced::Length::Fill),
        )
        // 行和节头先处理松手;落在空白处的松手到这里,结束这次拖动。
        .on_release(Message::Sidebar(Action::Leave))
        .on_exit(Message::Sidebar(Action::Leave))
        .into()
    }
}
