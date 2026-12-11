//! Project-tab appearance follows Dozer's chrome/topbar::project_tab_item.
use super::*;
use byteui::theme::geometry;
use iced::widget::{Space, stack};
use iced::{Color, Length, Padding};
use iced_widget::core::{Border, border::Radius};

/// 顶栏页签高度:项目页签与首页页签共用这一份,两者顶边才对得齐。
pub(crate) fn tab_height() -> f32 {
    (geometry::top_bar_height() + icon_size::rail() + 14.0) / 2.0
}

pub(super) fn view<'a>(
    id: i64,
    name: String,
    active: bool,
    hovered: bool,
    close_hovered: bool,
    missing: bool,
    width: f32,
) -> Element<'a, Message> {
    let colors = color::current();
    let height = tab_height();
    let close_size = geometry::tab_button_size();
    let label = text(name)
        .font(font::top_bar_font())
        .size(font::body())
        .wrapping(iced_widget::core::text::Wrapping::None)
        .color(if missing {
            colors.dim
        } else if active || (hovered && !close_hovered) {
            colors.gold
        } else {
            colors.dim
        });
    let label = container(label)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding(Padding {
            left: 6.0,
            right: close_size + 4.0,
            ..Padding::ZERO
        })
        .clip(true);
    let select = button(label)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(0)
        .style(|_, _| button::Style::default())
        .on_press(Message::Activate(id));
    let close = button(
        container(text("×").size(font::body()))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(close_size)
    .height(close_size)
    .padding(0)
    .on_press_maybe(hovered.then_some(Message::Close(id)))
    .style(move |_, status| button::Style {
        text_color: if !hovered {
            Color::TRANSPARENT
        } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            colors.gold
        } else {
            colors.dim
        },
        ..button::Style::default()
    });
    let close = mouse_area(close)
        .on_enter(Message::CloseHover(id, true))
        .on_exit(Message::CloseHover(id, false));
    let capsule = container(Space::new())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: (!active && hovered).then_some(colors.tab_hover.into()),
            border: Border {
                radius: 8.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let close = container(close)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::Center);
    let content = container(stack![capsule, select, close])
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            left: 12.0,
            right: 8.0,
            ..Padding::ZERO
        });
    let underline = container(
        container(Space::new())
            .width(Length::Fill)
            .height(1.)
            .style(move |_| container::Style {
                background: active.then_some(colors.tab_active_border.into()),
                ..container::Style::default()
            }),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_y(Alignment::End);
    let tab = container(stack![content, underline])
        .width(Length::Fill)
        .height(height)
        .style(move |_| container::Style {
            background: active.then_some(colors.tab_active_bg.into()),
            border: Border {
                radius: Radius {
                    top_left: 8.,
                    top_right: 8.,
                    ..Radius::default()
                },
                ..Border::default()
            },
            ..container::Style::default()
        });
    container(tab)
        .width(width)
        .height(Length::Fill)
        .align_y(Alignment::End)
        .into()
}
