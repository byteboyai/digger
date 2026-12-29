//! 用量面板的 Git 统计接缝(`dozer_panel_usage::adapter::GitStatsProvider`)。
//!
//! 语义与 Dozer 的 `DoGitStats` 一致:非 git 目录和任何读取错误都记 0 / 空。提交按
//! 本机时区分桶,与同一张图里的会话数据同一套日历。

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::Path;

use dozer_panel_usage::adapter::{GitStatsError, GitStatsProvider, GitSummary};

/// 包 `bytegit::Repo`;缓存以仓库 HEAD 为键,必须跨面板激活存活。
#[derive(Default)]
pub struct DiggerGitStats {
    cache: dozer_git_runtime::StatsCache,
}

/// 影响统计结果的小型版本指纹:历史边界(shallow / grafts / alternates / replace)与配置。
fn stats_fingerprint(identity: &bytegit::RepoIdentity) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let paths = [
        identity.common_dir().join("shallow"),
        identity.common_dir().join("info/grafts"),
        identity.common_dir().join("objects/info/alternates"),
        identity.common_dir().join("refs/replace"),
        identity.common_dir().join("config"),
        identity.git_dir().join("config.worktree"),
    ];
    for path in paths {
        path.hash(&mut hasher);
        if let Ok(meta) = std::fs::metadata(&path) {
            meta.len().hash(&mut hasher);
            if let Ok(modified) = meta.modified()
                && let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH)
            {
                since.as_nanos().hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

impl GitStatsProvider for DiggerGitStats {
    fn commit_count(&self, project_path: &Path) -> u64 {
        // `discover` 兼容项目路径是仓库子目录的情况。
        bytegit::Repo::discover(project_path)
            .ok()
            .and_then(|repo| repo.commit_count().ok())
            .unwrap_or(0)
    }

    fn commits_by_day(&self, project_path: &Path) -> BTreeMap<i64, u64> {
        bytegit::Repo::discover(project_path)
            .ok()
            .and_then(|repo| {
                repo.commit_count_by_day_with(dozer_panel_usage::day_index_from_secs)
                    .ok()
            })
            .unwrap_or_default()
    }

    /// 一次日桶遍历后求和,按 HEAD 缓存。
    fn summary(&self, project_path: &Path) -> Result<GitSummary, GitStatsError> {
        let Ok(repo) = bytegit::Repo::discover(project_path) else {
            return Ok(GitSummary::default());
        };
        let Ok(identity) = repo.identity() else {
            return Ok(GitSummary::default());
        };
        let Ok(workspace_key) = identity.workspace_key() else {
            return Ok(GitSummary::default());
        };
        let key = dozer_git_runtime::StatsKey {
            workspace_key,
            head: repo.head().ok().and_then(|head| head.commit),
            fingerprint: stats_fingerprint(&identity),
        };
        if let Some(cached) = self.cache.get(&key) {
            return Ok(GitSummary {
                total: cached.total,
                by_day: cached.by_day,
            });
        }
        let by_day = repo
            .commit_count_by_day_with(dozer_panel_usage::day_index_from_secs)
            .unwrap_or_default();
        let total = by_day.values().sum();
        self.cache.insert(
            key,
            dozer_git_runtime::CommitStats {
                total,
                by_day: by_day.clone(),
            },
        );
        Ok(GitSummary { total, by_day })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str], at: i64) {
        let date = format!("@{at} +0000");
        let status = Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    /// 在 `dir` 建仓库(已是仓库则沿用)并做一个提交时间为 `at` 的空提交。
    pub(crate) fn commit_at(dir: &Path, at: i64) {
        if !dir.join(".git").exists() {
            git(dir, &["init", "-q"], at);
        }
        git(dir, &["commit", "-q", "--allow-empty", "-m", "c"], at);
    }

    #[test]
    fn a_directory_outside_any_repository_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let stats = DiggerGitStats::default();
        assert_eq!(stats.commit_count(dir.path()), 0);
        assert!(stats.commits_by_day(dir.path()).is_empty());
        assert_eq!(stats.summary(dir.path()).unwrap(), GitSummary::default());
    }

    #[test]
    fn a_subdirectory_counts_the_repository_and_the_cache_follows_new_commits() {
        let repo = tempfile::tempdir().unwrap();
        commit_at(repo.path(), 1_704_139_200);
        let sub = repo.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let stats = DiggerGitStats::default();
        assert_eq!(stats.summary(&sub).unwrap().total, 1);
        assert_eq!(stats.commit_count(&sub), 1);
        commit_at(repo.path(), 1_704_225_600);
        let summary = stats.summary(&sub).unwrap();
        assert_eq!(summary.total, 2);
        assert_eq!(summary.by_day, stats.commits_by_day(&sub));
        assert_eq!(summary.by_day.len(), 2);
    }
}
