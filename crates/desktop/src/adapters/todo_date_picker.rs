//! 任务详情弹窗里的计划日期日历(纯视图与日期算法,窗口生命周期在产品层)。
//!
//! 从 Dozer `platform/native_date_picker.rs` 移植:日历画在一个透明、盖满
//! 弹窗窗口的原生子窗口里(子窗口天然压在 wry 网页之上),位置与样式和 Dozer
//! 一致 —— 锚在卡片右上日期按钮下方,尺寸 [`CALENDAR_LOGICAL_SIZE`],
//! 今天与已选日的样式一致。

use iced::Element;
use iced_widget::core::{Alignment, Border, Length, Theme};
use iced_widget::{Row, Space, button, column, container, row, text};

/// 日历卡片的逻辑尺寸(与 Dozer 一致,约列表日历缩小 15% 后的大小)。
pub const CALENDAR_LOGICAL_SIZE: (f32, f32) = (200.0, 204.0);

/// 日历内部的消息:切月与选日期。选日期由产品层翻译成
/// `dozer_panel_todo::Message::DetailSetDate` 并关闭日历。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalMsg {
    Prev,
    Next,
    Pick(String),
}

/// 日历的显示状态:当前展示的年月、高亮的日期(没有计划日期时高亮今天)。
#[derive(Debug)]
pub struct CalendarState {
    pub year: i32,
    pub month: u32,
    pub selected: Option<(i32, u32, u32)>,
    pub locale: String,
}

impl CalendarState {
    /// `selected` 是当前的计划日期(`YYYY-MM-DD`,可为空)。
    pub fn new(selected: Option<&str>, locale: &str) -> Self {
        let today = dozer_panel_todo::today_ymd();
        let parsed = selected.and_then(parse_date);
        let (year, month) = parsed.map(|(y, m, _)| (y, m)).unwrap_or((today.0, today.1));
        Self {
            year,
            month,
            // 与列表日历一致:没设计划日期时高亮今天。
            selected: parsed.or(Some(today)),
            locale: locale.to_string(),
        }
    }

    pub fn prev(&mut self) {
        let (y, m) = shift_month(self.year, self.month, -1);
        self.year = y;
        self.month = m;
    }

    pub fn next(&mut self) {
        let (y, m) = shift_month(self.year, self.month, 1);
        self.year = y;
        self.month = m;
    }
}

/// 日历视图(与 Dozer `native_date_picker::view` 同款样式)。
pub fn view(state: &CalendarState) -> Element<'static, CalMsg> {
    let colors = byteui::theme::color::current();
    let dim = colors.dim;
    let nav_style = move |_t: &Theme, st: button::Status| button::Style {
        background: None,
        border: Border::default(),
        text_color: if matches!(st, button::Status::Hovered | button::Status::Pressed) {
            colors.gold
        } else {
            dim
        },
        ..button::Style::default()
    };
    let head = row![
        button(text("‹").size(13))
            .on_press(CalMsg::Prev)
            .padding([0, 6])
            .style(nav_style),
        container(text(format!("{:04}-{:02}", state.year, state.month)).size(11))
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .style(move |_t: &Theme| container::Style {
                text_color: Some(colors.cream),
                ..container::Style::default()
            }),
        button(text("›").size(13))
            .on_press(CalMsg::Next)
            .padding([0, 6])
            .style(nav_style),
    ]
    .align_y(Alignment::Center);

    let weekday_keys = [
        "weekday.0",
        "weekday.1",
        "weekday.2",
        "weekday.3",
        "weekday.4",
        "weekday.5",
        "weekday.6",
    ];
    let weekday_fallbacks = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
    let weekdays_el: Element<'static, CalMsg> = Row::with_children(
        weekday_keys
            .iter()
            .zip(weekday_fallbacks)
            .map(|(key, fallback)| {
                container(text(dozer_panel_todo::i18n::t(key, fallback, &state.locale)).size(10))
                    .width(Length::Fill)
                    .align_x(Alignment::Center)
                    .style(move |_t: &Theme| container::Style {
                        text_color: Some(colors.dim),
                        ..container::Style::default()
                    })
                    .into()
            })
            .collect::<Vec<_>>(),
    )
    .spacing(2)
    .into();

    let lead = dozer_panel_todo::first_weekday_of(state.year, state.month) as usize;
    let days = dozer_panel_todo::days_in_month(state.year, state.month) as usize;
    let mut grid_rows: Vec<Element<'static, CalMsg>> = Vec::with_capacity(6);
    for week in 0..6 {
        let mut cells: Vec<Element<'static, CalMsg>> = Vec::with_capacity(7);
        for col in 0..7 {
            let idx = week * 7 + col;
            if idx >= lead && idx < lead + days {
                let day = (idx - lead + 1) as u32;
                let date = format!("{:04}-{:02}-{:02}", state.year, state.month, day);
                let selected = state.selected == Some((state.year, state.month, day));
                let cell_style = move |_t: &Theme, st: button::Status| button::Style {
                    background: if selected
                        || matches!(st, button::Status::Hovered | button::Status::Pressed)
                    {
                        Some(colors.tab_hover.into())
                    } else {
                        None
                    },
                    text_color: if selected { colors.cream } else { colors.body },
                    border: Border {
                        radius: 6.0.into(),
                        ..Border::default()
                    },
                    ..button::Style::default()
                };
                cells.push(
                    button(text(day.to_string()).size(11))
                        .on_press(CalMsg::Pick(date))
                        .width(Length::Fill)
                        .height(Length::Fixed(22.0))
                        .padding(0)
                        .style(cell_style)
                        .into(),
                );
            } else {
                cells.push(
                    Space::new()
                        .width(Length::Fill)
                        .height(Length::Fixed(22.0))
                        .into(),
                );
            }
        }
        grid_rows.push(Row::with_children(cells).spacing(2).into());
    }
    let grid: Element<'static, CalMsg> = iced_widget::Column::with_children(grid_rows)
        .spacing(2)
        .into();

    let body = column![head, weekdays_el, grid]
        .spacing(3)
        .width(Length::Fill);
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding([8, 8])
        .style(move |_t: &Theme| container::Style {
            background: Some(colors.card.into()),
            border: Border {
                color: colors.border,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

pub fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let mut parts = s.trim().split('-');
    let y = parts.next()?.parse::<i32>().ok()?;
    let m = parts.next()?.parse::<u32>().ok()?;
    let d = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    Some((y, m, d))
}

pub fn shift_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let idx = year * 12 + (month as i32 - 1) + delta;
    (idx.div_euclid(12), (idx.rem_euclid(12) + 1) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plan_dates_and_shifts_months() {
        assert_eq!(parse_date("2026-12-25"), Some((2026, 12, 25)));
        assert_eq!(parse_date("bad"), None);
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
    }
}
