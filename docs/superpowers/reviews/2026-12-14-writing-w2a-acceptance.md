# 写作台 W2a 验收记录

日期：2026-12-14。设计：[`specs/2026-12-14-writing-w2a-design.md`](../specs/2026-12-14-writing-w2a-design.md)；计划：[`plans/2026-12-14-writing-w2a.md`](../plans/2026-12-14-writing-w2a.md)。

分支 `feat/writing-w2a`，未推送。协议版本仍是 2，没有数据库变更。

## 0. 与计划的偏差

| 计划 | 实际 | 原因 |
|---|---|---|
| Task 1：先做快捷键实机探针 | 与 Task 6 的实机验收合并（用户 2026-12-14 同意） | 实现前先做代码核对：原生 ⌘F 菜单项只在浏览器页签有焦点时启用（`web_child::install_find_shortcut` 的 `validateMenuItem:` 只对浏览器 WebPool 的 first responder 放行），写作台的 webview 不会被它吃掉。探针要求用户亲手按键，和 §7 实机清单里“⌘S / ⌘F / ⌘⌥F / ⌘G / ⌘/ 生效”是同一件事，合并成一次实机走查。 |
| harness 新增 `T24` / `T25` / `T26` / `T27` / `T28` | handler 里新增 `T26` / `T27` / `T28` / `T29` / `T30` | 已有 `T24`（换主题保留文档与撤销）与 `T25`（生产 IPC 三档块数）占用了这两个号；旧编号保持不动，新检查顺延。对应关系：计划 T24→T26、T25→T27、T26→T28、T27→T29、T28→T30。 |
| 计划未列 | 新增两处宿主修复（`43fe850`、`3306ac8`） | 首页落地后，四个原生自检场景都没有项目，启动即被首页盖住；原生 webview 被停放，隐藏的 webview 不跑动画帧，`scripts/run-editor-selftest.sh` 的 harness 从 T1 起就卡住，窗口骨架自检读到 `visible=false`（本地 S1/S3/S5–S10 共 8 项失败）。不修就无法执行本计划的 Task 6 Step 1。修复只让自检夹具这一轮不自动进首页，普通会话没有项目时行为不变。 |

## 1. 自动化结果（2026-12-14）

| 命令 | 结果 |
|---|---|
| `cargo fmt --all --check` | 通过 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 通过（只有 `block` 依赖的 future-incompat 提醒，与本次改动无关） |
| `cargo test --locked --workspace` | 32 个测试目标，**1174 通过 / 0 失败 / 1 ignored**（`writing_queue_performance_samples`，需手动 `--ignored`） |
| `npm run check`（`crates/desktop/web`） | 通过 |
| `npm test` | 43 通过 / 0 失败（含新增 `outline.test.mjs` 6 项、`view` 回包 2 项） |
| `npm run fixtures:check` | 12 个夹具与生产解析器一致 |
| `scripts/build-editor-web.sh --check` | 已提交的 `dist/cm.html` 与源码一致 |
| `scripts/run-editor-selftest.sh`（harness） | **34 通过 / 0 失败** |
| `scripts/run-editor-selftest.sh lifecycle` | 11 通过 / 0 失败（修复前本地 3 通过 / 8 失败） |
| `scripts/run-editor-selftest.sh usage` | 8 通过 / 0 失败 |
| `scripts/run-editor-selftest.sh settings` | 3 轮通过 / 0 失败 |

### spec §7 自动化清单逐项对应

| spec §7 自动化项 | 覆盖 |
|---|---|
| 1. 切换模式前后 `doc` 完全相同，无上行 edit；切换后撤销仍能撤掉切换前的输入 | harness `T26`（`doc`/`version` 不变、`undo` 回到切换前、切回预览后标记重新隐藏）；`T27`（⌘/ 走宿主往返，正文与版本不变） |
| 2. 源码模式下没有任何 replace 装饰 | harness `T26`：正文出现 `#`、图片源码 `![` 可见且 `imgCount()===0`，切回后面板重新渲染图片 |
| 3. 大纲：级别、文字清理、空标题、代码块里的 `#` 不列入、编辑后更新 | `outline.test.mjs`（级别过滤、行内标记、`snake_case`、空标题、`currentEntry`）；harness `T28`（级别与文字、代码块里的 `#` 不列入、新增标题后条目增加、点击跳转、换文稿不残留、无标题提示） |
| 4. 全部替换的 edit 被 Rust 接受、文本一致；一次撤销复原；上千处命中不超时 | `bridge::a_replace_all_style_edit_with_thousands_of_adjacent_changes_is_accepted`（2000 处首尾相接单字符替换）；harness `T29`（含被 Live 模式隐藏的链接地址内命中，一次事务、一次撤销、4800 处命中） |
| 5. 输入锁定时替换不改正文 | harness `T30`（`input_lock` 后“全部替换”返回 false、`doc` 不变；`@codemirror/search` 本身也按 `readOnly` 拒绝） |
| 6. ⌘S 上行消息走到保存；偏好重启后仍在 | `markdown::tests::save_request_from_the_page_runs_the_same_save_path_as_the_button`（与顶栏按钮同一条 `Message::Save`，过 flush 屏障）；`the_source_preference_toggles_and_persists_for_the_next_session`（新面板读回）、`an_unwritable_preference_path_still_toggles_and_reports_the_error`、`a_corrupt_preference_file_falls_back_to_the_defaults_with_a_notice` |

