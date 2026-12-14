//! 移动文稿的镜像文件。文件改名和库里的路径不能放进一个事务,所以先记日志:
//! 中途崩溃后,[`WritingStore::recover_moves`] 让文稿落到“完全在旧路径”或“完全在新路径”之一,
//! 判断不了时两个文件都保留并说明。任何一步都不覆盖已有文件。

use std::path::Path;

use dozer_file_io::ProjectRoot;
use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::mirror::{current_file_digest, walk_parent_dirs};
use super::store::{
    PROJECT_DB_RELATIVE, WritingStore, bump_project_revision, document_by_id, lock, now_ms,
    sql_error,
};
use super::types::{Document, DocumentId, MoveBlock, WritingError, validate_relative_path};

/// 已写进日志、还没完成的一次移动。
#[derive(Debug, Clone)]
pub(super) struct PendingMove {
    document: DocumentId,
    from: String,
    to: String,
    digest: String,
}

fn blocked(reason: MoveBlock) -> WritingError {
    WritingError::MoveBlocked(reason)
}

fn path_error(error: super::mirror::MirrorError) -> WritingError {
    match error {
        super::mirror::MirrorError::InvalidPath(reason) => WritingError::InvalidPath(reason),
        other => WritingError::Unavailable(other.to_string()),
    }
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let identity = |p: &Path| {
        std::fs::symlink_metadata(p)
            .map(|m| (m.dev(), m.ino()))
            .ok()
    };
    identity(a).is_some() && identity(a) == identity(b)
}

#[cfg(not(unix))]
fn same_file(_: &Path, _: &Path) -> bool {
    false
}

impl WritingStore {
    /// 与镜像 worker 互斥:移动进行中不写任何镜像。
    fn mirror_lock(&self) -> Result<dozer_file_io::lock::WriteLock, WritingError> {
        dozer_file_io::lock::WriteLock::acquire(
            &self.root.join(".digger/locks"),
            &self.root.join(PROJECT_DB_RELATIVE),
            std::time::Duration::from_secs(5),
        )
        .map_err(|error| WritingError::Unavailable(error.to_string()))
    }

    fn project_files(&self) -> Result<ProjectRoot, WritingError> {
        ProjectRoot::open(&self.root)
            .map_err(|error| WritingError::Unavailable(format!("打开项目根失败: {error}")))
    }

    /// 把文稿的文件移到项目内的另一个相对路径。前提:正文已同步、文件没有被外部改过、目标空着。
    pub fn move_file(&self, id: &DocumentId, to: &str) -> Result<Document, WritingError> {
        let _lock = self.mirror_lock()?;
        if let Some(pending) = self.begin_move(id, to)? {
            if let Err(error) = self.perform_move(&pending) {
                self.abandon_move(&pending)?;
                return Err(error);
            }
            self.finish_move(&pending)?;
        }
        Ok(self.load(id)?.document)
    }

    /// 检查前提并写日志。返回 `None` 表示没有文件要动(路径没变,或用户已在外面挪好、这里只认领)。
    pub(super) fn begin_move(
        &self,
        id: &DocumentId,
        to: &str,
    ) -> Result<Option<PendingMove>, WritingError> {
        let to = validate_relative_path(to)?;
        let root = self.project_files()?;
        walk_parent_dirs(&root, &to, false).map_err(path_error)?;
        let (from, digest, unsynced, conflicted, taken) = {
            let conn = lock(&self.conn)?;
            let document = document_by_id(&conn, id)?
                .ok_or_else(|| WritingError::NotFound(format!("文稿 {}", id.as_str())))?;
            if document.relative_path == to {
                return Ok(None);
            }
            let digest: Option<String> = conn
                .query_row(
                    "SELECT mirror_digest FROM documents WHERE id=?1",
                    params![id.as_str()],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            let count = |state: &str| -> Result<i64, WritingError> {
                conn.query_row(
                    &format!("SELECT COUNT(*) FROM outbox WHERE document_id=?1 AND {state}"),
                    params![id.as_str()],
                    |row| row.get(0),
                )
                .map_err(sql_error)
            };
            let taken = conn
                .query_row(
                    "SELECT 1 FROM documents WHERE relative_path=?1",
                    params![to],
                    |_| Ok(()),
                )
                .optional()
                .map_err(sql_error)?
                .is_some();
            (
                document.relative_path,
                digest,
                count("state<>'synced'")? > 0,
                count("state='blocked'")? > 0,
                taken,
            )
        };
        if conflicted {
            return Err(blocked(MoveBlock::ExternalChange));
        }
        let Some(digest) = digest.filter(|_| !unsynced) else {
            return Err(blocked(MoveBlock::Unsynced));
        };
        if taken {
            return Err(blocked(MoveBlock::TargetExists));
        }
        let pending = PendingMove {
            document: id.clone(),
            from,
            to,
            digest,
        };
        let source = current_file_digest(&root, &pending.from).map_err(path_error)?;
        if exists(&root.canonical_path().join(&pending.to)) {
            let target = current_file_digest(&root, &pending.to).map_err(path_error)?;
            if source.is_none() && target.as_deref() == Some(pending.digest.as_str()) {
                self.finish_move(&pending)?;
                return Ok(None);
            }
            return Err(blocked(MoveBlock::TargetExists));
        }
        if source.as_deref() != Some(pending.digest.as_str()) {
            return Err(blocked(MoveBlock::ExternalChange));
        }
        let conn = lock(&self.conn)?;
        conn.execute(
            "INSERT OR REPLACE INTO moves(document_id,from_path,to_path,digest,created_ms)
             VALUES (?1,?2,?3,?4,?5)",
            params![
                pending.document.as_str(),
                pending.from,
                pending.to,
                pending.digest,
                now_ms()
            ],
        )
        .map_err(sql_error)?;
        Ok(Some(pending))
    }

    /// 改名文件。先建硬链接(目标已存在即失败),再删旧名,所以永远不会覆盖。
    pub(super) fn perform_move(&self, pending: &PendingMove) -> Result<(), WritingError> {
        let root = self.project_files()?;
        walk_parent_dirs(&root, &pending.to, true).map_err(path_error)?;
        let from = root.canonical_path().join(&pending.from);
        let to = root.canonical_path().join(&pending.to);
        std::fs::hard_link(&from, &to).map_err(|error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => blocked(MoveBlock::TargetExists),
            _ => WritingError::Unavailable(format!("移动文件失败: {error}")),
        })?;
        std::fs::remove_file(&from)
            .map_err(|error| WritingError::Unavailable(format!("移除旧文件失败: {error}")))
    }

