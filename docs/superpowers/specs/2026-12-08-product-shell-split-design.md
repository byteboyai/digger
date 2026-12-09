# product.rs 拆分设计

- 日期:2026-12-08
- 状态:已实现(待合入与远端 CI)
- 基线:`6c5939f`

## 1. 意图

`crates/desktop/src/product.rs` 有 7822 行:内嵌测试约 2700 行,`update` 一个函数约 1000 行,设置相关方法约 840 行。改一个面板要在整个文件里来回跳,审查也难。

目标是按业务域拆成子模块,让改一个域时只需要读那个域的文件。**这是纯结构调整,行为不变。**

## 2. 目标与非目标

目标:

- `product.rs` 只保留 `Msg`、`ProductShell` 定义、构造、`update` 分发、`view` 与 `ShellHost` / `Product` 实现,约 1200 行(估值,不作为验收线)。
- `update` 的大分支改成一行调用。
- 测试移出 `product.rs`。

非目标(本次不做,发现问题记下来另行处理):

- 不改状态归属,不给各域建独立状态结构或消息枚举。
- 不改 `Msg` 的变体、名字或顺序。
- 不修 bug、不改行为、不顺手重构分支内部逻辑。
- 不收紧 `lib.rs` 里的模块可见性、不清理公开死代码。
- 不拆 `markdown/mod.rs`。

算失败的情况:测试数量变少;CI 的按名过滤匹配不到测试;为了能搬代码把字段或方法放宽到 `pub` / `pub(crate)`;同一提交里既搬又改逻辑。

## 3. 做法的取舍

| 做法 | 得失 | 结论 |
|---|---|---|
| A. 按域拆子模块,状态仍集中在 `ProductShell` | 基本是搬代码,风险低,可逐域提交;域之间耦合不减 | **采用** |
| B. 每个域有独立状态与消息枚举 | 边界清楚,编译器能发现死代码;要改 `Msg`(外部几十处引用)、大量测试和跨面板联动,回归风险高 | 不做;以后可对单个域单独立项 |
| C. 只搬测试 | 几乎无风险;`update` 原样保留 | 作为 A 的第一步 |

## 4. 目标结构

```
src/product.rs            Msg、ProductShell、new、update 分发、view、trait 实现
src/product/
  routing.rs              (已有)
  subscriptions.rs        (已有)
  tests/                  全部测试
  settings.rs             设置窗口:打开/关闭/Esc、更新、各设置页视图
  agent.rs                终端与 agent 页签、输入与输入法、会话恢复
  preview.rs              预览、文件、项目面板(三者配对联动,放一起)
  panels.rs               用量、待办、会话、群聊、浏览器、应用
  window.rs               窗口状态、原生视图同步与遮挡判断、保存布局、退出流程
  boot.rs                 boot 与异步句柄接线
```

写字台(`Msg::Markdown`、`EditWritingFile`、切换确认的门卫逻辑)中,`update` 开头的切换门卫留在 `product.rs`,因为它拦截的是所有消息;两个分支的处理体放 `preview.rs`。

归属拿不准的函数,按“主要读写哪个域的状态”决定;跨三个以上域的留在 `product.rs`。`panels.rs` 若超过约 1200 行,把浏览器或会话单独拆出。

## 5. 约束

### 5.1 可见性

子模块可以访问父模块 `ProductShell` 的私有字段,所以字段不用改。但在子模块的 `impl ProductShell` 里定义的私有方法,父模块和兄弟模块看不到:被跨模块调用的方法标 `pub(super)`,不放得更宽。原本是 `pub` / `pub(crate)` 的保持原样。

### 5.2 对外路径不变

`product::{Msg, ProductShell, boot, update_host, view, subscription, agent_key_message, pane_collapsed_of}` 被模块外引用。搬走的项在 `product.rs` 里 `pub use` 回原路径。

### 5.3 测试路径不变

CI 按名字过滤:`product::tests::usage_route`、`product::tests::writing_transition`、`product::tests::rail_`。过滤匹配不到任何测试时 cargo 仍返回成功,所以模块路径必须仍是 `product::tests::<名字>`,包括现有的嵌套模块 `review_lifecycle`、`chat_lifecycle`。

