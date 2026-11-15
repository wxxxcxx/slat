# 22: 迁移 Stand-in、截图与四态代理

**需要构建：** 容器装不下真实窗口时，Rust daemon 能离屏停放窗口、呈现 Snapshot Proxy 或 Icon-Only Proxy，并在权限、Space、Mission Control 与截图刷新变化下保持现有四态行为。

Blocked by: 17, 20

Status: ready-for-agent

- [ ] 四态判定完整覆盖 Normal、Centered、Snapshot Proxy、Icon-Only Proxy。
- [ ] StandInPresenter、Stand-in 窗口属性、Mission Control 隔离、Space 切换和销毁顺序完成 parity。
- [ ] ScreenCaptureKit 截图在后台 worker 运行，权限错误可区分并降级为 Icon-Only，不阻塞 AppKit 主线程。
- [ ] Snapshot worker 的刷新、比例、最小尺寸、迟到回调与失效清理完成 parity。
- [ ] 真实系统 probe 覆盖截图、权限、Stand-in 属性和多 Space 行为。
- [ ] 相关 StandIn、ScreenCapture、LayoutSkip 与 overflow 场景有终态替代。
