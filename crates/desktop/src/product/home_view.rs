//! 首页"项目列表"视图:标题、搜索框、项目卡片、分页与底部"打开项目"。
//!
//! 纯展示 + 发 [`HomeMsg`](super::home::HomeMsg);数据来自 `ProjectsState` 的注册表快照。

use iced::widget::{column, container, row, scrollable, text};
use iced::{Element, Length};

use super::home::{HomeMsg, filter_projects_by_search, paginate_recent_projects};
use super::*;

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
    let search = byteui::form::search_box::view(
        "搜索项目…",
        &shell.home.search_draft,
        None,
        highlight,
        |text| Msg::Home(HomeMsg::SearchInput(text)),
        Msg::Home(HomeMsg::SearchSubmit),
        0.0,
        |_| Msg::Home(HomeMsg::SearchSubmit),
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

/// 面板底部:"打开项目"按钮(创建项目另起计划,这里不画)。
fn open_project_footer<'a>() -> Element<'a, Msg> {
    let tokens = color::current();
    let top_line = container(iced::widget::Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_t: &iced::Theme| container::Style {
            background: Some(tokens.border.into()),
            ..container::Style::default()
        });
    let label = container(
        row![
            icons::view(IconKind::FolderOpenDot, icon_size::row(), tokens.dim),
            text("打开项目").size(font::label()).color(tokens.dim),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
    )
    .width(Length::Fill)
    .align_x(iced::alignment::Horizontal::Center);
    let open = button(label)
        .on_press(Msg::Projects(crate::projects::Message::PickFolder))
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
        );
    container(column![top_line, open].spacing(4))
        .width(Length::Fill)
        .padding([6, 8])
        .into()
}