现有 7 个 `product_*_tests.rs` 通过 `include!` 引入。搬到 `product/tests/` 时继续用 `include!`(只改路径),不改成独立 `mod`,否则测试路径会变。

### 5.4 按源码文本断言的测试

8 个测试用 `include_str!("product.rs")` 读源码:

| 测试 | 断言依赖 |
|---|---|
| `preview_display_is_not_leaked_every_frame` | `preview_pane` 后面紧跟 `markdown_view` |
| `sync_native_asks_preview_project_before_desiring_anything` | `sync_preview_native` 后面紧跟 `preview_native_tasks` |
| `the_preview_overflow_toggle_is_intercepted_into_a_native_menu_on_macos` | `Msg::Preview` 分支后紧跟 `Msg::Lifecycle` |
| `the_agent_overflow_toggle_is_intercepted_into_a_native_menu_on_macos` | `Msg::Agent` 分支后紧跟 `Msg::AgentRestored` |
| `boot_attaches_the_runtime_handle_before_touching_the_preview_hub` | `boot()` 函数体 |
| `native_menu_calls_use_the_explicit_window_path` | 全文件包含 / 不包含某些调用 |
| `the_find_shortcut_is_installed_once_and_handled` | 生产代码里出现次数 |
| `showing_the_browser_installs_the_edit_menu` | 生产代码里出现次数与分支位置 |

处理规则:

- 随被断言的代码一起,在同一提交里改读取的文件和定位标记。
- “出现且仅出现一次”“全文件不包含”这类断言,必须读**全部生产源码**(`product.rs` 加 `product/*.rs`),否则搬走代码后会静默变成空检查。集中成一个测试辅助函数,并断言它包含了 `product/` 下的每个非测试文件。
- 每改一个,临时破坏被保护的代码确认测试会失败,再还原。
- 本次不把它们改写成行为测试。

## 6. 提交顺序

每步一个提交,每步都能独立通过:

1. 测试移到 `product/tests/`。
2. `settings.rs`。
3. `agent.rs`。
4. `preview.rs`。
5. `panels.rs`。
6. `window.rs`。
7. `boot.rs`。

在独立分支或 worktree 上做,不直接改 main。合入和推送另行确认。

## 7. 验收

每个提交:

- `cargo fmt --all --check` 通过。
- `cargo check --workspace --all-targets` 没有新警告。
- `cargo test -p digger-desktop --lib` 全部通过;`product::` 下仍是 156 个测试,名字清单与基线一致(第 5.4 节新增的辅助检查若单列为测试,需在提交说明里写明)。

全部完成后:

- CI 里那三个过滤各自匹配到的测试数与基线相同。
- Consumer check 与 Native writing verification 在远端通过。
- 搬动的函数体与基线逐字一致,差异只在可见性、`use`、分支改为方法调用。

分支改方法的依据:基线上 `update` 末尾的 `match m` 就是函数的返回值,后面没有公共收尾代码,所以分支里的 `return` 搬进返回 `Task<Msg>` 的方法后语义不变。实施时若基线已经变化,要重新核对这一点。

## 8. 留给实施者

各函数的具体归属、`on_*` 方法命名、每个子模块的 `use` 列表、源码读取辅助函数的写法。

## 9. 实施结果

行数:`product.rs` 1291;`product/` 下 settings 830、preview 1050、windowing 600、panels 531、agent 476、boot 245。

与上文的出入:

- 窗口模块叫 `windowing.rs`(`window` 与 `iced::window` 重名)。
- 三个焦点探针结构体的字段为 `pub(super)`(`subscriptions.rs` 构造它们)。
- 同一变体的多个分支合并为一个方法,方法内对载荷再 `match`。
- 应用面板分支(`on_apps`)放在 `settings.rs` 而不是 `panels.rs`:它主要打开和驱动设置页。
- 本机原生场景 harness / lifecycle 在基线与本分支上都偶发失败,重复运行通过。
