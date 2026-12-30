//! 任务详情弹窗的取数编排(Digger 侧)。
//!
//! 移植自 Dozer `dozer-app/src/app/todo_execution.rs`:打开弹窗、拉回合、
//! 盯执行状态、算关联链接。状态全部存在库的 `WorkspaceState` 里,这里只负责
//! 后台任务的 spawn 与结果回收。与 Dozer 的两点不同:
//!
//! - 库的 `Message` 没有回合/执行结果变体,这类结果走独立通道
//!   ([`TodoDetailResult`],`boot.rs` 挂成 `Msg::TodoDetail` 回主循环);
//!   链接仍走库的 `Message::DetailLinksLoaded`。
//! - Digger 没有 Git Log 面板,链接里的提交不可打开(`restrict(false, true)`);
//!   会话可以在会话面板打开。
//!
//! 读失败没有 Toast(spec Q4):回合/链接读失败落 stderr,弹窗显示空态。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dozer_model::{
    AgentKind, RuntimeCapabilities, TaskExecutionInfo, TaskExecutionStatus, TurnRecord,
};
use dozer_panel_todo::{Message, detail_file, detail_links};
use dozer_services::BoxFuture;

use super::todo::{TodoEffect, TodoPanel};

/// 执行状态轮询间隔,与 Dozer `todo_detail_fetch` 同值。
const EXECUTION_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// 详情弹窗需要的守护进程能力。返回 `'static` future:调用方会把它们
/// move 进 spawn 的后台任务里执行。
pub trait DetailBackend: Send + Sync + 'static {
    fn runtime_capabilities(&self) -> BoxFuture<'static, Result<RuntimeCapabilities, String>>;
    fn get_execution(
        &self,
        todo_id: i64,
    ) -> BoxFuture<'static, Result<Option<TaskExecutionInfo>, String>>;
    fn get_turns(&self, todo_id: i64) -> BoxFuture<'static, Result<Vec<TurnRecord>, String>>;
    fn start_execution(
        &self,
        todo_id: i64,
        human_reply: Option<String>,
        idempotency_key: Option<String>,
    ) -> BoxFuture<'static, Result<TaskExecutionInfo, String>>;
    fn process_now(
        &self,
        todo_id: i64,
        human_reply: Option<String>,
    ) -> BoxFuture<'static, Result<(), String>>;
}

