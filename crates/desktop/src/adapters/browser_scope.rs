//! 浏览器适配层的作用域:项目浏览器与首页全局浏览器共用同一套面板状态机,
//! 只是状态表的键不同。项目范围带项目 id(收藏夹 / 历史 / 页签按项目存),
//! 首页范围没有项目(`None`),只读全局收藏夹、不记项目历史。

/// 首页全局浏览器的初始网址(每次启动从它开始;页签不落盘)。
pub const HOME_URL: &str = "https://byteboy.ai";

/// 浏览器面板的一份状态属于谁。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserScope {
    /// 某个项目的浏览器(原来的行为)。
    Project(i64),
    /// 首页顶栏 home 图标进入的全局浏览器。
    Home,
}

impl BrowserScope {
    /// 交给浏览器库的项目 id:首页范围给 `None`(库只读全局收藏夹、不记历史)。
    pub fn project_id(self) -> Option<i64> {
        match self {
            Self::Project(id) => Some(id),
            Self::Home => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_project_scope_has_a_project_id() {
        assert_eq!(BrowserScope::Project(7).project_id(), Some(7));
        assert_eq!(BrowserScope::Home.project_id(), None);
    }

    #[test]
    fn home_and_projects_are_distinct_hash_keys() {
        let mut m = std::collections::HashMap::new();
        m.insert(BrowserScope::Home, 1);
        m.insert(BrowserScope::Project(0), 2);
        assert_eq!(m.len(), 2);
    }
}