另外覆盖的自动化检查：`bridge::view_intents_are_answered_without_touching_the_document`（三个新上行消息、nonce 校验、不改版本）、`writing_view::*`（缺文件 / 往返 / 损坏）、`rust-sync` 的 `view` 回包（不改状态与版本、字段不合法走现有非法回包路径）、harness `T30` 里“查找框内按 ⌘/、⌥⌘F、Esc”（快捷键在面板焦点下同样生效；⌥⌘F 按物理键位匹配，因为 macOS 在按住 Option 时会把 `key` 报成组合字符 `ƒ`）。

### 审核后的修复（2026-12-14）

| 问题 | 修复 | 检查 |
|---|---|---|
| 大纲清理行内标记时改错文字（`2 * 3 * 4`、代码段里的 `__init__`、`**/*.rs`） | 改用编辑器同一套 Markdown 解析器判断哪些是语法 | `outline.test.mjs` 新增两项 |
| `## 学习 C#` 的标题丢掉 `#` | 只有前面带空白的结尾 `#` 串才算闭合序列 | `doc::tests::a_heading_title_only_drops_a_real_closing_sequence` |
| 偏好读取失败提示在载入项目时被清掉 | 偏好提示单独存放，下次写入成功后撤掉 | `a_corrupt_preference_file_falls_back_to_the_defaults_with_a_notice` |
| 组字中切换没有测试；组字异常打断后挂起的切换可能事后生效 | 挂起逻辑抽为 `view-switch.ts`；组字起点即开始挂起 | `view-switch.test.mjs`；harness `T31`（关掉挂起时该项失败） |

修复后复跑：fmt、clippy 通过；`cargo test` 1175 通过 / 0 失败 / 1 ignored；`npm test` 48 通过；网页包一致性通过；harness 35 通过，lifecycle 11 通过。§1 表中是修复前的数字；`usage`、`settings` 两项本轮未复跑。实机 B4（组字中按 ⌘/）仍需用真实输入法确认。

## 2. 实机清单（2026-12-14 用户走查）

准备：

```bash
cd /Users/chrischiang/Projects/CoralProjects/byteboy/digger
DIGGER_DATA_DIR="$HOME/digger-w2a-accept" cargo run -p digger-desktop --bin digger
```

- 先退出已安装的 Digger AI Creator（以及任何残留的 `debug/digger` 进程），避免两个实例抢窗口。
- 用这个独立数据目录打开一个项目、建一篇几百字的文稿（至少两级标题），再准备一篇几万字的长文稿。
- 键盘是 macOS 键位：⌘S 保存、⌘F 查找、⌘⌥F 查找并聚焦替换框、⌘G / ⇧⌘G 下一个 / 上一个、⌘/ 源码预览切换。

### A. 快捷键是否到达写作台页面（计划 Task 1 + spec §7 实机 1）

| # | 操作 | 期望 | 结果 |
|---|---|---|---|
| A1 | 正文里随便打字后按 ⌘S | 顶栏状态变“已保存”；文件真的落盘；不发出提示音 | ✅ |
| A2 | 正文里按 ⌘F | 页面上方出现中文查找面板，输入框有焦点 | ✅ |
| A3 | 面板打开时按 ⌘⌥F（或先 Esc 再按） | 打开面板且焦点在“替换为”输入框 | ✅ |
| A4 | 输入一个词后按 ⌘G / ⇧⌘G | 依次跳到下一个 / 上一个匹配；到末尾会回绕 | ✅ |
| A5 | 正文里按 ⌘/ | 在“源码”和“预览”之间切换；顶栏按钮文字跟着变 | ✅ |
| A6 | 切到浏览器页签按 ⌘F | 仍然是浏览器自己的查找（没有被写作台的绑定吃掉） | ✅ |
| A7 | 切到终端 / Agent 面板按 ⌘S、⌘F、⌘/ | 终端与 Agent 的原有行为不变（不被写作台拦截） | ✅ |
| A8 | 本次启动没打开过浏览器面板时重复 A2–A5；打开过浏览器页签再切回写作台后重复一遍 | 两种状态下都生效 | ✅ |
| A9 | 查找框里有焦点时按 ⌘S、⌘/、Esc | ⌘S 保存、⌘/ 切换模式、Esc 关闭面板并回到正文 | ✅ |

### B. 源码 / 预览（spec §4.1）