impl DetailBackend for dozer_client::Client {
    fn runtime_capabilities(&self) -> BoxFuture<'static, Result<RuntimeCapabilities, String>> {
        let client = self.clone();
        Box::pin(async move {
            client
                .runtime_capabilities()
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn get_execution(
        &self,
        todo_id: i64,
    ) -> BoxFuture<'static, Result<Option<TaskExecutionInfo>, String>> {
        let client = self.clone();
        Box::pin(async move {
            client
                .get_todo_execution(todo_id)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn get_turns(&self, todo_id: i64) -> BoxFuture<'static, Result<Vec<TurnRecord>, String>> {
        let client = self.clone();
        Box::pin(async move {
            client
                .get_todo_detail(todo_id)
                .await
                .map(|(_, turns)| turns)
                .map_err(|e| e.to_string())
        })
    }

    fn start_execution(
        &self,
        todo_id: i64,
        human_reply: Option<String>,
        idempotency_key: Option<String>,
    ) -> BoxFuture<'static, Result<TaskExecutionInfo, String>> {
        let client = self.clone();
        Box::pin(async move {
            client
                .start_todo_execution(todo_id, human_reply.as_deref(), idempotency_key.as_deref())
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn process_now(
        &self,
        todo_id: i64,
        human_reply: Option<String>,
    ) -> BoxFuture<'static, Result<(), String>> {
        let client = self.clone();
        Box::pin(async move {
            client
                .process_todo_now(todo_id, human_reply.as_deref())
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}

/// 后台取回的详情数据。项目 + 任务 + nonce 三重校验后才落到状态
/// (与 Dozer 的 `result_project` / 请求令牌守卫同口径)。
#[derive(Debug, Clone)]
pub struct TodoDetailResult {
    pub project_id: i64,
    pub todo_id: i64,
    pub nonce: u64,
    pub kind: DetailData,
}

#[derive(Debug, Clone)]
pub enum DetailData {
    /// `GetTodoDetail` 应答的回合全量。
    Turns(Vec<TurnRecord>),
    /// 执行状态最新值;`Err` 为查询失败(弹窗显示原因)。
    Execution(Result<Option<TaskExecutionInfo>, String>),
}

/// 执行中 = Running / Queued(与 Dozer `todo_detail_fetch` 同判定)。
fn is_active(info: Option<&TaskExecutionInfo>) -> bool {
    info.is_some_and(|i| {
        matches!(
            i.status,
            TaskExecutionStatus::Running | TaskExecutionStatus::Queued
        )
    })
}

impl TodoPanel {
    /// 打开当前项目第 `idx` 行任务的弹窗并开始取数(Dozer `todo_detail_open`)。
    pub fn open_detail(&mut self, idx: usize, group: Vec<i64>, project_dir: &Path) {
        let Some(project_id) = self.current else {
            return;
        };
        let exists = self
            .states
            .get(&project_id)
            .is_some_and(|state| state.items().get(idx).is_some());
        if !exists {
            return;
        }
        self.project_dir = Some(project_dir.to_path_buf());
        let state = self.states.entry(project_id).or_default();
        state.open_detail(idx, Vec::new());
        state.set_detail_group(group);
        self.fetch_detail();
    }

    /// 按任务 id 打开弹窗;列表还没到位时先记下,`Loaded` 后补开
    /// (Dozer `todo_detail_open_by_id`)。
    pub fn open_detail_by_id(&mut self, todo_id: i64, project_dir: &Path) {
        let Some(project_id) = self.current else {
            return;
        };
        let found = self
            .states
            .get(&project_id)
            .and_then(|state| state.items().iter().position(|t| t.id == todo_id));
        if let Some(idx) = found {
            self.open_detail(idx, vec![todo_id], project_dir);
            return;
        }
        self.project_dir = Some(project_dir.to_path_buf());
        let Some(state) = self.states.get_mut(&project_id) else {
            return;
        };
        state.request_open(todo_id);
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let tx = self.tx.clone();
        dozer_panel_todo::request_todos_refresh(
            &state.requests,
            project_id,
            &self.service,
            &handle,
            move |message| {
                let _ = tx.send(message);
            },
        );
    }

    /// 当前项目的弹窗是否开着(产品做模态与 reconcile 用)。
    pub fn detail_open(&self) -> bool {
        self.current_state()
            .is_some_and(|state| state.detail_popup_open())
    }

    /// 应用一条后台详情结果:项目、任务、nonce 任一不符就丢弃。
    pub fn apply_detail(&mut self, result: TodoDetailResult) {
        if Some(result.project_id) != self.current {
            return;
        }
        let Some(state) = self.states.get_mut(&result.project_id) else {
            return;
        };
        if state.detail_nonce != result.nonce || state.detail_open_id() != Some(result.todo_id) {
            return;
        }
        match result.kind {
            DetailData::Turns(turns) => state.replace_detail_turns(turns),
            DetailData::Execution(Ok(info)) => {
                state.detail_processing = is_active(info.as_ref());
                state.detail_execution = info;
                state.detail_execution_error = None;
            }
            DetailData::Execution(Err(error)) => {
                state.detail_processing = false;
                state.detail_execution_error = Some(error);
            }
        }
    }

    /// `Routed::RefreshLinks` 的去重:同一任务还在算就不重发
    /// (Dozer `todo_detail_refresh_links`)。
    pub(crate) fn refresh_detail_links(&mut self) {
        let open_id = self.current_state().and_then(|s| s.detail_open_id());
        let computing = self
            .detail_links_task
            .as_ref()
            .filter(|(_, task)| !task.is_finished())
            .map(|(id, _)| *id);
        if open_id.is_some() && open_id != computing {
            self.fetch_detail_links();
        }
    }

    /// 列表到位后排空"待开弹窗"请求(Dozer `todo_detail_open_pending`)。
    pub(crate) fn open_pending(&mut self, project_id: i64) {
        let Some(state) = self.states.get_mut(&project_id) else {
            return;
        };
        let Some(id) = state.take_open_ready() else {
            return;
        };
        if self.current != Some(project_id) {
            return;
        }
        let Some(idx) = state.items().iter().position(|t| t.id == id) else {
            return;
        };
        let Some(dir) = self.project_dir.clone() else {
            return;
        };
        self.open_detail(idx, vec![id], &dir);
    }

    /// 详情导航后的补拉判断:切成了别的任务就重新取数
    /// (Dozer `todo_detail_navigate` 的后半段)。
    pub(crate) fn refetch_after_navigate(&mut self, before_id: Option<i64>) {
        if self.current_state().and_then(|s| s.detail_open_id()) != before_id {
            self.fetch_detail();
        }
    }

    /// 算弹窗的关联链接(git log / 会话文件),Dozer `todo_detail_fetch_links` 同构。
    fn fetch_detail_links(&mut self) {
        let Some(project_id) = self.current else {
            return;
        };
        let (Some(handle), Some(repo)) = (self.handle.clone(), self.project_dir.clone()) else {
            return;
        };
        let Some(state) = self.states.get(&project_id) else {
            return;
        };
        let Some(item) = state
            .detail_open_idx()
            .and_then(|idx| state.items().get(idx))
        else {
            return;
        };
        let todo_id = item.id;
        let item = item.clone();
        let service = Arc::clone(&self.service);
        let tx = self.tx.clone();
        let task = handle.spawn(async move {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            let query = detail_links::fetch_query(&*service, project_id, &item, now_ms).await;
            let Ok(mut links) =
                tokio::task::spawn_blocking(move || detail_links::collect(&repo, query)).await
            else {
                return;
            };
            // Digger 没有 Git Log 面板:提交引用不可打开;会话可以在会话面板打开。
            links.restrict(false, true);
            let _ = tx.send(Message::DetailLinksLoaded(project_id, todo_id, links));
        });
        self.detail_links_task = Some((todo_id, task));
    }

    /// 打开弹窗后拉链接 + 回合 + 执行状态;执行中时盯到结束
    /// (Dozer `todo_detail_fetch` 移植)。
    fn fetch_detail(&mut self) {
        self.fetch_detail_links();
        let Some(project_id) = self.current else {
            return;
        };
        let Some(state) = self.states.get(&project_id) else {
            return;
        };
        let Some((id, has_conversation, nonce)) = state.detail_open_idx().and_then(|idx| {
            let item = state.items().get(idx)?;
            Some((
                item.id,
                item.assigned_agent.is_some() || item.dispatch_session_id.is_some(),
                state.detail_nonce,
            ))
        }) else {
            return;
        };
        // 没被指派过、也没有派发会话的任务,详情只是看全文,没有回合/执行状态可拉。
        if !has_conversation {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let backend = Arc::clone(&self.detail);
        let tx = self.detail_tx.clone();
        let watch = handle.spawn(async move {
            let send = |kind: DetailData| {
                let _ = tx.send(TodoDetailResult {
                    project_id,
                    todo_id: id,
                    nonce,
                    kind,
                });
            };
            let mut running = false;
            if backend
                .runtime_capabilities()
                .await
                .is_ok_and(|caps| caps.task_execution_state)
            {
                match backend.get_execution(id).await {
                    Ok(info) => {
                        running = is_active(info.as_ref());
                        send(DetailData::Execution(Ok(info)));
                    }
                    Err(error) => send(DetailData::Execution(Err(error))),
                }
            }
            match backend.get_turns(id).await {
                Ok(turns) => send(DetailData::Turns(turns)),
                // 弹窗已经打开(空回合),读取失败时用户只会看到一片空白,落 stderr。
                Err(error) => eprintln!("digger: 任务详情读取失败: {error}"), // cli-output
            }
            while running {
                tokio::time::sleep(EXECUTION_POLL_INTERVAL).await;
                match backend.get_execution(id).await {
                    Ok(info) => {
                        running = is_active(info.as_ref());
                        send(DetailData::Execution(Ok(info)));
                    }
                    Err(error) => {
                        send(DetailData::Execution(Err(error)));
                        break;
                    }
                }
                if !running && let Ok(turns) = backend.get_turns(id).await {
                    send(DetailData::Turns(turns));
                }
            }
        });
        if let Some(state) = self.states.get_mut(&project_id) {
            state.set_detail_watch(watch.abort_handle());
        }
    }

    /// 详情弹窗的「处理」:记下草稿、置处理中,spawn 后端执行,结束后用
    /// 服务端的权威回合列表刷新(Dozer `todo_detail_process` 移植)。
    /// 返回是否真的发起了(弹窗没开 / 没有运行时 = false)。
    pub(crate) fn process_detail(&mut self) -> bool {
        let (Some(project_id), Some(handle)) = (self.current, self.handle.clone()) else {
            return false;
        };
        let Some((id, mut nonce, reply_text)) = self.states.get(&project_id).and_then(|state| {
            let idx = state.detail_open_idx()?;
            let item = state.items().get(idx)?;
            let draft = state.detail_reply_draft().trim();
            Some((
                item.id,
                state.detail_nonce,
                (!draft.is_empty()).then(|| draft.to_string()),
            ))
        }) else {
            return false;
        };
        nonce = nonce.wrapping_add(1);
        let Some(state) = self.states.get_mut(&project_id) else {
            return false;
        };
        state.detail_nonce = nonce;
        state.detail_processing = true;
        state.detail_execution_error = None;
        state.detail_reply_draft.clear();
        let backend = Arc::clone(&self.detail);
        let tx = self.detail_tx.clone();
        let watch = handle.spawn(async move {
            let send = |kind: DetailData| {
                let _ = tx.send(TodoDetailResult {
                    project_id,
                    todo_id: id,
                    nonce,
                    kind,
                });
            };
            let outcome: Result<(), String> = async {
                if backend.runtime_capabilities().await?.task_execution_state {
                    // 一次用户点击一个幂等键:传输层超时永远不重放。
                    let key = uuid::Uuid::now_v7().to_string();
                    let mut execution = backend.start_execution(id, reply_text, Some(key)).await?;
                    loop {
                        let running = matches!(
                            execution.status,
                            TaskExecutionStatus::Running | TaskExecutionStatus::Queued
                        );
                        send(DetailData::Execution(Ok(Some(execution))));
                        if !running {
                            break;
                        }
                        tokio::time::sleep(EXECUTION_POLL_INTERVAL).await;
                        let Some(next) = backend.get_execution(id).await? else {
                            return Err("Execution state unavailable".into());
                        };
                        execution = next;
                    }
                } else {
                    backend.process_now(id, reply_text).await?;
                }
                Ok(())
            }
            .await;
            // 不论成败都用服务端权威回合列表刷新;它同时清掉「处理中」。
            match backend.get_turns(id).await {
                Ok(turns) => send(DetailData::Turns(turns)),
                Err(error) => eprintln!("digger: 任务详情读取失败: {error}"), // cli-output
            }
            if let Err(error) = outcome {
                send(DetailData::Execution(Err(error)));
            }
        });
        if let Some(state) = self.states.get_mut(&project_id) {
            state.set_detail_watch(watch.abort_handle());
        }
        true
    }

    /// 详情弹窗里点本地路径:后台做目录范围校验与有界读取,结果经库消息
    /// 写回 `detail_file`(Dozer `todo_detail_open_file` 移植)。
    pub(crate) fn open_detail_file(&mut self, raw: String, line: Option<usize>) {
        let (Some(project_id), Some(handle), Some(repo)) =
            (self.current, self.handle.clone(), self.project_dir.clone())
        else {
            return;
        };
        let Some(state) = self.states.get_mut(&project_id) else {
            return;
        };
        let seq = state.begin_detail_file();
        let locale = crate::settings::language::code();
        let text = |key: &str, fallback: &str| dozer_panel_todo::i18n::t(key, fallback, locale);
        let notices = detail_file::Notices {
            not_found: text("detail.file.not_found", "File not found in this project"),
            too_large: text(
                "detail.file.too_large",
                "File is too large to preview inline",
            ),
            binary: text(
                "detail.file.binary",
                "Binary or non-text file; open it in the preview panel",
            ),
            unreadable: text("detail.file.unreadable", "File could not be read"),
            unsupported_type: text(
                "detail.file.unsupported_type",
                "This file type is not shown inline; open it in the preview panel",
            ),
        };
        let tx = self.tx.clone();
        let capabilities = dozer_panel_preview::default_client_capabilities();
        handle.spawn_blocking(move || {
            let view = detail_file::load(&repo, &raw, line, notices, &capabilities);
            let _ = tx.send(Message::DetailFileLoaded(project_id, seq, view));
        });
    }

    /// 核对正文里引用的路径哪些真的存在(只有存在的才画成可点)
    /// (Dozer `todo_detail_check_paths` 移植)。
    pub(crate) fn check_detail_paths(&mut self, paths: Vec<String>) {
        let (Some(project_id), Some(handle), Some(repo)) =
            (self.current, self.handle.clone(), self.project_dir.clone())
        else {
            return;
        };
        let Some(todo_id) = self
            .states
            .get(&project_id)
            .and_then(|state| state.detail_open_id())
        else {
            return;
        };
        let tx = self.tx.clone();
        handle.spawn_blocking(move || {
            let found = detail_file::existing_paths(&repo, paths);
            let _ = tx.send(Message::DetailPathsChecked(project_id, todo_id, found));
        });
    }

    /// 「在预览面板打开」:关掉弹窗,把当前文件的绝对路径与行号交给产品
    /// 定位(Dozer `todo_detail_open_in_preview` 移植)。没有已载入的文件
    /// 时什么也不做。
    pub(crate) fn open_detail_in_preview(&mut self) -> Vec<TodoEffect> {
        let Some((path, line)) = self
            .current_state()
            .and_then(|state| state.detail_file.clone())
            .filter(|file| !file.abs_path.is_empty())
            .map(|file| (PathBuf::from(&file.abs_path), file.line))
        else {
            return Vec::new();
        };
        self.update(Message::DetailClose);
        vec![TodoEffect::OpenInPreview { path, line }]
    }

    /// 打开弹窗里列出的关联会话;不在列表里的 id 忽略(来自过期页面)
    /// (Dozer `todo_detail_open_session` 移植)。
    pub(crate) fn open_detail_session(
        &mut self,
        conversation_id: String,
        agent: AgentKind,
    ) -> Vec<TodoEffect> {
        let listed = self.current_state().is_some_and(|state| {
            state.detail_links.as_ref().is_some_and(|links| {
                links
                    .sessions
                    .iter()
                    .any(|s| s.conversation_id.as_deref() == Some(conversation_id.as_str()))
            })
        });
        if !listed {
            return Vec::new();
        }
        self.update(Message::DetailClose);
        vec![TodoEffect::OpenSession {
            conversation_id,
            agent,
        }]
    }
}
