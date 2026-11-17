# 04: Window-to-Space private bridge

**需要构建：** SIP-on、无 SA 的异步 WindowServer bridge，把一组窗口迁移到目标 Space，并以 membership 读回判定结果。

Status: resolved

- [x] 运行时探测 bridge 与 Objective-C class；符号缺失返回 Unsupported。
- [x] 一次操作接收整个容器子树的所有窗口，不使用公开 AX frame 写入冒充改属。
- [x] 超时内全部叶窗口 membership 读回目标 Space 才算 success。
- [x] 全失败与 partial 可区分，不报告虚假 success。
- [x] 单元 fake 覆盖 unsupported/failed/partial/success；真机 probe 记录证据边界。

## Answer

- SIP-on bridge 先尝试 bridged ObjC operation，再回退 `SLSMoveWindowsToManagedSpace`。
- 一次 dispatch 携带整个容器子树的窗口集合；EngineHost 等所有窗口 membership 读回目标 Space 后才提交。
- unsupported / failed / partial / moved 均独立报告；real-machine probe 增加 RM-SPACE-002。
- 本机 RM-SPACE-002 为 BLOCKED（缺少第二个 ordinary desktop Space），未冒充通过。

Review fix: macOS 27 bridged perform symbol 缺失时保留旧 SLS fallback；membership 完整后的 follow/geometry 失败分别返回 movedFollowFailed / movedGeometryFailed，不再复用 partial。RM-SPACE-002 已纳入 core suite；当前环境因缺少第二个 ordinary desktop Space 为 BLOCKED。
