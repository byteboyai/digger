//! Digger 产品数据根:委托给 `digger-paths`(S6a)。
//!
//! 本模块保留对外函数名(`config_dir` / `state_dir` / `shell_path` / `bytehost_root` 等),
//! 实际实现全部由 `digger-paths` 提供。`PROJECTS_DB_FILE` 在 Task 8 改为 `digger.db`。

/// 界面缩放(Ctrl+加减)落盘位置,放在配置目录里,与主题等并列。
pub fn ui_scale_path() -> std::path::PathBuf {
    config_dir().join("ui_scale.json")
}

/// 写作台的视图偏好(源码 / 预览、标题大纲);全局一份,与主题 / 语言并列。
pub fn writing_view_path() -> std::path::PathBuf {
    config_dir().join("writing_view.json")
}

pub use digger_paths::{
    PROJECT_TABS_FILE, PROJECTS_DB_FILE, bytehost_root, color_theme_path, config_dir,
    ensure_data_root, shell_path, state_dir, usage_db_path, usage_ledger_path,
};
