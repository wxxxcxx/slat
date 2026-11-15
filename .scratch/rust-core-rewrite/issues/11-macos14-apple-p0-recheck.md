# 11 — 在 macOS 14 复验 Apple P0 兼容门

Type: task
Status: resolved
Blocked by: 10

## Question

在当前 macOS 27 的 P0 探针通过后，于真实 macOS 14.x 环境复跑保存的一次性 Apple P0 探针，确认最低支持版本不只“能编译”，而是运行态可用：

- P0-A：`.accessory`、`NSApplication.run()`、local/global mouse down/up 与 modifier 保留；
- P0-B：AX 通知、AX↔CGWindowID、position/size/minimized 读写、无响应应用超时；
- P0-C：SkyLight 符号、active/managed/window Space、constraints 稳定性与 fail-soft。

记录 macOS 版本/build、架构、权限、探针命令、原始日志和逐项通过/失败结果。若目标符号或行为在 macOS 14 不同，必须给出 Rust fallback 或把平台路线改判为 No-Go。不要以当前系统结果、`cargo check` 或最低部署版本声称 macOS 14 已通过。


## Answer

**Out of scope by maintainer decision on 2026-11-15.** macOS 14 runtime compatibility is no longer a requirement for this migration, so this ticket is closed without running the probes on macOS 14. The current-macOS P0 evidence in ticket 10 remains valid. The final minimum macOS version and the corresponding `Package.swift`/spec update are tracked as a separate scope decision, not as a macOS 14 compatibility gate.
