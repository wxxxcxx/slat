# 12 — 锁定最低 macOS 版本

Type: grilling
Status: resolved
Blocked by: —

## Question

既然 macOS 14 不再要求支持，本次 Rust 迁移的最低 macOS 版本应定在哪一版？

## Answer

最低支持版本定为 **macOS 27**，对应当前运行环境的 `ProductVersion 27.0.1`。已用 SwiftPM 6.4 的临时包验证 `.macOS(.v27)` 可被解析并规范化为 `27.0`。

这条决定替代 macOS 14 支持要求：

- 后续实现必须把 `Package.swift` 从 `.macOS(.v14)` 改为 `.macOS(.v27)`。
- 同一提交必须更新 `.scratch/architecture-reset/spec.md` 中“最低支持版本从 13 提到 14”的历史事实，明确被本次迁移规格 supersede 为 27。
- macOS 14、15、26 的运行态兼容不再属于验收范围。
- ticket 13 已把生产 manifest 提到 `.v27`。
