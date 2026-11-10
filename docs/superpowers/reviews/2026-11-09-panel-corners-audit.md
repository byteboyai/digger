# Digger 面板圆角全面检查

- 日期：2026-11-09
- 运行时代码：`cc7dcd31bf5babe7ce92c825e4902214f7ac36a2`
- 最终候选：`e8bf8695c644b7d8425e474be123cfe2958401fa`（含 CI 图片上传修正和路径测试进程隔离；圆角运行时代码不变）
- 分支：`review/writing-workbench-20261106`；main 未更新，已安装 App 未替换。
- 状态：本轮圆角修复完成。最终提交的正式依赖 Consumer / Native 均通过，256 张远端渲染图已核对；当前安装版尚未替换。

## 结论与统一规则

截图中的外框/子背景叠加问题不是简单缺少 `radius`。共享壳已有 8px 圆角，但 iced `container.clip(true)` 是矩形裁剪，方形子背景仍会盖住外角。原生 WebView 在 iced 上方，也不能靠 iced 蒙层裁剪。放大态的圆角描边同样会被贴边内容盖住。

外侧沿用 byteui 区域令牌的 8px 圆角；配对面板的内部接缝保持直线，不给每个 slot 独立加一圈圆角。Digger 的统一 `panel_surface` 在正常面板内容绘制后修整四个外角，位置与共享壳的 margin/padding 对齐，颜色取窗口根底色。放大态沿用现有 10px（随 UI scale 缩放）的圆角和描边，并预留同源内边距。列表、终端网格、分栏拖拽和原生内容坐标都使用对应的内部矩形。

原生页面只在碰到圆角时让出安全区域；已有足够侧边距的页面不增加空隙。没有对工具栏、状态栏、图标栏、分隔线、卡片/按钮等不同层级强行套统一半径。

## 逐面板结果

| 面板 | 发现 | 修复/核对 |
|---|---|---|
| 项目 | 信息列/预览的方形底会覆盖整个区的外角 | 接入统一外轮廓；预览原生页面核对安全边距 |
| Files | 树和预览共用外框，单独补 radius 会在中缝冲突 | 外角统一修整，中缝保留直角；原有触摸板修复一并入候选 |
| 待办 | 分类/内容背景直角；原生任务区独立于 GPU 裁剪 | 统一外轮廓，原生区应用同源安全边界 |
| 写字台 | 顶栏/页面直角，WebView 全宽贴底 | 统一外角，页面底部避让圆角；正常/放大生命周期期望同步更新 |
| Agent | 列表/终端背景方形，放大后网格会按旧面积计算 | 统一外轮廓；网格和分栏拖动改用放大框内部面积 |
| 会话 | 列表/Review 背景直角，缩放时原有 padding 未必足够 | 统一外轮廓，Review 边界按实际圆角安全范围处理 |
| 群聊 | 列表背景盖住外角，原生聊天页有独立边距 | 统一外轮廓，保留已有安全边距并核对实际范围 |
| 浏览器 | 工具栏/网页槽直角，收藏夹模式也需核对 | 统一外轮廓；网页区在工具栏/侧栏计算后避让外角 |
| 用量 | 无数据/配对/收起三态共用矩形背景，原生图表全宽贴底 | 三态统一外轮廓，图表边界避让底部外角 |

## 验证证据

- 正式锁、无个人 patch 的隔离候选：workspace all-targets locked check 通过；桌面库 **803 passed / 0 failed / 1 ignored**；fmt 和 diff 检查通过。
- 真实生产壳/面板视图经 tiny-skia 软件后端渲染，检查四角输出像素；不是通过扫描源码里有没有 radius 来验收。
- 九个面板，左右栏搬移、列表展开/收起（按各面板规则）、普通/放大态，共 64 个布局；深/浅主题 × UI scale 0.5/1/2，共 **384 次渲染**，全部通过。
- 实际夹具包含临时项目和文件；部分面板是空态或加载/服务未连接态。软件图像不包含真实 WKWebView 页面，不能当作全部业务状态或原生页面像素验收。
- 负向对照：仅移除角部处理后，同一像素回归在群聊外角稳定失败；随后恢复最终源码，再跑正式验证。原始日志保留。
- 原生安全矩形几何回归独立检查页面四角位于圆角轮廓内、已有足够边距的页面不变，以及极小矩形不产生负尺寸。
- 放大态补终端网格和分栏鼠标坐标回归；生命周期的独立手算矩形同步反映正常 7px 底部留白和放大 10px 内框。
- Consumer 新增上述回归入口，并上传软件渲染图。新增 tiny-skia 仅为 dev-dependency，版本与现有后端一致，未更改共享库 tag 或个人 patch。

证据目录：[artifacts/2026-11-09-panel-corners](artifacts/2026-11-09-panel-corners/)。包含源码摘要、正式日志、负向对照、六组像素矩阵日志及实际渲染图概览。

