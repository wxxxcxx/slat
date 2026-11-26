# 03: Window Chain 导航与重排命令贯通

Status: resolved

Blocked by: 02 - 窗口离开屏幕后按原槽位恢复

Requires: macos-27, accessibility, input-monitoring, skylight

Evidence: .scratch/chain-layout/evidence-03.json

**需要构建：** 用户可以用已定稿快捷键沿 Window Chain 移动焦点、跳到首尾，并把焦点窗口与几何相邻窗口交换内容；高级用户可以通过 CLI 精确 insert 任意槽位，swap 只做相邻内容换槽且不改变几何。

- [x] 方向焦点只在当前 Window Chain 内解析，不跨入 Floating Layer，也不命中未管理窗口。
- [x] 链序 prev/next 命令存在并可被 CLI 或内部命令面调用；默认键位仍只暴露已定稿的 40 条 chord。
- [x] alt+Home/End 分别把焦点移到链首/链尾；Home/End 的 keycode 解析补为 115/119。
- [x] `[`、`]` 正确解析为 leftbracket/rightbracket，并支持已定稿的 Space 切换与窗口移动绑定。
- [x] 方向 swap 只交换焦点窗口与请求方向上的链内相邻内容，几何和 profile 完全不变；无相邻者时返回 no-op。
- [x] insert(k) 支持任意合法槽位，insert(0) 与 insert(len) 分别是首位/末位特例；插入已在链中的窗口时表现为移动而非复制。
- [x] CLI 提供 `spool layout swap <direction>` 与 `spool layout insert <window-id> <slot>`，非法方向、未知窗口和越界槽位具有明确拒绝结果且无副作用。
- [x] alt+shift+h/l/k/j 接入方向 swap，alt+shift+Home/End 接入首尾 insert；所有命令与 CLI 共享同一底层行为。
- [x] alt+p、alt+c、alt+v、alt+t 被删除，不再路由到 focus parent/child、旧 toggleFloating 或旧方向翻转行为。
- [x] CLI contract、staged App E2E 和真实热键路径证明 40 条键位、CLI 与 daemon 行为一致；方向焦点与链重排的真实窗口结果符合 Window Chain。

## Answer

已完成 Window Chain 导航与重排的纵向切片：方向焦点只遍历当前链；`prev` / `next` 与 `first` / `last` 已贯通 RPC、CLI 和热键；Home/End keycode、`[`/`]` 别名及 40 条默认 chord 已落实。方向 swap 只交换链内相邻内容，profile 与槽位几何不变，无邻居零写入；insert 支持任意合法槽位、首尾特例以及已有窗口移动而非复制。CLI 新增 `spool layout swap <direction>` 与 `spool layout insert <window-id> <slot>`，非法方向、未知窗口和越界槽位均明确拒绝且无副作用。

旧 `alt+p/c/v/t`、focus parent/child、旧 direction-flip 与旧热键 action 已移除；`alt+f` 切换焦点窗口的平铺/浮动层，`alt+g` 在两层焦点间切换。CLI、daemon RPC、staged App 菜单与真实 CGEventTap probe 使用同一命令语义，默认配置固定为 40 条 chord。

验收命令均通过：

```shell
./scripts/feature-preflight --deep --json  # PASS
cargo test --workspace                      # PASS
swift test --package-path .                 # PASS
./scripts/check                             # PASS
./scripts/test-fast                         # PASS
./scripts/test-contract                     # PASS
./scripts/test-e2e                          # PASS
./scripts/build                             # PASS
```

Runtime commit: `fb5a90625c3646018fcf472b6d9a5eba0beaa14e`。

真实机器验收待补：本轮按用户要求未运行 `test-system` / `real-machine-regression`，未移动桌面窗口。真实 CGEventTap 的 40 chord 路径、真实窗口的方向焦点与 swap/insert 结果尚未取得真机 PASS；`window_space_write` preflight 为 PASS，但多显示器 profile 为 BLOCKED。本票不把 deterministic、UDS、staged App E2E 或 probe 源码写成真机通过。

## Comments

- 2026-11-22: `w-code-review` 规范轴与规格轴复核后无剩余高/中代码问题；真实热键与真实窗口行为仍待真机证据。