    /// 移动没做成:撤掉可能留下的第二个名字和日志。
    fn abandon_move(&self, pending: &PendingMove) -> Result<(), WritingError> {
        let from = self.root.join(&pending.from);
        let to = self.root.join(&pending.to);
        if same_file(&from, &to) {
            std::fs::remove_file(&to).map_err(|e| WritingError::Unavailable(e.to_string()))?;
        }
        self.drop_journal(&pending.document)
    }

    fn drop_journal(&self, document: &DocumentId) -> Result<(), WritingError> {
        let conn = lock(&self.conn)?;
        conn.execute(
            "DELETE FROM moves WHERE document_id=?1",
            params![document.as_str()],
        )
        .map_err(sql_error)?;
        Ok(())
    }

    /// 一个事务里改库内路径、改尚未写出的 Outbox 行、清日志。
    pub(super) fn finish_move(&self, pending: &PendingMove) -> Result<(), WritingError> {
        let mut conn = lock(&self.conn)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        tx.execute(
            "UPDATE documents SET relative_path=?2 WHERE id=?1",
            params![pending.document.as_str(), pending.to],
        )
        .map_err(sql_error)?;
        tx.execute(
            "UPDATE outbox SET relative_path=?2 WHERE document_id=?1 AND state<>'synced'",
            params![pending.document.as_str(), pending.to],
        )
        .map_err(sql_error)?;
        tx.execute(
            "DELETE FROM moves WHERE document_id=?1",
            params![pending.document.as_str()],
        )
        .map_err(sql_error)?;
        bump_project_revision(&tx)?;
        tx.commit().map_err(sql_error)
    }

    fn pending_moves(&self) -> Result<Vec<PendingMove>, WritingError> {
        let conn = lock(&self.conn)?;
        let mut stmt = conn
            .prepare("SELECT document_id,from_path,to_path,digest FROM moves ORDER BY created_ms")
            .map_err(sql_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(PendingMove {
                    document: DocumentId(row.get(0)?),
                    from: row.get(1)?,
                    to: row.get(2)?,
                    digest: row.get(3)?,
                })
            })
            .map_err(sql_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql_error)
    }

    /// 收拾上次中断的移动。返回值是需要用户处理的说明;空表示全部收拾干净。
    pub fn recover_moves(&self) -> Result<Vec<String>, WritingError> {
        self.verify_instance()?;
        if self.pending_moves()?.is_empty() {
            return Ok(Vec::new());
        }
        let _lock = self.mirror_lock()?;
        let root = self.project_files()?;
        let mut notes = Vec::new();
        for pending in self.pending_moves()? {
            let from = root.canonical_path().join(&pending.from);
            let to = root.canonical_path().join(&pending.to);
            // 崩在建链接和删旧名之间:两个名字是同一个文件,删旧名即可。
            if same_file(&from, &to) {
                std::fs::remove_file(&from)
                    .map_err(|e| WritingError::Unavailable(e.to_string()))?;
            }
            let at_target = !exists(&from)
                && current_file_digest(&root, &pending.to)
                    .is_ok_and(|found| found.as_deref() == Some(pending.digest.as_str()));
            if at_target {
                self.finish_move(&pending)?;
            } else if exists(&from) && !exists(&to) {
                self.drop_journal(&pending.document)?;
            } else {
                notes.push(format!(
                    "上次移动文件没有完成:请核对 {} 和 {},两处都没有改动",
                    pending.from, pending.to
                ));
            }
        }
        Ok(notes)
    }
}
