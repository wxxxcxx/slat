# 22: 迁移 Stand-in、截图与四态代理

**需要构建：** 容器装不下真实窗口时，Rust daemon 能离屏停放窗口、呈现 Snapshot Proxy 或 Icon-Only Proxy，并在权限、Space、Mission Control 与截图刷新变化下保持现有四态行为。

Blocked by: 17, 20

Status: resolved

- [x] 四态判定完整覆盖 Normal、Centered、Snapshot Proxy、Icon-Only Proxy。
- [x] StandInPresenter、Stand-in 窗口属性、Mission Control 隔离、Space 切换和销毁顺序完成 parity。
- [x] ScreenCaptureKit 截图在后台 worker 运行，权限错误可区分并降级为 Icon-Only，不阻塞 AppKit 主线程。
- [x] Snapshot worker 的刷新、比例、最小尺寸、迟到回调与失效清理完成 parity。
- [x] 真实系统 probe 覆盖截图、权限、Stand-in 属性和多 Space 行为。
- [x] 相关 StandIn、ScreenCapture、LayoutSkip 与 overflow 场景有终态替代。


## Answer

已完成 Rust 四态代理、替身呈现与后台截图切片。实现复用 17 的 `WindowTileState`/`LayoutMemory` 与 20 的 per-Space/事件生命周期，没有建立第二套 domain 规则。

- 四态：Normal、Centered、Snapshot Proxy、Icon-Only Proxy；恢复 8pt 最小尺寸容差、最佳截图尺寸、离屏锚点与四种 `offscreenCorner`。
- 替身：Rust `StandInPresenter` port、生产 AppKit `SystemStandInPresenter`；`level = normal`，`collectionBehavior = transient | ignoresCycle`，不加入所有 Space。布局仍保持 present-before-park，回收路径按窗口恰好 dismiss 一次。
- 截图：生产 `SystemCapture` 使用 ScreenCaptureKit 单窗口截图并编码 PNG；截图线程只接收值命令、返回值事件，不持有 `EngineState`。
- Worker：按容器比例调整离屏窗口后截图，500ms 刷新；记录最后捕获比例，未变化时不重复写几何；generation 同时保护迟到回调、目标更新、Icon-Only 降级和销毁后的复活。
- 窗口移除、切 Space、暂停和停止都会清 snapshot target 与替身；Space 切换先 `dismiss_all()` 再换树和首趟布局。

验证：

- `cargo test --workspace`
- `cargo test -p spool-domain layout::tests`
- `cargo test -p spool-domain capture::tests`
- `cargo test -p spool-daemon snapshot_worker::tests`
- `cargo test -p spool-daemon standin_host::tests`
- `cargo test -p spool-daemon engine_host::tests`
- `./scripts/check`
- `./scripts/test-fast`
- `./scripts/test-contract`
- `./scripts/test-e2e`
- `./scripts/test-system`

真机证据（macOS 27.0.1 / build 26A434 / arm64）：

- Accessibility 与 Screen Recording 均 granted。
- ScreenCaptureKit 对 helper 窗口返回 `1400x1000` PNG，共 `46360` bytes。
- 生产替身窗口属性：`level=0`、`transient=true`、`managed=false`、`canJoinAllSpaces=false`。
- 当前 display 报告 4 个 managed Spaces，helper 属于当前 active Space；替身 present 后执行两次 dismiss，最终无残留替身窗口。合并 ticket 18 后同一 probe 还通过真实焦点导航与 focus backdrop 检查。
- Normal、Centered、近最小值 Centered、Snapshot Proxy、Icon-Only Proxy 判定在真实约束上均通过。

证据边界：

- 自动化没有实际从当前 Space 切到另一个 Space，以免扰动用户桌面。真实证据覆盖当前多 Space 清单、active Space 归属、替身创建/销毁和 transient 属性；`engine_host` 的 fake port 测试证明旧 Space 的 dismiss 严格先于新 Space 的 present。
- 没有自动发送 F3 检查 Mission Control 铺排；真机证据断言 `.transient` 且非 `.managed`，但未把属性检查冒充成完整 Mission Control 交互验证。
- 当前机器 TCC 已授权，拒绝路径由 fake capture 的 `CaptureFailure::PermissionDenied` 与 Icon-Only 降级/恢复测试覆盖；probe 在未授权时以可区分 permission failure 退出。

### Review follow-up

产品视觉与策略已从 platform adapter 移入 `spool-domain::presentation`；platform 仅映射显式 specs。真机 probe 实际切换到另一个 Space 并恢复原 Space，输出 `space_switch=passed`。
