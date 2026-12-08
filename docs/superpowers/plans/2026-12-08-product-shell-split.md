# product.rs 拆分 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把 `crates/desktop/src/product.rs`(7822 行)按业务域拆成子模块,行为不变。

**Architecture:** 状态仍全部在 `ProductShell`;每个子模块写自己那部分 `impl ProductShell`,沿用现有 `product/routing.rs` 的 `use super::*;` 写法。`update` 的大分支改成一行方法调用。

**Tech Stack:** Rust 2024、iced、cargo test。

**Spec:** `docs/superpowers/specs/2026-12-08-product-shell-split-design.md`

## Global Constraints

- 纯结构调整:不改行为、不修 bug、不改 `Msg` 的变体 / 名字 / 顺序。同一提交不得既搬又改逻辑。
- 字段与方法不得放宽到 `pub` / `pub(crate)`;跨模块调用的私有方法标 `pub(super)`;原本的可见性保持。
- `product::{Msg, ProductShell, boot, update_host, view, subscription, agent_key_message, pane_collapsed_of}` 路径不变。
- 测试路径保持 `product::tests::…`,含嵌套模块 `review_lifecycle`、`chat_lifecycle`。
- 不碰 `markdown/mod.rs`、`lib.rs` 的模块可见性。
- 提交只在本分支;不合入、不推送(另行确认)。
- 提交信息末尾带会话给定的 Co-Authored-By 行。

## Review Focus

- 源码文本断言搬家后变成空检查(照样绿):由 Task 1 的完整性测试和每个任务的“破坏一次”步骤覆盖。
- CI 按名过滤匹配到 0 个测试仍返回成功:每个任务比对测试名单。
- `#[cfg(target_os = "macos")]` 等属性在搬动时丢失:检查差异时核对每个搬走项上方的属性与文档注释。
- 分支改方法时借用顺序被调整(例如先取值再 `&mut self`):只允许原样搬动,编译不过就按原顺序传参,不重排语句。
- 新子模块里的 `use` 与父模块同名项遮蔽(`view`、`subscription`):出现歧义用 `super::` 全路径,不改名。

## 通用步骤(每个搬代码任务都用)

**方法抽取规则:** `update` 里超过 5 行的分支改为 `Msg::Foo(a, b) => self.on_foo(a, b),`,方法名为变体名的 snake_case,签名 `pub(super) fn on_foo(&mut self, a: A, b: B) -> Task<Msg>`,方法体即原分支体。5 行以内的分支原地保留。`update` 末尾的 `match m` 就是返回值,所以体内 `return` 语义不变。已有同名方法时(`on_shell`、`on_files_message`)直接用现有的。

**子模块模板:** 文件头一句 `//!` 说明职责,然后 `use super::*;` 和 `impl ProductShell { … }`;在 `product.rs` 里加 `mod xxx;`;把文件加进 `product/tests/mod.rs` 的 `PRODUCTION_SOURCES`。

**验证(称为「全量验证」):**

```bash
cargo fmt --all --check
cargo check --locked --workspace --all-targets 2>&1 | grep -E '^(warning|error)'
cargo test --locked -p digger-desktop --lib 2>&1 | grep 'test result'
cargo test --locked -p digger-desktop --lib product:: -- --list 2>/dev/null | grep ': test$' | sort | diff product-tests.baseline -
```

Expected:fmt 无输出;check 只有第三方 `block` 的 future-incompat 提示;测试 0 failed;`diff` 只多出 Task 1 新增的 `product::tests::production_sources_cover_every_product_module: test`。

**搬动核对:** `git diff --cached --color-moved=dimmed-zebra --color-moved-ws=allow-indentation-change`,非“移动”的行只应是可见性、`use`、`mod`、方法签名、分支调用和测试定位标记。

---

### Task 0: 工作区与基线

- [ ] **Step 1:** 用 superpowers:using-git-worktrees 建 `../digger-product-split`,分支 `refactor/product-shell-split`,基于 main。先把 spec 和本计划提交到该分支(它们在主工作树里是未跟踪文件,需复制过去)。
- [ ] **Step 2:** 记录基线(不提交该文件):

```bash
cargo test --locked -p digger-desktop --lib product:: -- --list 2>/dev/null | grep ': test$' | sort > product-tests.baseline
wc -l < product-tests.baseline        # Expected: 156
for f in usage_route writing_transition rail_; do echo "$f $(grep -c "^product::tests::$f" product-tests.baseline)"; done
cargo test --locked -p digger-desktop --lib 2>&1 | grep 'test result'   # Expected: 0 failed
```

记下三个过滤各自的数量(都必须大于 0)。

### Task 1: 测试移到 `product/tests/`

**Files:**
- Create: `crates/desktop/src/product/tests/mod.rs`(原 `mod tests { … }` 的内容)
- Move: `src/product_{review,chat,usage,writing,surface,settings_presentation,rail_pointer}_tests.rs` → `src/product/tests/{review,chat,usage,writing,surface,settings_presentation,rail_pointer}.rs`(用 `git mv`)
- Modify: `src/product.rs`(末尾只留 `#[cfg(test)]\nmod tests;`)

