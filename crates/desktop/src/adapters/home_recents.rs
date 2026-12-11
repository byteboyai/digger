//! 首页"最近"的跨项目取数:每个项目取 git 状态里的普通文件,合并按修改时间倒序,
//! 取前 4;会话走会话服务,合并按最后时间倒序,取前 3(与 Dozer 同口径)。
//!
//! 纯 IO 内核,不碰 iced / 产品壳:方便 headless 测试,也把阻塞的 git / 文件系统
//! 访问放进 `spawn_blocking`。

use std::path::PathBuf;
use std::sync::Arc;

#[cfg(test)]
use std::path::Path;

use dozer_model::{ConversationMeta, ProjectInfo};
use dozer_services::ConversationService;

/// 首页"最近的文件"最多几条。
pub const RECENT_FILES: usize = 4;
/// 首页"最近的会话"最多几条。
pub const RECENT_CONVERSATIONS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct HomeRecentFile {
    pub project_id: i64,
    pub path: PathBuf,
    pub project_name: String,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HomeRecentConversation {
    pub project_id: i64,
    pub project_name: String,
    pub meta: ConversationMeta,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HomeRecents {
    pub files: Vec<HomeRecentFile>,
    pub conversations: Vec<HomeRecentConversation>,
}

/// 取给定项目的最近文件与会话。会话服务失败只丢会话,文件照常返回。
pub async fn load_home_recents(
    conversations: Arc<dyn ConversationService>,
    projects: &[ProjectInfo],
) -> HomeRecents {
    let projects_owned = projects.to_vec();
    let files = tokio::task::spawn_blocking(move || {
        let mut files = Vec::new();
        for project in &projects_owned {
            let cwd = PathBuf::from(&project.path);
            // 只看项目子树;同仓库的其它项目各自保留关联。
            for (path, status) in dozer_panel_files::git_status::file_statuses(&cwd) {
                if status.ignored {
                    continue; // 忽略目录 / 文件的 mtime 不能冒充"最近文件"
                }
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue; // 路径已在磁盘消失(用户手动删了),静默跳过
                };
                if !meta.is_file() {
                    continue; // 只收普通文件
                }
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                files.push(HomeRecentFile {
                    project_id: project.id,
                    path,
                    project_name: project.name.clone(),
                    modified_ms,
                });
            }
        }
        files
    })
    .await
    .unwrap_or_default();
    let mut files = files;
    files.sort_by_key(|file| std::cmp::Reverse(file.modified_ms));
    files.truncate(RECENT_FILES);

    let mut recent = Vec::new();
    for project in projects {
        let cwd = PathBuf::from(&project.path);
        let cwd = cwd.to_string_lossy().into_owned();
        if let Ok(rows) = conversations
            .list_conversations_with_summaries(cwd, None, 50, 0)
            .await
        {
            for row in rows {
                recent.push(HomeRecentConversation {
                    project_id: project.id,
                    project_name: project.name.clone(),
                    meta: ConversationMeta::from_summary(&row.0),
                });
            }
        }
    }
    recent.sort_by_key(|row| std::cmp::Reverse(row.meta.modified_ms));
    recent.truncate(RECENT_CONVERSATIONS);

    HomeRecents {
        files,
        conversations: recent,
    }
}

/// 首页"最近"只取最近 5 个项目(按 `updated_ms` 倒序),与 Dozer 一致。
pub fn recent_projects_for_home(projects: &[ProjectInfo]) -> Vec<ProjectInfo> {
    let mut sorted = projects.to_vec();
    sorted.sort_by_key(|project| std::cmp::Reverse(project.updated_ms));
    sorted.truncate(5);
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;
    use dozer_model::{AgentKind, ConversationSummary};
    use dozer_services::{BoxFuture, ConversationRows, ServiceError};

    struct FakeConversations {
        rows: Vec<(String, Vec<ConversationSummary>)>,
        fail: bool,
    }

    impl ConversationService for FakeConversations {
        fn get_conversation_turns(
            &self,
            _: String,
            _: i64,
            _: u32,
        ) -> BoxFuture<'_, Result<Vec<dozer_model::TurnRecord>, ServiceError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn list_conversations_with_summaries(
            &self,
            cwd: String,
            _: Option<AgentKind>,
            _: u32,
            _: u32,
        ) -> BoxFuture<'_, Result<ConversationRows, ServiceError>> {
            let fail = self.fail;
            let rows = self
                .rows
                .iter()
                .find(|(path, _)| *path == cwd)
                .map(|(_, rows)| rows.clone())
                .unwrap_or_default();
            Box::pin(async move {
                if fail {
                    Err(ServiceError::new(
                        dozer_services::ServiceErrorKind::Unavailable,
                        "test",
                    ))
                } else {
                    Ok(rows.into_iter().map(|row| (row, None)).collect())
                }
            })
        }
    }

    fn conversations(
        rows: Vec<(String, Vec<ConversationSummary>)>,
        fail: bool,
    ) -> Arc<dyn ConversationService> {
        Arc::new(FakeConversations { rows, fail })
    }

    fn project(id: i64, path: &Path, updated: u64) -> ProjectInfo {
        ProjectInfo {
            id,
            path: path.to_string_lossy().into_owned(),
            name: format!("p{id}"),
            last_active_ms: updated,
            created_ms: updated,
            updated_ms: updated,
        }
    }

    fn summary(id: &str, last_ts: u64) -> ConversationSummary {
        ConversationSummary {
            conversation_id: id.into(),
            agent: AgentKind::Claude,
            file_path: format!("/tmp/{id}.jsonl"),
            title: format!("title {id}"),
            first_ts: 0,
            last_ts,
            turn_count: 1,
        }
    }

    fn git_repo(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "digger-home-recents-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .expect("git init");
        dir
    }

    #[tokio::test]
    async fn no_projects_gives_empty_recents() {
        let recents = load_home_recents(conversations(vec![], false), &[]).await;
        assert!(recents.files.is_empty() && recents.conversations.is_empty());
    }

    #[tokio::test]
    async fn files_from_all_projects_are_merged_newest_first_and_capped_at_four() {
        let a = git_repo("files-a");
        let b = git_repo("files-b");
        std::fs::write(a.join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(a.join("ignored.txt"), "x").unwrap();
        std::fs::write(a.join("gone.txt"), "x").unwrap();
        std::process::Command::new("git")
            .args(["add", "gone.txt"])
            .current_dir(&a)
            .status()
            .unwrap();
        std::fs::remove_file(a.join("gone.txt")).unwrap();
        for (dir, names) in [
            (&a, ["a1.txt", "a2.txt", "a3.txt"]),
            (&b, ["b1.txt", "b2.txt", "b3.txt"]),
        ] {
            for name in names {
                std::fs::write(dir.join(name), name).unwrap();
                // 让 mtime 有先后,排序断言才有意义。
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let projects = [project(1, &a, 2), project(2, &b, 1)];
        let recents = load_home_recents(conversations(vec![], false), &projects).await;
        assert_eq!(recents.files.len(), RECENT_FILES);
        assert!(
            recents
                .files
                .windows(2)
                .all(|pair| pair[0].modified_ms >= pair[1].modified_ms),
            "按修改时间倒序"
        );
        for file in &recents.files {
            let name = file.path.file_name().unwrap().to_string_lossy();
            assert_ne!(name, "ignored.txt", "ignored 文件不出现");
            assert_ne!(name, "gone.txt", "已消失的路径不出现");
        }
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[tokio::test]
    async fn conversations_are_merged_newest_first_and_capped_at_three() {
        let projects = [
            project(1, Path::new("/tmp/a"), 2),
            project(2, Path::new("/tmp/b"), 1),
        ];
        let service = conversations(
            vec![
                ("/tmp/a".into(), vec![summary("a1", 10), summary("a2", 30)]),
                ("/tmp/b".into(), vec![summary("b1", 20), summary("b2", 40)]),
            ],
            false,
        );
        let recents = load_home_recents(service, &projects).await;
        assert_eq!(recents.conversations.len(), RECENT_CONVERSATIONS);
        assert_eq!(
            recents
                .conversations
                .iter()
                .map(|row| row.meta.title.as_str())
                .collect::<Vec<_>>(),
            ["title b2", "title a2", "title b1"]
        );
    }

    #[tokio::test]
    async fn a_failing_conversation_service_still_returns_the_files() {
        let dir = git_repo("fail");
        std::fs::write(dir.join("one.txt"), "x").unwrap();
        let projects = [project(1, &dir, 1)];
        let recents = load_home_recents(conversations(vec![], true), &projects).await;
        assert!(recents.conversations.is_empty());
        assert_eq!(recents.files.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_five_latest_projects_are_used_and_sorted_by_updated_time() {
        let projects: Vec<_> = (1..=8)
            .map(|id| project(id, Path::new("/tmp/x"), id as u64))
            .collect();
        let picked = recent_projects_for_home(&projects);
        assert_eq!(picked.len(), 5);
        assert_eq!(
            picked.iter().map(|p| p.id).collect::<Vec<_>>(),
            [8, 7, 6, 5, 4]
        );
    }
}
