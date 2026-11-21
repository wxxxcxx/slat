# 06: 建立私有写能力卡和可逆真机探针

Status: resolved

**需要构建：** 当维护者考虑用一个 SIP-on 私有写 API 加速窗口操作时，可以运行统一的能力卡测试：保存原状态、执行写入、读取真实状态、恢复并再次验证；只有实际改变、稳定、可恢复、可重复的能力才会被标记为 eligible。

**阻塞于：** 01 - 建立 WindowServerAccess 并打通单窗口 frame 私有读取


- [x] 能力卡独立覆盖 frame、alpha、sub-level、tags、transform、order、brightness 和 Space 写入候选。
- [x] 每个候选在调用前后读取真实状态，并在 `defer` 等退出路径恢复原状态。
- [x] 每次候选至少连续执行 20 次，检查累计偏移、重复 tag、残留图层和状态泄漏。
- [x] 返回 `0` 但目标状态未变化的能力被明确标记为 rejected，不能进入生产 dispatcher。
- [x] brightness 必须通过截图或像素差证明实际视觉变化，不能只依据返回值。
- [x] Space 写入候选必须在多 Space 环境中做可逆 membership 验证。
- [x] 输出结构化能力结果，包含 API、预期能力、实际 readback、稳定性、恢复结果和准入结论。
- [x] 能力测试本身不修改生产行为；未准入 API 不存在生产调用入口。
- [x] 测试和文档明确记录当前已证伪的第三方窗口写入候选。

## Answer

- 在 `SpoolOS` 内部新增统一 `CapabilityCardRunner`：默认连续执行 20 次，每次写入后独立 readback，检查实际变化、跨轮稳定性，并在退出路径恢复基线。
- 结果结构 `CapabilityCardResult` 包含 API、能力、迭代数、实际 readback、稳定性、恢复结果、`eligible/rejected/unavailable/unverified` 结论与原因。
- 生产目录独立覆盖 `frame`、`alpha`、`subLevel`、`tags`、`transform`、`order`、`brightness`、`space`。原始 dlsym、C/CF 类型和写入函数全部留在 OS 层私有 adapter 中，不进入 `WindowWriting` 或 Core。
- move/alpha/sub-level/tags/transform/order 候选会保存原状态、执行候选写入、真实 readback、再恢复；返回 `0` 但状态未变化的候选判为 rejected。
- brightness 当前固定 `unverified`：没有像素差证据提供器时不允许依据返回值准入。
- Space 候选要求 `--alternate-space`、目标基线恰好一个 Space、整个进程的所有普通窗口共享同一基线 Space，且与目标 Space 不同，才执行可逆 membership 测试。
- 新增维护者可执行工具 `spool-windowserver-lab`，支持 `--list` 与 JSON 输出；使用说明在 `docs/reference/windowserver-capability-lab.md`。
- 测试覆盖 eligible 的 20 次/稳定性/恢复协议、no-op、漂移、write error、restore failure、brightness 缺少视觉证据、Space 缺少可逆环境，以及 8 类能力全覆盖。
- `spool-windowserver-lab --window-id 0 --pid <current>` smoke 正常输出完整 JSON；没有对用户真实窗口执行写探针，避免主动改变其 alpha/tags/order/Space。已证伪结论沿用 `docs/reference/` 中 2026-11-14 的真机记录。
- `swift test --package-path .`：279 tests / 48 suites，全绿。

未覆盖：brightness 的像素证据 adapter 仍不存在，因此它保持 `unverified`；实际执行能力卡必须由维护者显式指定目标窗口。

## Comments

- 分诊（2026-11-21）：本票的 Swift 实现随 Rust core rewrite 移除，`CapabilityCardRunner` 在 `crates/` 中已不存在。结论保留为历史记录；当前的写入协议与可逆性判据由 ADR-0013 与 `write-protocol-without-readback` 承载。