**Interfaces — Produces:**
- `const PRODUCTION_SOURCES: &[(&str, &str)]`:`(文件名, include_str! 内容)`,含 `product.rs`、`routing.rs`、`subscriptions.rs`。
- `fn production_source() -> String`:按上述顺序拼接,`product.rs` 在最前。

- [ ] **Step 1:** 移动测试;`include!` 改为新文件名;原 `include_str!("product.rs")` 改为 `include_str!("../../product.rs")`。其它相对路径的 `include_str!` / `include_bytes!` 同样补 `../../`。
- [ ] **Step 2:** 写完整性测试:

```rust
#[test]
fn production_sources_cover_every_product_module() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/product");
    let mut on_disk: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    on_disk.push("product.rs".into());
    on_disk.sort();
    let mut listed: Vec<String> = PRODUCTION_SOURCES.iter().map(|(n, _)| (*n).into()).collect();
    listed.sort();
    assert_eq!(listed, on_disk);
}
```

- [ ] **Step 3:** 先在 `PRODUCTION_SOURCES` 里漏掉 `routing.rs`,运行该测试,Expected: FAIL;补回后 PASS。
- [ ] **Step 4:** 三个整文件断言改读 `production_source()`:`native_menu_calls_use_the_explicit_window_path`、`the_find_shortcut_is_installed_once_and_handled`、`showing_the_browser_installs_the_edit_menu`。后两个删掉按 `#[cfg(test)]\nmod tests` 截断的那行。
- [ ] **Step 5:** 全量验证;`wc -l src/product.rs` 约 4760。
- [ ] **Step 6:** Commit `refactor(product): move shell tests into product/tests`

### Task 2: `product/settings.rs`

搬入:`settings_text`、`open_settings`、`apply_settings_effects`、`sync_settings_overlay`、`activate_settings_page`、`close_settings`、`escape_settings`、`begin_settings_git_query`、`update_settings`、`update_settings_git`、`settings_view`、`settings_overlay_view`、`settings_failure_banner`、`settings_git_view`、`settings_language_view`、`settings_theme_view`、`settings_apps_view`。
抽取分支:`SettingsButtonHover`、`SettingsEscape`、`Apps`(两个分支合成 `on_apps(m)`,保持原匹配顺序的语义)。`routing.rs` 里的 `settings_*` 辅助函数不动。

- [ ] **Step 1:** 按模板搬动。
- [ ] **Step 2:** 全量验证 + 搬动核对。
- [ ] **Step 3:** Commit `refactor(product): split settings handling`

### Task 3: `product/agent.rs`

搬入:`close_agent_for`、`agent_keys_blocked`、`dismiss_agent_overflow`、`agent_view`、`on_agent_turn_ended`、`current_agent_block`、`current_agent_grid`、`show_native_agent_overflow`、`agent_key_message`(保持 `pub`,在 `product.rs` `pub use`)、`agent_event`、`NoTasks` / `NO_TASKS`、`daemon_ensure_shell_task`。
抽取分支:所有 `Msg::Agent*`。

- [ ] **Step 1:** 按模板搬动。
- [ ] **Step 2:** `the_agent_overflow_toggle_is_intercepted_into_a_native_menu_on_macos` 改读 `include_str!("../agent.rs")`,起点 `"fn on_agent("`,终点 `"fn on_agent_restored("`(两个方法按此顺序相邻);原有的断言内容不变。
- [ ] **Step 3:** 临时删掉 `on_agent` 里对 `OverflowToggle` 的拦截,运行该测试,Expected: FAIL;还原。
- [ ] **Step 4:** 全量验证 + 搬动核对。
- [ ] **Step 5:** Commit `refactor(product): split agent handling`

### Task 4: `product/preview.rs`

搬入:`on_files_message`、`sync_preview_context`、`sync_preview_context_from_hub`、`start_preview_poller`、`take_preview_cmds_receiver`、`show_native_preview_overflow`、`show_native_files_menus`、`preview_tab_count`、`preview_open`、`preview_pane`、`markdown_view`、`preview_overlay_open`、`sync_preview_native`、`preview_native_tasks`、`project_view`、`files_view`、`activate_project_panel`、`activate_files_panel`、`project_delete_confirm`、`flush_project_notices`、`spawn_files_tree_refresh`、`sync_git_subscription`、`request_git_refresh`、`reconcile_git_mode`、`on_git_runtime`、`digger_path_visible`、`NameFocusProbe`。
抽取分支:`Preview*`、`Files*`、`Git*`、`Project*`(不含 `Projects`,它是项目页签,留给 Task 6)、`Markdown`(两个分支合成 `on_markdown(m)`)、`EditWritingFile`。`update` 开头的写字台切换拦截留在 `product.rs`。

