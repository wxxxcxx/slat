# 03: Window Chain 导航与重排命令贯通

Status: ready-for-agent

Blocked by: 02 - 窗口离开屏幕后按原槽位恢复

Requires: macos-27, accessibility, input-monitoring, skylight

**需要构建：** 用户可以用已定稿快捷键沿 Window Chain 移动焦点、跳到首尾，并把焦点窗口与几何相邻窗口交换内容；高级用户可以通过 CLI 精确 insert 任意槽位，swap 只做相邻内容换槽且不改变几何。

- [ ] 方向焦点只在当前 Window Chain 内解析，不跨入 Floating Layer，也不命中未管理窗口。
- [ ] 链序 prev/next 命令存在并可被 CLI 或内部命令面调用；默认键位仍只暴露已定稿的 40 条 chord。
- [ ] alt+Home/End 分别把焦点移到链首/链尾；Home/End 的 keycode 解析补为 115/119。
- [ ] `[`、`]` 正确解析为 leftbracket/rightbracket，并支持已定稿的 Space 切换与窗口移动绑定。
- [ ] 方向 swap 只交换焦点窗口与请求方向上的链内相邻内容，几何和 profile 完全不变；无相邻者时返回 no-op。
- [ ] insert(k) 支持任意合法槽位，insert(0) 与 insert(len) 分别是首位/末位特例；插入已在链中的窗口时表现为移动而非复制。
- [ ] CLI 提供 `spool layout swap <direction>` 与 `spool layout insert <window-id> <slot>`，非法方向、未知窗口和越界槽位具有明确拒绝结果且无副作用。
- [ ] alt+shift+h/l/k/j 接入方向 swap，alt+shift+Home/End 接入首尾 insert；所有命令与 CLI 共享同一底层行为。
- [ ] alt+p、alt+c、alt+v、alt+t 被删除，不再路由到 focus parent/child、旧 toggleFloating 或旧方向翻转行为。
- [ ] CLI contract、staged App E2E 和真实热键路径证明 40 条键位、CLI 与 daemon 行为一致；方向焦点与链重排的真实窗口结果符合 Window Chain。
