# 01 — 窄化 Window Activation：不再请求 ActivateAllWindows

Status: ready-for-agent
Blocked by: none
Requires: none

Type: task

## 目标

`WindowWriting::activate` 只把**目标窗口**交给系统焦点，不再请求把同一 App 的
其他窗口一起抬到前台。这是 [spec §5](../spec.md) 的实现；副作用面收窄后，
后续 Space 不变式才不会被"抬升全 App 窗口"破坏。

## 背景

`NSRunningApplication.activateWithOptions(.ActivateAllWindows)`
（`crates/spool-platform/src/appkit.rs:97-101`）是当前唯一的激活原语。
`ActivateAllWindows` 会把该 App **所有**窗口带到前台，扩大跨 Space 副作用：
目标窗口在可见 Space，也能顺带抬升同 App 在别的 Space 的窗口。

grill 结论（已查代码，不是假设）：所有调用方都只关心**一个具体窗口**——
`Focused`/`ToggledFloating`（`engine_host.rs:446-466`、`:424-442`）、
display focus（`:1231`）、容器跨屏 follow（`:1455`）、
`try_activate_focused_container`（`:2788`）、指针命中替身（`:2795`）。
`SystemWindowWriter::activate` 在 activate 之后已经执行
`AXRaise` + `AXMain=true` + `AXFocused=true`（`system_window_writer.rs:130-132`），
目标窗口的聚焦语义不依赖 `ActivateAllWindows`。
探针只断言 `application_is_active`（`spool_system_probe/restore.rs:441-452`）
或 `focused_window`（`focus_floating.rs:539-561`），没有任何调用方消费
"其他窗口被抬升"这一副作用。

## 范围

1. `crates/spool-platform/src/appkit.rs:97-101` `activate_application`：
   改为 `activateWithOptions(NSApplicationActivationOptions::empty())`。
2. `crates/spool-platform/src/appkit.rs:77-81` `activate_application_for_probe`：
   一并对齐为空 options（probe 跑在真实桌面，同样不该触发跨 Space 抬升），
   注释写明与 production 保持一致。
3. 新增一个纯函数 seam（例如 `activation_options()`）返回
   `NSApplicationActivationOptions`，两个入口都调用它；单测断言它**不包含**
   `ActivateAllWindows`。这样回归测试不依赖真实 AppKit 激活。

## 验收

- [ ] production 与 probe 的激活选项都不含 `ActivateAllWindows`。
- [ ] `SystemWindowWriter::activate` 仍保留 `AXRaise` / `AXMain` / `AXFocused`
      三连，顺序不变。
- [ ] 新增单测覆盖激活选项；`cargo test -p spool-platform` 通过。
- [ ] 代码注释记录"为什么不使用 ActivateAllWindows"，指向 ADR-0026。

## 测试范围

只跑 `cargo test -p spool-platform`。不跑 workspace 全量。

## 不在范围

- 不改 `WindowWriting` port 签名，不引入 Space 判据（那是 02/03）。
- 不改 `AXRaise`/`AXMain`/`AXFocused` 的既有语义。
- 不新增真实 AppKit 窗口测试。

## Answer

（未实现）