- [ ] **Step 1:** 按模板搬动;保持相邻顺序:`preview_pane` 后接 `markdown_view`,`sync_preview_native` 后接 `preview_native_tasks`,`on_preview` 后接 `on_preview_commands_fetched`(为此变体 `PreviewCommandsFetched`)。
- [ ] **Step 2:** 三个测试改读 `include_str!("../preview.rs")`:
  - `preview_display_is_not_leaked_every_frame`:终点标记改为 `"fn markdown_view"`
  - `sync_native_asks_preview_project_before_desiring_anything`:终点标记改为 `"fn preview_native_tasks("`
  - `the_preview_overflow_toggle_is_intercepted_into_a_native_menu_on_macos`:起点 `"fn on_preview("`,终点 `"fn on_preview_commands_fetched("`
- [ ] **Step 3:** 对三个测试各破坏一次被保护的代码(各测试注释写明保护什么),确认 FAIL 后还原。
- [ ] **Step 4:** 全量验证 + 搬动核对。
- [ ] **Step 5:** Commit `refactor(product): split preview, files and project handling`

### Task 5: `product/panels.rs`

搬入:`seed_usage_sample`、`clear_usage_sample`、`usage_layout`、`sync_usage_scope`、`drain_usage_notices`、`usage_view`、`conversations_view`、`todo_view`、`activate_conversations_panel`、`activate_group_chat_panel`、`activate_todo_panel`、`conversation_search_project`、`browser_project`、`run_conversation_requests`、`show_iced_conversation_filter`、`chat_overlay_open`、`review_overlay_open`、`usage_ready`、`usage_last_probe`、`usage_probe`、`ConversationSearchFocusProbe`、`BrowserFocusProbe`、`USAGE_HEADER_HEIGHT`。
抽取分支:`Usage*`、`NativeUsage`、`Conversation*`、`ReviewNative`、`GroupChat*`、`Todo*`、`NativeTodo`、`Browser*`。

超过 1200 行时,把 `Browser*` 相关项拆到 `product/browser.rs`(同样加进 `PRODUCTION_SOURCES`)。

- [ ] **Step 1:** 按模板搬动。`lifecycle_selftest.rs` 里提到 `USAGE_HEADER_HEIGHT` 所在文件的注释改为 `product/panels.rs`。
- [ ] **Step 2:** 临时删掉 `self.browser.open_find(pid)` 那行,运行 `the_find_shortcut_is_installed_once_and_handled`,Expected: FAIL;还原。
- [ ] **Step 3:** 全量验证 + 搬动核对。
- [ ] **Step 4:** Commit `refactor(product): split side panel handling`

### Task 6: `product/window.rs`

搬入:`save_shell`、`save_shell_for`、`save_shell_scoped`、`load_project_shell`、`current_project_shell_path`、`project_shell_path_for`、`project_save_blocked`、`on_current_project_changed`、`restyle_window`、`query_window_state`、`sync_native`、`begin_exit`、`finish_shutdown_if_safe`、`window_state_event`。
抽取分支:`Window*`、`Lifecycle`、`ShutdownFinished`、`CloseRequested`、`Projects`、`Tick`、`LeftButton`、`Modifiers`。
留在 `product.rs`:`on_shell`、`on_visible`、`panel_visible`、`pane_collapsed`、`view_window` 及其它对外访问器、`centered_modal`。

- [ ] **Step 1:** 按模板搬动。
- [ ] **Step 2:** 全量验证 + 搬动核对。
- [ ] **Step 3:** Commit `refactor(product): split window and shutdown handling`

### Task 7: `product/boot.rs` 与收尾

搬入:`boot`、`attach_all_handles`、`boot_receiver_stream`、`boot_receiver_task`、`default_window_size_for_boot`、`daemon_ensure_task`;`product.rs` 里 `pub use boot::{boot, default_window_size_for_boot};`(模块与函数同名在 Rust 里合法)。

- [ ] **Step 1:** 按模板搬动;`boot_attaches_the_runtime_handle_before_touching_the_preview_hub` 改读 `include_str!("../boot.rs")`。
- [ ] **Step 2:** 临时把 `boot` 里挂 runtime handle 的调用移到预览 hub 访问之后,该测试 Expected: FAIL;还原。
- [ ] **Step 3:** 全量验证 + 搬动核对。三个 CI 过滤的数量与 Task 0 记录一致。
- [ ] **Step 4:** 本机跑一次原生场景,Expected: 各自 0 failed:

```bash
for s in harness lifecycle usage settings; do bash scripts/run-editor-selftest.sh "$s"; done
```

场景名以 `.github/workflows/native-writing-check.yml` 为准;本机图形环境无法启动时如实记为未验证,由远端补。
- [ ] **Step 5:** 把 spec 状态改为“已实现(待合入与远端 CI)”,记录最终各文件行数。删除 `product-tests.baseline`。
- [ ] **Step 6:** Commit `refactor(product): move boot wiring out of the composition root`

## 合入之后(需用户确认)

推送分支或合入 main 后,确认 Consumer check 通过,并手动触发 Native writing verification。