| # | 操作 | 期望 | 结果 |
|---|---|---|---|
| B1 | 光标放在某段里按 ⌘/ | 整篇显示原始 Markdown（`#`、`**`、图片语法都在）；光标仍在原来那一行且看得见 | ✅ |
| B2 | 切到源码后按 ⌘Z | 撤掉切换前输入的那个字（撤销历史没有被切换清掉） | ✅ |
| B3 | 源码模式下点顶栏“预览” | 回到 Live 预览；标题标记重新隐藏、图片重新渲染 | ➖ 未单独验 |
| B4 | 中文输入法组字过程中按 ⌘/ | 组字不被中断；组字结束后才切换；组的字不丢 | ✅ |
| B5 | 源码 / 预览切来切去十几次 | 顶栏“未保存 / 已保存”状态不乱跳；文稿没有被改脏 | ➖ 未单独验 |

### C. 标题大纲（spec §4.2）

| # | 操作 | 期望 | 结果 |
|---|---|---|---|
| C1 | 点顶栏“大纲” | 右侧出现大纲，正文变窄但仍居中；条目按级别缩进，行内标记已去掉 | ✅ |
| C2 | 在大纲里点一个条目 | 光标移到该标题行末尾、滚到可视区顶部、编辑器拿到焦点；正文不变 | ✅ |
| C3 | 编辑正文、增删标题 | 大纲实时跟着变；没有全文扫描造成的卡顿 | ➖ 未单独验 |
| C4 | 移动光标到别的章节 | 大纲高亮跟着换到当前小节 | ✅ |
| C5 | 把面板拖窄到 720 px 以下 | 大纲浮在正文上方；点条目后大纲自动收起 | ✅ |
| C6 | 切到没有标题的文稿 | 大纲显示“没有标题” | ✅ |
| C7 | 浅色主题、深色主题各看一次 | 大纲和查找面板都清楚可读，没有白底黑字 / 黑底黑字 | ✅ |
| C8 | 退出重开 | 大纲开关保持上次的状态 | ✅ |

### D. 查找替换（spec §4.3）

| # | 操作 | 期望 | 结果 |
|---|---|---|---|
| D1 | ⌘F 查找正文里的一个词 | 命中高亮；面板文字全是中文（查找 / 替换为 / 下一个 / 上一个 / 全部选中 / 区分大小写 / 正则 / 全词 / 替换 / 全部替换 / 关闭） | ✅ |
| D2 | 勾选区分大小写、全词、正则各试一次 | 行为符合常规；正则写错时不高亮也不崩 | ➖ 未单独验 |
| D3 | 查找一个只出现在链接地址里的词（如 `example.com` 的一部分），“全部替换” | 能替换到（查找对象是原始 Markdown）；Live 模式下那块显示原文 | ✅ |
| D4 | 全部替换十几处后按一次 ⌘Z | 一次撤销全部复原 | ✅ |
| D5 | 在几万字长文稿里替换上千处 | 不超时、不卡死；替换后滚动与编辑正常 | ✅ |
| D6 | 保存瞬间（状态“保存中…”/切换文稿的冻结提示）点“全部替换” | 没有改到正文；不出现“未保存”与磁盘内容不一致 | ➖ 未单独验 |
| D7 | 面板开着切换到另一篇文稿 | 面板关闭；在新文稿里 ⌘F 是新的查找 | ✅ |

### E. 偏好与重启（spec §4.5）

| # | 操作 | 期望 | 结果 |
|---|---|---|---|
| E1 | 切到源码、打开大纲，退出重开 | 打开文稿后仍是源码 + 大纲（全局偏好，不分文稿 / 项目） | ✅ |
| E2 | 切到另一个项目 | 偏好不变（全局） | ➖ 未单独验 |
| E3 | 把 `<config>/writing_view.json` 改成 `{`，重开 | 回到默认（预览、无大纲），顶栏显示读取失败提示，编辑照常 | ✅ |
| E4 | 把 `writing_view.json` 换成同名目录后点顶栏“源码” | 仍然能切换，顶栏显示保存失败提示，编辑不受影响 | ✅ |

## 3. 结论

- 自动化：全绿（审核后的修复见 §1 末尾；之后又加了光标检查 `T32`，harness 36 通过 / 0 失败）。
- 实机：2026-12-14 用户走查，已验项全部通过。`B3`、`B5`、`C3`、`D2`、`D6`、`E2` 未单独验；其中大纲随编辑更新（C3）和输入锁定时不替换（D6）有 harness `T28` / `T30` 覆盖。
- 走查中发现并修复：深色主题下正文光标是黑色、看不见（`main` 上就有，提交 `bda1600`）。

## 4. 遗留（W1 就有，不在本次范围）

- “文稿管理”里新建与导入两排输入框容易填错；导入框留空点“导入”时报“文稿库不可用: 非法镜像路径: 路径为空”，看不出是哪里没填。
- `scripts/run-editor-selftest.sh` 每跑一次会留下一个 `diggerd` 后台进程。
