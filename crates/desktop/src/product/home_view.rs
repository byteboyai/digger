//! 首页"项目列表"视图:标题、搜索框、项目卡片、分页与底部"打开项目"。
//!
//! 纯展示 + 发 [`HomeMsg`](super::home::HomeMsg);数据来自 `ProjectsState` 的注册表快照。

use iced::widget::{column, container, row, scrollable, text};
use iced::{Element, Length};

use super::home::{HomeMsg, filter_projects_by_search, paginate_recent_projects};
use super::*;
use crate::adapters::home_recents::{HomeRecentConversation, HomeRecentFile};

/// 首页左栏的项目列表。调用方(首页骨架 body)只在 `home_projects_id` 被选中时调用。
pub(super) fn home_projects_view(shell: &ProductShell) -> El<'_, Msg> {
    let tokens = color::current();
    let now = now_ms();

    let heading = byteui::layout::panel_heading::PanelHeading::new(IconKind::LayoutList, "项目")
        .title_size(font::subtitle())
        .divider_color(tokens.tab_active_border)
        .divider_spacing(4.0)
        .into_element();

    // 搜索框:有已提交的搜索词就高亮(焦点态由终端屏蔽兜底,不在这里追)。
    let highlight = !shell.home.search.is_empty();
    // 提交按钮的悬停只回同一份草稿(无副作用);真正的提交只由回车 / 点击按钮触发。
    let draft = shell.home.search_draft.clone();
    let search = byteui::form::search_box::view(
        "搜索项目…",
        &shell.home.search_draft,
        None,
        highlight,
        |text| Msg::Home(HomeMsg::SearchInput(text)),
        Msg::Home(HomeMsg::SearchSubmit),
        0.0,
        move |_| Msg::Home(HomeMsg::SearchInput(draft.clone())),
    );

    let filtered = filter_projects_by_search(shell.projects.registry(), &shell.home.search);
    let mut frames: Vec<Element<'_, Msg>> = Vec::new();

    if shell.projects.registry().is_empty() {
        frames.push(empty_hint("还没有项目"));
    } else if filtered.is_empty() {
        frames.push(empty_hint("没有匹配的项目"));
    } else {
        let visible = paginate_recent_projects(&filtered, shell.home.pages);
        let more_remain = visible.len() < filtered.len();
        let mut list = column![].spacing(8);
        for project in &visible {
            list = list.push(project_card(project, now));
        }
        if more_remain {
            let more = button(icons::view(
                IconKind::Ellipsis,
                icon_size::row(),
                tokens.dim,
            ))
            .style(button::text)
            .on_press(Msg::Home(HomeMsg::MoreProjects));
            list = list.push(container(container(more).center_x(Length::Fill)).width(Length::Fill));
        }
        frames.push(scrollable(list).height(Length::Fill).into());
    }

    let mut body = column![heading, search].spacing(16);
    for frame in frames {
        body = body.push(frame);
    }

    let page = column![body, open_project_footer()]
        .spacing(16)
        .height(Length::Fill);
    container(page)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(12)
        .into()
}

/// 首页左栏的"最近":最近会话与最近文件两张卡,各有空态 / 加载态。
pub(super) fn home_recents_view(shell: &ProductShell) -> El<'_, Msg> {
    let tokens = color::current();
    let now = now_ms();
    let heading = byteui::layout::panel_heading::PanelHeading::new(IconKind::History, "最近")
        .title_size(font::subtitle())
        .divider_color(tokens.tab_active_border)
        .divider_spacing(4.0)
        .into_element();

    let loaded = shell.home.recents.as_ref();
    let conversations = loaded.map(|recents| recents.conversations.as_slice());
    let files = loaded.map(|recents| recents.files.as_slice());

    let body = column![
        heading,
        recents_card(
            "最近的会话",
            conversations,
            "没有最近的会话",
            now,
            conversation_row
        ),
        recents_card("最近的文件", files, "没有最近改动的文件", now, file_row),
    ]
    .spacing(16)
    .height(Length::Fill);

    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(12)
        .into()
}

/// 一张最近卡:子标题 + 行;`rows == None` 是加载态,`Some` 为空是空态。
fn recents_card<'a, T: 'a>(
    title: &'a str,
    rows: Option<&'a [T]>,
    empty: &'a str,
    now: u64,
    row: impl Fn(&'a T, u64) -> Element<'a, Msg> + 'a,
) -> Element<'a, Msg> {
    let tokens = color::current();
    let mut card = column![section_head(title)].spacing(8);
    match rows {
        None => {
            card = card.push(text("加载中…").size(font::body()).color(tokens.dim));
        }
        Some([]) => {
            card = card.push(text(empty).size(font::body()).color(tokens.dim));
        }
        Some(rows) => {
            for item in rows {
                card = card.push(row(item, now));
            }
        }
    }
    container(card)
        .width(Length::Fill)
        .height(Length::FillPortion(1))
        .into()
}

