# 会话详情加载失败修复

日期：2026-11-10。审核候选：`642a7bb`，分支 `review/writing-workbench-20261106`。原工作区 HEAD 为用户提交的 `849d4b9`，个人 Cargo.lock 差异保留。

## 原因与修复

Digger 将会话详情页注册为 `digger-review://review-trace/host.html`，共享的已发布 review-trace.js 却写死请求 `dozer://review-trace/data.json`。页面的 CSP 为 `connect-src 'self'`，这个请求与宿主协议不一致，页面因此可能报告 `TypeError: Load failed`。旧的原生加载信号在错误内容绘制后也会发出，并不能证明详情数据请求成功。

Digger 的资源适配器仅在提供 `review-trace.js` 时，将共享包中的该数据地址改为同目录的 `data.json`。请求随当前页面使用 Digger 的协议、主机与路径。会话 JSON、CSS、HTML 与 CSP 不变；不增加 Dozer 协议别名，不升级共享库依赖。

## 验证

- 新回归在修复前失败，直接捕获共享脚本中错误的 Dozer 数据地址。
- 修复后会话详情相关回归 99/0。
- 正式依赖的完整 desktop 串行测试 810 passed / 0 failed / 1 ignored；desktop all-targets check、fmt 与 diff check 通过。
- 新测试读取实际资源响应，核对 HTML 的 CSP/脚本引用、实际脚本 fetch 的相对路径、当前快照内容，以及 JSON 中提及旧 URL 的文本不会被改写。
- Consumer 新增 `review_` 回归入口。

远端结果：

- [Consumer 42792038531](https://github.com/byteboyai/digger/actions/runs/42792038531)：会话详情资源协议回归、设置/图标栏/圆角回归和 workspace 编译通过；整体失败在后续 `digger-store` 的 `two_concurrent_migrations_commit_one_copy_and_keep_the_archive`，错误为 `加 created_ms 列: duplicate column name: created_ms`（91 passed / 1 failed）。本轮未改动 store 或迁移代码，不将此失败掩盖为整条 CI 通过，也未为本轮详情资源问题扩展修改数据库迁移。
- [Native 42792036802](https://github.com/byteboyai/digger/actions/runs/42792036802)：成功；二进制 identity 和两份 run JSON 的 headSha 均核对为本轮 `642a7bb`。日志和身份摘要已归档。

本轮未声称已在安装版中实际点击验收会话详情；现有 Native writing 场景也不能替代这个验收。已安装 App 未替换，main 未更新。

[源码摘要与日志](artifacts/2026-11-10-conversation-review-load/)
