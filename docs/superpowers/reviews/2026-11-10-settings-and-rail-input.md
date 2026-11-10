# 设置窗口首帧与图标栏输入修复

日期：2026-11-10。候选：`a843806e6eb822951e67d432e5104e4714c61894`，审核分支 `review/writing-workbench-20261106`。
当前状态：源码修复、本地回归及最终候选的远端 Consumer / Native 均通过。已安装 App 未替换。

## 图标栏单击误入拖动

共享壳已有 4px 位移阈值，但图标按下和光标坐标来自不同消息通道：先处理按下会记录旧坐标，随后收到新坐标时立刻超过阈值。UI 悬停消息在未过阈值时也可能提前修改排序。

主窗新增透明事件转发层，光标采样和图标按下/悬停进入同一有序消息批次；先采样，再向子控件转发事件，松手后立即结束手势。删除重复的全局壳鼠标订阅，保留窗口失焦/尺寸清理。UI 悬停只有超过阈值或已有实际排序/跨栏目标时才生效。显式程序化壳命令保持原行为。

真实生产控件事件回归覆盖左右两栏：旧光标为零时直接按下、正常选中、1px 抖动、阈值内错误同栏/跨栏悬停、松手后悬停，以及超过阈值后的同栏排序和跨栏落地。

## 设置窗口闪动

设置窗原先以可见占位尺寸创建，创建结果回来前还可能路由到主窗 UI；AppKit 绑定子窗口也可能提前将其显示。现在同步保留窗口身份，隐藏创建，绑定期间保持 alpha=0、关闭窗口显示动画，并在尺寸正确的设置首帧完成后统一恢复 alpha 与显示。关闭/重试使排队中的显示许可失效，旧窗口不能显示新会话或主窗内容。

单元回归覆盖隐藏创建、创建回包前视图路由、占位尺寸不能触发显示、正确首帧只触发一次，以及关闭和旧会话取消。新增原生 settings 自检：验证隐藏创建、绑定父窗/尺寸/透明度、首帧遮罩与卡片像素，并连续打开关闭三次；失败或超时均使 CI 失败。

## 验证及限制

正式依赖的 desktop all-targets check、fmt、4 项自检运行器故障测试通过。图标栏定向回归通过。完整并行 desktop 测试为 808 passed / 1 failed / 1 ignored，失败为未改动的群聊 `a_late_event_from_a_closed_page_cannot_reach_another_project` 的异步服务调用计数（2 对 1）；保留失败日志；完整串行复核为 809 passed / 0 failed / 1 ignored。不据此宣称并行套件全绿。

- 初版 [Consumer 42747377763](https://github.com/byteboyai/digger/actions/runs/42747377763)
- 初版 [Native 42747377053](https://github.com/byteboyai/digger/actions/runs/42747377053)
- [源码摘要与本地日志](artifacts/2026-11-10-settings-and-rail/)

未升级共享库 tag；原工作区的个人路径补丁保留。正式候选 lockfile 仅增加两个已有版本的 AppKit 直接依赖。未更新 main，未宣称完成旧写字台计划中真实中文 IME 等未验项。

## 原生首轮失败与修正

`12be638` 原生编辑器 28/0、Shell lifecycle 11/0、Usage 8/0；settings 在“隐藏创建”和“透明绑定/对齐”后未产生首帧完成消息并超时。证据保留在 `native-42747377053/`。修正为绑定完成后保持 alpha=0 将窗口排入显示队列，让 Metal 准备 drawable；正确尺寸首帧后才恢复 alpha=1 和焦点。初始占位窗口仍为隐藏创建，不使用固定延时。

`a843806` 设置单元测试 33/0，完整 desktop 串行测试 809/0，1 ignored；最终候选原生及 Consumer 均成功。设置窗三次连续开关均验证隐藏创建、透明绑定、正确 1024×674 首帧、恢复显示及首帧遮罩/卡片像素；编辑器 28/0、Shell lifecycle 11/0、Usage 8/0。两项远端运行的 headSha 和原生二进制 identity 均核对为 `a843806`。证据在 `native-42748410058/` 及两份 final-run.json。

- [Consumer 42748413456](https://github.com/byteboyai/digger/actions/runs/42748413456)
- [Native 42748410058](https://github.com/byteboyai/digger/actions/runs/42748410058)
