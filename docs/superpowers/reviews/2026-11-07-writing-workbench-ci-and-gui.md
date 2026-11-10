# 写字台远端 CI 与 GUI 验收跟进（2026-11-07）

用户已明确授权 GUI 验收及验收分支推送。没有更新 main；原工作区 HEAD、个人 patch/锁保留，发布使用隔离副本的正式锁。

## 提交与工作流

- 验收分支：`review/writing-workbench-20261106`。
- 首次上传：`45e37819c188292ffb048eb944a4f7df5d0e552e`，包含原本地 main 领先远端的 14 个父提交。
- CI 修复：`7670516b4b4d0ccec908894f9ed78beca20d8e28`。Slow workflow 新增的 `writing::` 命令需使用 YAML 块字符串，已修复解析错误；同时明确 Bash shell，保留管道失败状态。
- 初次 slow run [42332052083](https://github.com/byteboyai/digger/actions/runs/42332052083) 因工作流配置失败，不能算测试通过。
- 当前 Consumer check：[42332232050](https://github.com/byteboyai/digger/actions/runs/42332232050)。
- 当前 Slow verification：[42332234232](https://github.com/byteboyai/digger/actions/runs/42332234232)。

两条当前工作流均指定提交 `7670516`；只有实际结束后才能记录通过。执行状态见 `artifacts/2026-11-07-writing-workbench-ci/state.json`，尚不能用旧提交的结果关闭 T7。

## GUI 的实际结果

用户授权已经收到，不能再把这里解释为“用户未同意”。但当前原生窗口工具仍返回：

> Computer Use was not approved to use Digger Writing QA

这是执行层的应用访问限制，口头授权尚未转换成工具可用状态。本轮没有通过该限制继续控制其它应用来规避它，也没有再次要求用户重复口头确认。

另以 CLI 构建并启动隔离测试应用：复制已有完整 Digger 应用包、替换候选二进制、使用独立 bundle ID 和临时 DIGGER_DATA_DIR、重新签名。`codesign --verify --deep --strict` 返回 0，实际可执行文件存在；LaunchServices 仍返回 `kLSNoExecutableErr (-10827)`，harness 日志未创建。证据为 `artifacts/2026-11-07-writing-workbench-ci/signed-bundle-launch.json`，同时记录源二进制及签名后可执行文件的不同 SHA-256。

没有把以上启动失败归因为代码无关的环境问题，也没有把已安装旧版本的窗口算作最终源码的 GUI 验收。T4 的实机遮罩/焦点/Retry 与 T6 的真实中文 IME、harness/lifecycle、文稿关闭重开和真实 IPC/paint 仍未通过。


## 原生 CI 与无文稿入口修复

新增 `Native writing verification` 工作流，在独立 macOS CI 上构建候选，记录实际二进制/源码 SHA，运行 harness、lifecycle、usage 三种隔离场景；无论成功或失败均上传日志。它只能验证自动化原生场景，不能代替真实中文输入法验收。

核对时发现普通无文稿会话仍可能创建可输入页面。提交 `4d70cf5` 阻止无文稿状态创建页面或接收页面编辑，保留显式 harness/lifecycle 内存夹具；定向负向回归覆盖无项目、有项目无文稿，以及创建文稿后才接纳输入。本地完整桌面库 796 passed、1 ignored，workspace all-targets check 通过。

提交 `7670516` 的 Consumer check / Slow verification 已全部通过。最新源码 `4d70cf5b0049506624c6e1852e0a41d72da1e21d` 的运行单列如下，必须等待其实际结果：

- [Consumer check 42333389743](https://github.com/byteboyai/digger/actions/runs/42333389743)
- [Slow verification 42333392498](https://github.com/byteboyai/digger/actions/runs/42333392498)
- [Native writing verification 42333389267](https://github.com/byteboyai/digger/actions/runs/42333389267)

旧 `87ede27` 的重复 Consumer/Slow 运行已取消，保留原生运行作对照；取消不代表失败或通过。


## 原生失败复核及修复（97c880f）

`4d70cf5` 的 Consumer 成功；Slow 和 Native 失败，不能引用上一版本绿灯覆盖。原生对照 `87ede27` 日志保存在 `artifacts/2026-11-07-writing-workbench-ci/native-87ede27-failed/`；`4d70cf5` 的性能失败原始样本保存在 `slow-4d70cf5-failed/`。

- T17/T17b 的 Rust 实际拒绝非法请求，但夹具通过 `RustSync.rejects` 读取与当前 ready 会话无关的拒绝。生产同步器设计上忽略这类消息。改为临时观察实际 wire reject，逐项验证错误码；缺失/错误 nonce 另核对版本、正文和 ready 状态不变。保留生产行为，增加 Node 负向回归，取消固定 400ms 等待。
- Usage U6 在无项目时没有后台刷新，却假设重新激活会清空样例。增加显式清空夹具再测空态布局，保持原期望矩形与生产刷新行为，新增作用域不变回归。
- Slow 的 100 块 p95 触发原门禁：41 点样本中当前中位数更快、尾部却回退。双方统一改为 8 次预热、200 次测量，保留原有所有阈值，不以中位数代替 p95。重新本地测量 100/1000/5000 块 p95 加速分别为 2.08x、3.71x、4.45x；原始数据保存在 `local-200-samples/`。本地编译的 LLVM 调试符号工具警告保留在日志中，基准命令退出 0。

本地：桌面库 797 passed / 1 ignored；Web 35 passed；正式无 patch 的 locked 全目标检查、Web 嵌入包一致性检查通过。源码与正式锁摘要记录于本日 artifacts 的 `source-sha256.json`。

最终代码候选：`97c880f835658a4dea90656bf8ae90d23401554a`，仅推送 `review/writing-workbench-20261106`；main 未更新。远端结果待实际完成后补录：

- [Consumer check 42359621403](https://github.com/byteboyai/digger/actions/runs/42359621403)
- [Slow verification 42359623697](https://github.com/byteboyai/digger/actions/runs/42359623697)
- [Native writing verification 42359620848](https://github.com/byteboyai/digger/actions/runs/42359620848)

原生对照已证明独立 macOS runner 可执行 WKWebView：Shell lifecycle 11/0，T24 主题/撤销通过，T25 三种块数均保持 Rust/页面正文一致。最终候选仍须重跑；自动化内存 fixture 不能证明真实中文 IME、正常文稿 GUI 保存重开或设置遮罩焦点。


### 最终候选原生结果

`97c880f` 的 Native writing verification **成功**：harness 28/0、Shell lifecycle 11/0、Usage lifecycle 8/0。构建产物 SHA-256 为 `1201785be90f1d2f4c3651bdddb28998cc0ca569c92140d183017be1d2837423`，`identity.json` 的 source SHA 与本次审核提交一致。日志及汇总保存在 `artifacts/2026-11-07-writing-workbench-ci/native-97c880f/`。

真实 WKWebView IPC，每种语料 20 次（单位 ms，p95 取 nearest rank）：

| 块数 | ACK 中位数 / p95 | 两帧完成中位数 / p95 |
|---|---|---|
| 100 | 3 / 3 | 33 / 35 |
| 1000 | 10 / 20 | 34 / 50 |
| 5000 | 20 / 33 | 34 / 49 |

三种规模均检查 Rust/页面正文一致。两帧完成指两次 `requestAnimationFrame` 后的采样，不能声称为显示器实际呈现延迟；这些是内存文稿场景，尚不证明正常真实文稿 GUI 的 flush/保存/恢复全链路。


最终代码 `97c880f` 的 **Slow verification 成功**。完整 editor 单测 47/0、属性测试 11/0；真实进程 failpoint 与镜像/恢复回归、存储规模样本、独立显式运行的后台队列样本，以及 SQLite 1k/10k/100k 均通过。双方各 8 次预热 / 200 次实测，100/1000/5000 块 Rust Bridge + JSON p95 加速 2.61x / 3.74x / 4.49x，响应体减少 95.4365% / 99.5406% / 99.9074%；门禁脚本及阈值未修改。原始 JSONL、Node 样本及远端日志在 `slow-97c880f/`，这些指标与上面的真实 WebKit IPC 分列。


## 本轮收口

最终运行时/工作流代码 `97c880f835658a4dea90656bf8ae90d23401554a` 的三条远端 CI **全部成功**，具体链接见上文，机器结果在本日 artifacts 的 `final-runs.json` 与 `state.json`。Consumer 包含正式 locked 全目标构建、确定性文稿/作用域回归、核心 Rust、宿主/共享依赖门禁、Selftest runner 故障测试、TS/Node、生产 parser fixture 和嵌入包一致性。完整远端日志保存在 `consumer-97c880f.log`。

原工作区的运行时、脚本和 workflow 文件与正式候选逐字节一致；原工作区 HEAD 仍为 `8788b56`，个人 Cargo.lock 和本地 patch 保留。正式候选目录工作树干净。后续验收证据及 spec/plan 状态仅回写原工作区，未另作代码修改，也未更新 main。

T7 的最终 CI 项完成。T6 的既有原生 harness/lifecycle 与真实 IPC 采样拆为已完成；正常真实文稿 GUI 的保存/恢复/重开与全链路规模、真实中文组字、Retry/设置遮罩/焦点及切换视觉行为仍未验，因此 T4/T6/T8 与 W1 整体保持部分实施。W2–W5 未启动。

用户已授权两项操作；本机工具仍返回 `Computer Use was not approved to use Digger Writing QA`，直接启动同时存在 LaunchServices/hiservices 失败。以上不是新增口头授权的请求，也没有把工具拒绝当作应用代码正确的证据；独立 macOS CI 自动化结果仅证明它实际覆盖的场景。