/// 子栏目标题:圆点 + cream label(与 Dozer 的 `home_section_head` 同层级)。
fn section_head<'a>(title: &'a str) -> Element<'a, Msg> {
    let tokens = color::current();
    row![
        icons::view(IconKind::CircleSmall, icon_size::row(), tokens.cream),
        text(title).size(font::label()).color(tokens.cream),
    ]
    .spacing(6)
    .align_y(iced::Alignment::Center)
    .into()
}

fn conversation_row(conversation: &HomeRecentConversation, now: u64) -> Element<'_, Msg> {
    let tokens = color::current();
    let meta = format!(
        "{} · {} · {}",
        conversation.meta.agent.label(),
        conversation.project_name,
        crate::adapters::conversations_display::relative_time(
            conversation.meta.modified_ms,
            now,
            "zh"
        )
    );
    recents_row(
        IconKind::BotMessageSquare,
        conversation.meta.title.clone(),
        meta,
        conversation.project_id,
        tokens.dim,
    )
}

fn file_row(file: &HomeRecentFile, now: u64) -> Element<'_, Msg> {
    let tokens = color::current();
    let filename = file
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.path.display().to_string());
    let meta = format!(
        "{} · {}",
        file.project_name,
        crate::adapters::conversations_display::relative_time(file.modified_ms, now, "zh")
    );
    recents_row(
        icons::icon_for_file(&filename),
        filename,
        meta,
        file.project_id,
        tokens.dim,
    )
}

fn recents_row(
    icon: IconKind,
    title: String,
    meta: String,
    project_id: i64,
    icon_color: iced::Color,
) -> Element<'static, Msg> {
    let tokens = color::current();
    button(
        container(
            row![
                icons::view(icon, icon_size::row(), icon_color),
                column![
                    text(title).size(font::body()).color(tokens.cream),
                    text(meta).size(font::caption_sm()).color(tokens.dim),
                ]
                .spacing(2),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        )
        .padding(10)
        .width(Length::Fill),
    )
    .on_press(Msg::Home(HomeMsg::OpenRecent(project_id)))
    .width(Length::Fill)
    .style(byteui::interaction::cards::button_card(false, tokens.card))
    .into()
}

fn empty_hint<'a>(label: &'a str) -> Element<'a, Msg> {
    let tokens = color::current();
    column![
        text(label).size(font::body()).color(tokens.dim),
        iced::widget::Space::new().height(Length::Fill),
    ]
    .height(Length::Fill)
    .into()
}

fn project_card(project: &dozer_model::ProjectInfo, now: u64) -> Element<'static, Msg> {
    let tokens = color::current();
    let updated = format!(
        "更新于 {}",
        crate::adapters::conversations_display::relative_time(project.updated_ms, now, "zh")
    );
    let name = project.name.clone();
    let path = project.path.clone();
    button(
        column![
            text(name).size(font::body()).color(tokens.cream),
            text(updated).size(font::caption_sm()).color(tokens.dim),
            text(path).size(font::caption_sm()).color(tokens.dim),
        ]
        .spacing(2)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(10)
    .style(byteui::interaction::cards::button_card(false, tokens.card))
    .on_press(Msg::Home(HomeMsg::OpenProject(project.id)))
    .into()
}

/// 面板底部:"打开项目"与"创建项目"两个按钮。
fn open_project_footer<'a>() -> Element<'a, Msg> {
    let tokens = color::current();
    let top_line = container(iced::widget::Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_t: &iced::Theme| container::Style {
            background: Some(tokens.border.into()),
            ..container::Style::default()
        });
    let footer = |icon, label: &'static str, msg: crate::projects::Message| {
        let content = container(
            row![
                icons::view(icon, icon_size::row(), tokens.dim),
                text(label).size(font::label()).color(tokens.dim),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(iced::alignment::Horizontal::Center);
        button(content)
            .on_press(Msg::Projects(msg))
            .width(Length::Fill)
            .padding([6, 8])
            .style(
                move |_t: &iced::Theme, status: button::Status| button::Style {
                    background: Some(tokens.card.into()),
                    border: iced::Border {
                        color: match status {
                            button::Status::Hovered | button::Status::Pressed => tokens.gold,
                            _ => tokens.border,
                        },
                        width: 1.0,
                        radius: 4.0.into(),
                    },
                    text_color: tokens.dim,
                    ..button::Style::default()
                },
            )
    };
    let buttons = row![
        footer(
            IconKind::FolderOpenDot,
            "打开项目",
            crate::projects::Message::PickFolder
        ),
        footer(
            IconKind::FolderPlus,
            "创建项目",
            crate::projects::Message::NewProject
        ),
    ]
    .spacing(6);
    container(column![top_line, buttons].spacing(4))
        .width(Length::Fill)
        .padding([6, 8])
        .into()
}
