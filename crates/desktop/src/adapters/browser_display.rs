//! 浏览器面板的展示接缝:库的视图反过来要的页签、分隔条和区域样式,用 Digger 的令牌与 byteui 部件给。
//!
//! Digger 的收藏夹侧栏分隔条 v1 不可拖(固定比例):库把"开始拖"的消息交给宿主,而 Digger 的壳没有对应的
//! 拖拽通路,所以这里只画一条静态竖线,`on_drag` 不接。页签栏由库内的 byteui `TabBar` 绘制,宿主不再提供页签。
use dozer_panel_browser::{BrowserDisplay, BrowserRegion};
use iced::Element;

pub struct DiggerBrowserDisplay;

impl BrowserDisplay for DiggerBrowserDisplay {
    fn region(&self) -> BrowserRegion {
        let style = super::conversations_display::review_pane_style();
        BrowserRegion {
            background: style.background,
            padding: style.padding,
            gap: style.gap,
        }
    }

    fn locale(&self) -> &str {
        crate::settings::language::code()
    }

    fn line_height_factor(&self) -> f32 {
        // 与预览 / 文件树同一行距。
        1.2
    }

    fn tab_divider<'a, M: 'a>(&self) -> Element<'a, M, iced::Theme, iced::Renderer> {
        byteui::layout::divider::horizontal()
    }

    fn bookmarks_divider<'a, M: Clone + 'a>(
        &self,
        _on_drag: M,
    ) -> Element<'a, M, iced::Theme, iced::Renderer> {
        byteui::layout::divider::vertical()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 区域样式取自 Digger 的面板令牌(与会话 / 预览面板同一份),不是库或 Dozer 的。
    #[test]
    fn region_projection_uses_digger_tokens() {
        let style = super::super::conversations_display::review_pane_style();
        let region = DiggerBrowserDisplay.region();
        assert_eq!(region.padding, style.padding);
        assert_eq!(region.gap, style.gap);
        assert_eq!(region.background, style.background);
        assert_eq!(
            region.background,
            Some(byteui::theme::color::current().panel)
        );
        assert_eq!(
            DiggerBrowserDisplay.locale(),
            crate::settings::language::code()
        );
    }
}
