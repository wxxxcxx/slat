# 12 — 默认修饰键改为仅 Option

Status: resolved
Blocked by: —

Type: task

## 目标

默认热键和拖动换位不再使用 `Command+Option`，统一改成只按 `Option`。`Command+Option` 必须视为普通拖动，不再武装换位。

## 背景

用户报告按住 `⌘⌥` 拖动编辑器时，Chrome 与 Finder 等应用一起消失；已确认这些应用被系统标记为 Hidden，而不是窗口关闭或 Spool 移出屏幕。即使用户没有按 `H`，Command 组合仍与 macOS/前台应用行为存在不可接受的冲突。

## 修复

- 内置 `default.lua` 的 12 个全局热键由 `cmd+alt+…` 改为 `alt+…`。
- 真实窗口拖拽与 stand-in 拖拽都只接受精确的 `[.option]`。
- 单 `Command`、`Command+Option`、`Option+Shift` 和不带修饰键的拖动都不武装换位。
- README、GLOSSARY 与当前布局/配置规格同步为 Option 语义。

## 测试

- 默认 Lua 配置解析出的 12 个 chord 全部为 `alt+…`。
- 真实窗口与 stand-in 在精确 Option 下仍能拖放换位。
- `Command+Option` 不再触发真实窗口或 stand-in 换位。
- `swift test`：311 tests / 54 suites 全绿。
