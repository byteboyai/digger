# Files 触摸板右键排查

- 日期：2026-11-09
- 状态：Control＋单击兼容缺口已复现并修复；用户实际使用手势尚待确认，真实双指轻点故障未确证修复。

共享树仅响应 `mouse::Button::Right`，当前 winit macOS 实现按 NSEvent 的 buttonNumber 分类，并不将 Control＋左键自动归为右键。实际 Files widget 回归在改动前复现：普通次级按键能发出菜单消息，Control＋单击没有菜单消息。

Digger Files 视图增加 macOS 手势适配：进入共享树之前，将 Control＋左键的整段按下/松开转换成次级按键。提前松开 Control 仍保持同一手势。这样根目录/文件不会同时被选中、武装拖拽、双击打开或折叠。真实 Right 事件及普通左键仍原样传递；焦点丢失清空修饰键状态。共享库和个人 Cargo 配置/锁未修改。

回归在真实生产 Files 视图上覆盖根目录和文件、两次连续右键、Control 提前松开、普通左键。正式无个人 patch 的隔离候选（基线 `97c880f` 加本次三个文件）完整桌面库测试：798 passed / 0 failed / 1 ignored。失败前证据、正式测试日志和本次源码摘要在 `artifacts/2026-11-09-files-trackpad/`。本次修复已随面板圆角修复提交 `cc7dcd3` 并推送审核分支；该提交的 Consumer / Native 均成功。最终候选 `e8bf869` 补齐图片归档和路径测试进程隔离，Control-click 运行时代码未变，最终 Consumer / Native 均成功；最新结果见[圆角审核](2026-11-09-panel-corners-audit.md)。11 月 7 日的远端 CI 不作为本次修改的结果。

只读配置核对显示内置/蓝牙触摸板 `TrackpadRightClick=1`，没有修改系统设置。通过 computer-use 技能检查正在运行的已安装 Digger：工具能读取窗口，合成点击回报 `unverified / synthetic_input`，原生菜单不受该 provider 的语义观察支持，不能据此确认硬件手势或菜单出现。未替换已安装应用，也未将它算作本次代码的实机验收。
