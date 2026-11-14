# WindowServer 私有写能力卡

`spool-windowserver-lab` 是维护者工具，不是用户 CLI。它只用于验证一个候选私有写 API 是否真的改变第三方窗口状态，并且能否稳定恢复。

```sh
swift run spool-windowserver-lab --list
swift run spool-windowserver-lab \
  --window-id <CGWindowID> \
  --pid <owner PID> \
  [--alternate-space <SpaceID>]
```

每张卡默认执行 20 次，记录每次真实 readback，并在退出路径尝试恢复基线。输出为 JSON，包含：

- `api` 与 `capability`
- `iterations`
- `observedReadbacks`
- `stable`
- `restored`
- `verdict`：`eligible` / `rejected` / `unavailable` / `unverified`
- `reason`

仅 `eligible` 的能力允许后续进入生产 dispatcher。返回值 `0` 本身不是证据。

## 当前卡片

| capability | API | 准入要求 |
| --- | --- | --- |
| frame | `SLSGetWindowBounds` + `SLSMoveWindow` | visual/CG frame 与 AX/app frame 最终一致 |
| alpha | `SLSGetWindowAlpha` + `SLSSetWindowAlpha` | getter readback 变化并恢复 |
| subLevel | `SLSGetWindowSubLevel` + `SLSSetWindowSubLevel` | getter readback 变化并恢复 |
| tags | iterator tags + set/clear tags | 无重复 tag、恢复成功 |
| transform | `SLSGetWindowTransform` + `SLSSetWindowTransform` | transform readback 变化并恢复 |
| order | CG 完整层序 + `SLSOrderWindow` | 真实层序变化、完整恢复 |
| brightness | `SLSSetWindowListBrightness` | 必须另有截图/像素差证据；当前为 `unverified` |
| space | `SLSCopySpacesForWindows` + `SLSProcessAssignToSpace` | 多 Space 可逆 membership；整个进程的所有普通窗口必须共享单一 baseline Space 才能自动恢复 |

2026-11-14 的 macOS 27 SIP-on 实测记录见：

- `docs/reference/window-move-without-animation.md`
- `docs/reference/macos-window-management-api-capabilities.md`

当前已证伪并必须保持生产禁用的候选包括 move、transform、alpha、sub-level 和 sticky tag 写入。能力卡不会修改生产行为。