- [普通态九面板概览](artifacts/2026-11-09-panel-corners/normal-overview.png)
- [放大态九面板概览](artifacts/2026-11-09-panel-corners/maximized-overview.png)
- [深色圆角细节](artifacts/2026-11-09-panel-corners/corners-dark-zoom.png)
- [浅色圆角细节](artifacts/2026-11-09-panel-corners/corners-light-zoom.png)

## 本次远端运行

- [Consumer check 42561964544](https://github.com/byteboyai/digger/actions/runs/42561964544)：**成功**；图片上传目录错误，后续流程提交单独修正并重跑。
- [Native writing verification 42561964437](https://github.com/byteboyai/digger/actions/runs/42561964437)：**成功**。harness 28/0、Shell lifecycle 11/0、Usage lifecycle 8/0；真实 NSView 的位置/大小与更新后的独立手算矩形一致。构建 source SHA 已核对，日志及二进制摘要在 `native-ci/`。

没有把 11 月 7 日另一 SHA 的绿灯当作本次代码的结果。本次也不宣称已替换当前安装版本或完成正常真实文稿 GUI/中文 IME 等原计划中的未验项。


正式依赖的本地候选也已构建完成（未启动、未替换已安装应用），构建路径和 SHA-256 记录在 artifacts 的 `local-build.json`。本地原工作区 HEAD 仍为 `8788b56`，个人 path patch 保留；Cargo.lock 仅在 Digger desktop 的 dev-dependency 清单追加既有 tiny-skia，不替换成正式候选锁。


### CI 图片归档修正

`cc7dcd3` 的 Consumer 和 Native 均成功，Consumer 四组实际像素回归也已执行（256 次渲染）。但 Cargo 单元测试的工作目录是 `crates/desktop`，上传步骤误找仓库根下的 `artifacts/panel-corners/`，因此未附图。后续仅将上传路径改为 `crates/desktop/artifacts/panel-corners/`，不更改产品或测试行为；最终候选重新执行 Consumer/Native，并确认附件存在后收口。


最终候选 `542b06b85612005afb12258836cb29ade3070426` 的 [Native writing verification 42585107257](https://github.com/byteboyai/digger/actions/runs/42585107257) **成功**，harness / Shell lifecycle / Usage lifecycle 仍分别 28/0、11/0、8/0。`native-final/identity.json` 已核对源码 SHA；本地运行时文件和候选逐字节一致，个人 patch 保留。最终 Consumer 为 [42585107677](https://github.com/byteboyai/digger/actions/runs/42585107677)，待确认通过及图片附件存在。


### 路径测试并发串扰修复

`542b06b` 的 Consumer 已完成圆角/触摸板/文稿回归并成功上传 **256 张渲染图**；随后核心 Rust 阶段在 `digger-paths::tests::shell_path_is_under_config` 失败。保留日志 `consumer-542b06b-failed.log`。原因是原有 `data_dir_env_moves_every_path_together` 测试对整个测试进程 `set_var/remove_var("DIGGER_DATA_DIR")`，与其它并行路径断言互相串扰，原注释“单线程”不符合 Cargo 默认行为。

`e8bf869` 只把这项环境覆盖验证移到独立测试子进程，通过 Command.env 设置子进程环境。原有路径断言全部保留，生产路径函数不变，默认并发度不变。正式依赖下 13 项路径测试通过，再以 8 个测试线程连续运行 30 轮，交替使用默认根和调用方覆盖根，390 项测试执行全部通过。新候选的 Consumer 42587015321、Native 42587015056 正在运行，结果完成后补录。


## 最终结果

最终提交 `e8bf8695c644b7d8425e474be123cfe2958401fa` 的两条 CI **全部成功**：

- [Consumer 42587015321](https://github.com/byteboyai/digger/actions/runs/42587015321)：含路径测试隔离、圆角/触摸板回归、正式构建、文稿与核心 Rust、依赖门禁及前端/嵌入包检查。`panel-corners-42587015321` 附件包含 **256 张 PNG**，已实际下载核对；样例保存在 `ci-final-samples/`。
- [Native 42587015056](https://github.com/byteboyai/digger/actions/runs/42587015056)：编辑器 28/0、Shell lifecycle 11/0、Usage lifecycle 8/0，源码与实际二进制身份已核对，见 `native-e8bf869/`。

正式本地桌面库 803/0（1 ignored）、六组圆角矩阵 384 次通过；路径包 13/0，并行压力验证 390 次通过。运行时源码与审核候选逐字节核对，正式锁与个人 patch 验证范围分列保留。修复只推送审核分支，main 未由本任务更新。日志、最终运行元数据和附件统计在 `state.json` / `final-runs.json`。

这完成本轮九个主面板的圆角修复和自动验收。当前运行的已安装 App 没有被替换，新的可执行构建身份在 `local-build.json`；真实文稿完整 GUI/中文 IME 等旧写字台计划未验项仍独立保留。
