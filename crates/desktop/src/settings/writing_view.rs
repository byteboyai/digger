//! 写作台的视图偏好:源码 / 预览、标题大纲。
//!
//! 偏好是**全局**的(不按文稿、不按项目),宿主是唯一权威:页面只表达意图,状态由宿主下发。
//! 读写沿用语言偏好的方式(缺失 = 默认值,损坏 / 不可写 = 报错并由调用方回退 + 显示)。

use std::path::Path;

use serde::{Deserialize, Serialize};

/// 视图偏好。默认 Live 预览、不显示大纲、显示文稿侧栏。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewPrefs {
    #[serde(default)]
    pub source: bool,
    #[serde(default)]
    pub outline: bool,
    /// 左侧文稿栏;默认展开(旧偏好文件没有这一项时也是)。
    #[serde(default = "shown")]
    pub sidebar: bool,
}

fn shown() -> bool {
    true
}

impl Default for ViewPrefs {
    fn default() -> Self {
        Self {
            source: false,
            outline: false,
            sidebar: true,
        }
    }
}

/// 读取偏好。文件不存在时返回 `Ok(None)`(沿用默认值);损坏 / 读不了时返回错误,
/// 由调用方回到默认值并显示提示。
pub fn load_from(path: &Path) -> Result<Option<ViewPrefs>, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("could not read {}: {e}", path.display())),
    };
    serde_json::from_str::<ViewPrefs>(&raw)
        .map(Some)
        .map_err(|e| format!("could not parse {}: {e}", path.display()))
}

/// 写入偏好。父目录不存在时创建;先写临时文件再改名,避免半截文件。
pub fn save_to(path: &Path, prefs: ViewPrefs) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    }
    let json = serde_json::to_vec_pretty(&prefs)
        .map_err(|e| format!("could not serialize writing view: {e}"))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, json)
        .map_err(|e| format!("could not write {}: {e}", temporary.display()))?;
    std::fs::rename(&temporary, path)
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_the_default_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/writing_view.json");
        assert_eq!(load_from(&path), Ok(None));
        for prefs in [
            ViewPrefs::default(),
            ViewPrefs {
                source: true,
                outline: false,
                sidebar: true,
            },
            ViewPrefs {
                source: false,
                outline: true,
                sidebar: false,
            },
            ViewPrefs {
                source: true,
                outline: true,
                sidebar: false,
            },
        ] {
            save_to(&path, prefs).unwrap();
            assert_eq!(load_from(&path), Ok(Some(prefs)));
            assert!(!path.with_extension("json.tmp").exists());
        }
    }

    #[test]
    fn a_corrupt_file_is_an_error_and_a_failed_save_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("writing_view.json");
        std::fs::write(&path, "{").unwrap();
        assert!(load_from(&path).is_err());
        let blocked = dir.path().join("blocked");
        std::fs::write(&blocked, "not a directory").unwrap();
        assert!(save_to(&blocked.join("writing_view.json"), ViewPrefs::default()).is_err());
    }

    #[test]
    fn a_preference_file_from_before_the_sidebar_keeps_it_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("writing_view.json");
        std::fs::write(&path, r#"{"source":true,"outline":false}"#).unwrap();
        assert!(load_from(&path).unwrap().unwrap().sidebar);
        assert!(ViewPrefs::default().sidebar);
    }
}
