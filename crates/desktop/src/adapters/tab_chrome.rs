//! 预览页签栏的 **Digger 部件**(S5b-2 P4 Task 6)。
//!
//! 页签本体现在由库里的 byteui `TabBar` 画(悬停、拖拽、滚动都在控件里),溢出入口与溢出下拉的渲染
//! 在 `byteui::interaction::panel_tabs`(与 Dozer 共用)。本文件只剩 Digger 自己的接线:
//!
//! - 不带 Dozer 的悬停动画表:Digger 的 D2 约定是「无 hover 动画」,溢出入口的 `hover_t` 恒传 0
//!   (见 [`crate::adapters::preview_display`])。
//! - 这里只画溢出入口 / 下拉与模式按钮,不参与任何宽度决策。
//! - 预览模式切换按钮 [`mode_button`] 是 Digger 自己的(Dozer 的同类按钮依赖 Dozer 国际化)。
//!
//! 提示气泡现在是 byteui 的统一样式(PANEL 底、描边圆角 6、CREAM 12px),与 Dozer 一致;原先这里
//! 用的是 `container::rounded_box`,外观不同。

use byteui::interaction::icons;
use byteui::interaction::panel_tabs::{self, TabOverflowEntry, TabOverflowMenuArgs};
use iced_widget::core::Element;

/// 溢出下拉入口:`ChevronsDown` 标准图标按钮。页签组非空时总显示(即使当前没有横向溢出,下拉也列出整组
/// 页签);空组返回 `None`。
pub fn overflow_button<'a, M: Clone + 'a>(
    tab_count: usize,
    hover_t: f32,
    on_press: M,
    on_hover: impl Fn(bool) -> M + 'a,
) -> Option<Element<'a, M, iced_widget::Theme, iced_renderer::Renderer>> {
    panel_tabs::tab_overflow_button(tab_count, hover_t, on_press, on_hover)
}

/// 页签栏右侧的模式切换按钮(预览/代码、网格/原文、树/文本三种)。
pub fn mode_button<'a, M: Clone + 'a>(
    kind: icons::IconKind,
    tooltip: impl Into<std::borrow::Cow<'a, str>>,
    hover_t: f32,
    on_press: M,
    on_hover: impl Fn(bool) -> M + 'a,
) -> Element<'a, M, iced_widget::Theme, iced_renderer::Renderer> {
    icons::icon_button_entry(
        kind,
        byteui::theme::icon_size::row(),
        false,
        false,
        hover_t,
        false,
        byteui::theme::icon_size::row() + 6.0,
        true,
        on_press,
        on_hover,
        tooltip,
    )
}

/// 溢出下拉的一行(对应组里某个页签)。
pub struct OverflowEntry {
    pub index: usize,
    pub title: String,
    pub active: bool,
    /// `Blank` 占位(fallback 页)固定存在、不可关闭,这一行不画 ×。
    pub closable: bool,
    pub hover_t: f32,
}

/// 溢出下拉:每行一个页签,选中行标题前画 CREAM 的 `>`(未选中行留空,文字左对齐);关闭 × 恒可点
/// (下拉本就是"主动点开来看"的场景)。返回的元素带一层全窗透明遮罩接「点外部关闭」,调用方必须把它
/// 提到视图顶层 `stack` 里(锚点与窗口尺寸都是全窗坐标)。渲染委托给 byteui 的 `tab_overflow_menu`。
pub fn overflow_menu<'a, M, FSel, FClose, FRH>(
    entries: Vec<OverflowEntry>,
    anchor: (f32, f32),
    window_size: (f32, f32),
    on_select: FSel,
    on_close: FClose,
    on_dismiss: M,
    on_row_hover: FRH,
) -> Element<'a, M, iced_widget::Theme, iced_renderer::Renderer>
where
    M: Clone + 'a,
    FSel: Fn(usize) -> M + 'a,
    FClose: Fn(usize) -> M + 'a,
    FRH: Fn(usize, bool) -> M + 'a,
{
    panel_tabs::tab_overflow_menu(TabOverflowMenuArgs {
        entries: entries
            .into_iter()
            .map(|e| TabOverflowEntry {
                index: e.index,
                prefix: None,
                title: e.title,
                active: e.active,
                closable: e.closable,
                hover_t: e.hover_t,
            })
            .collect(),
        anchor,
        window_size,
        on_select,
        on_close,
        on_dismiss,
        on_row_hover,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_entries_mark_the_blank_tab_as_not_closable() {
        // `closable` 由库的 `OverflowEntry` 原样带过来;这里钉住 Digger 的
        // 下拉行数据形状:Blank 占位是第 0 项且不画 ×。
        let entries = [
            OverflowEntry {
                index: 0,
                title: String::new(),
                active: false,
                closable: false,
                hover_t: 0.0,
            },
            OverflowEntry {
                index: 1,
                title: "a.rs".to_string(),
                active: true,
                closable: true,
                hover_t: 0.0,
            },
        ];
        assert!(!entries[0].closable);
        assert!(entries[1].closable);
        // 空组不出溢出入口;非空组出。
        assert!(
            overflow_button::<bytehost_chrome::ShellMsg>(
                0,
                0.0,
                bytehost_chrome::ShellMsg::Noop,
                |_| bytehost_chrome::ShellMsg::Noop,
            )
            .is_none()
        );
        assert!(
            overflow_button::<bytehost_chrome::ShellMsg>(
                1,
                0.0,
                bytehost_chrome::ShellMsg::Noop,
                |_| bytehost_chrome::ShellMsg::Noop,
            )
            .is_some()
        );
    }
}
