# 01: 替身控件带、悬停显形与红点关闭

**需要构建：** 在 Snapshot Proxy 替身窗口内画出常驻模糊遮罩带与红黄绿控件簇；控件默认隐藏，指针进入替身时淡入、离开时淡出；隐藏时不占命中。接到真实窗口的关闭动作：先按替身矩形 reveal 并 activate，再 `AXPress(AXCloseButton)`，动作后进入宽限期并靠 `Vanished` 对账。黄/绿本票只画出禁用态，由 02/03 接线。

**阻塞于：** none

**Status:** ready-for-human

**Requires:** none

**Type:** task

## 验收

- [x] `spool-domain::presentation` 增加 `StandInControlsPresentationSpec`（按钮直径、间距、inset、band 尺寸/圆角/veil alpha/fade 指数/blur downscale、最小替身尺寸、淡入淡出时长、菜单尺寸、红黄绿颜色）；默认值取 spec §5.9 与 research §5；平台层不得硬编码这些值。红/黄/绿十六进制色值通过 `PresentationColor` 的 Rgba 变体（或等价纯值）承载。
- [x] `spool-domain` 增加两个纯布局函数：`standin_control_band` 返回 clamp 到 bounds 的 band 矩形（替身再小也返回）；`standin_control_cluster` 返回每个按钮的视觉/命中矩形与菜单 preferred origin，替身低于最小尺寸时返回 `None`。覆盖左上 inset、缺失控件左对齐、band clamp、1x/2x 无关性。
- [x] `spool-domain` 增加 `StandInControlCapabilities` / `ControlAvailability`；`StandInControlAction`（close/minimize/fullscreen）与 `StandInControl`。
- [x] `spool-config` / `LayoutConfig` 增加 `standinControls = { enabled = true, blur = true }`；严格解析、未知字段报错、类型错误报错；缺省与既有配置行为兼容。`enabled=false` 时不创建 band/控件、不读能力，行为与今天一致。
- [x] `WindowReading` 增加 `control_capabilities(window_id)`，默认 `Ok(None)`；`spool-platform` 用 `locate_window` + 按钮属性 + `AXPress` action + `AXEnabled` 实现 close/minimize/fullscreen 的 available/enabled 与 `is_full_screen`。`AXZoomButton` 不作为 fullscreen 依据。
- [x] 能力只在「消费 Dirty Mark 的 reconcile 边界」读取并缓存，每趟最多 2 个；任何该窗口的 `WindowFactChange`、替身 dismiss、Space 切换都使缓存失效。pointer 路径（MouseMoved/Down/Up/Dragged）零 `live_window` / 能力 AX 读取。
- [x] `spool-platform` 在替身窗口内新增 band 与控件层：z-order 为 snapshot → band 模糊副本 → veil → icon → controls；band 用截图左上区域的 downsample 模糊副本 + 2D alpha ramp（`(1-x/w)^p·(1-y/h)^p`）+ 中性 veil（默认 α=0.80）；截图刷新时重新生成；截图尚不可用时退化为纯 veil。`blur=false` 不画 band。band 在替身低于最小尺寸时仍按 bounds clamp 绘制。
- [x] 控件簇按能力绘制：close 可点，minimize/fullscreen 本票渲染为禁用态（灰、不可点）；缺失能力隐藏该按钮。glyph 只在单个按钮 hover 时出现；按下态加深。
- [x] Hover Reveal：指针进入替身且替身属于指针所在 Visible Space → `set_controls_visible(true)` 淡入；离开（且无菜单）→ false 淡出；跨 Space、Space 切换、显示器变化、Stage Manager 暂停、替身 dismiss、daemon stop 都立即隐藏并清状态。隐藏时没有命中矩形。
- [x] 点击路由：MouseDown 只记录 pressed、不聚焦真实窗口；MouseUp 仍在红点命中内才派发；MouseDragged 取消；派发前必须用窗口服务器 hit test 确认指针下顶层窗口是该替身的 NSWindow。隐藏时点击仍走既有 `stand_in_at` → 聚焦/激活真实窗口。
- [x] `WindowWriting` 增加 `close(window_id)`（默认实现返回 unsupported-ish 错误），`SystemWindowWriter` 用 `AXCloseButton` + `AXPress` 实现；`spool-testkit` / 测试 fake 记录调用。
- [x] 关闭走 reveal-first：按缓存替身矩形 `place_interactive` 真实窗口、`activate_window`，再 press；不得读真实窗口 live frame。reveal 的写入必须在插入 pending 之后直接走底层 writer。
- [x] Control Action Grace：派发前插入 pending；宽限期内该窗口的 `place/park/place_interactive` 被丢弃，且不再 `present`/`orderFront` 该替身（避免盖住已 reveal 的真实窗口/sheet）；其他窗口照常；`Vanished` 清除；超时 1.5s 清除并记 `Notice`；清除后 mark dirty。成员对账、`dismiss` 与移出 Space 不受影响。
- [x] 诊断：engine category 记 `standin control action`（control/action/outcome/reason）；desktop category 记能力读取与 AX press 失败；Accessibility 拒绝只记一次 Error 并隐藏控件。不新增 category/level。
- [x] 确定性测试覆盖：布局纯函数、配置解析、能力映射、hover 进出/跨 Space/暂停、隐藏点击走旧路径、可见点击只派发 close、z-order 不命中不派发、拖出取消、能力不可用/禁用不派发、grace 抑制与清除、close→Vanished 后替身 dismiss、pointer 路径零 AX 读、hover/menu 不产生窗口写。
- [x] `cargo test -p spool-domain -p spool-config -p spool-daemon -p spool-platform` 通过（按 owner 范围，未跑 swift/e2e；见 Answer）；提交前在最终代码树按 AGENTS.md 跑完整确定性套件（本票不跑真机）。
- [ ] 真机视觉项（待人工验收）：Chrome / Telegram / Notes 替身上 band 完全盖住截图原红绿灯、hover 淡入淡出、红点关闭生效；带未保存改动的 TextEdit 文档关闭时保存 sheet 可见。未运行前不写 PASS。

## Answer

**实现：** `StandInControlsPresentationSpec`（含 `PresentationColor::Rgba` 与 `rgba8`）、纯布局函数 `standin_control_band` / `standin_control_cluster`、能力值、`standinControls` 配置、AX 能力探测（按钮元素 + `AXPress` + `AXEnabled`，`AXMinimized` / `AXFullScreen` settable fallback，不读 `AXZoomButton`）、替身窗口内 band/veil/控件层、hover 显形、按下/拖出/抬起路由、z-order 守卫、红点 reveal-first 关闭（按 `SnapshotTarget.best_capture_size` 居中）、1.5s Control Action Grace 与替身 present 抑制。`AXEdited` 相关逻辑不在本票（owner 决策 6 属关闭策略细节，当前 close 一律 reveal-first，待 04 真机校准）。

**证据（最终代码树）：**

```shell
cargo fmt --all
cargo test -p spool-domain -p spool-config -p spool-platform -p spool-daemon
# spool-domain 222 passed; spool-config 35 passed; spool-platform 89 passed;
# spool-daemon 313 passed（另 4 个 bin/doc 0 test）
cargo test --workspace        # 全部通过
./scripts/check               # 通过（fmt/clippy/check-workspace/ledger/doc-contracts/hooks）
```

未运行：`swift test`、`./scripts/test-fast|test-contract|test-e2e`（owner 要求只跑相关测试）、`./scripts/test-system`（真机，跳过）。

**w-code-review 修复项：**

- 规范轴：`AccessibilityDenied` 诊断从 engine 改为 desktop（只报一次）；把 pressed 透明度、glyph inset、veil 位图尺寸、最小 downscale、disabled 色移入 presentation spec；删除未消费的 `material`/`blending`/`effect_state`/`glyph_color`；注释改回 GLOSSARY 的「Stand-In Controls」措辞（`traffic lights` 仅指真实窗口/截图像素）；删除 `clear_control_grace` 的死分支。
- 规格轴：band 增加 2D alpha ramp mask（不再硬边）；AX 拒绝时隐藏控件而非画灰；按下改为加深而非变淡；reveal 用 `best_capture_size` 居中；band 仅在截图/尺寸变化时重建；补 `controls_opacity` 探测事实；MouseDown 不再临时 hover，隐藏态点击确实回落到聚焦路径；补确定性测试（能力策略四组合与 fallback、隐藏点击聚焦、Vanished 清 grace 与替身 dismiss、reveal 居中、grace writer 抑制）。

**崩溃修复（2026-11-25）：** 首次合入后 daemon 在 `StandInControlLayers::new` 首次呈现替身时 SIGSEGV（`objc_lookUpImpOrForward`，崩溃报告 `spool-2026-11-25-001211.ips`）。根因：`CALayer.setContents` 收到的是 `CFRetained<CGImage>` 包装体的地址，而不是 `CGImage` 本身；图层把栈上的包装体当作 ObjC 对象 retain 时崩溃。修复为 `image_contents(&CFRetained<CGImage>)`，显式取 `image.as_ref()` 后转 `AnyObject`，四个 `setContents` 调用点统一走它；新增 `control_layers_attach_real_cgimage_contents_and_refresh_safely`，用真实 `CGImage`/PNG 走 `new → set_standin_size → set_snapshot → present`（旧代码在该测试下 SIGSEGV，修复后通过）。真机冒烟：以 `SPOOL_CONFIG_PATH` 指向极小容器配置启动自建 daemon，切换 Space（#1 → #3987 → #3794）触发多次替身呈现，daemon 保持 Active（PID 89677、Completed Reconciles 5）、无新崩溃报告；随后恢复原 Space 与回滚版 daemon（PID 91060）。

**真机验证步骤（待人工验收，未运行）：**

1. Chrome / Telegram / Notes 替身：默认只看到 band，截图原红绿灯不可辨；指针进入 ~0.12s 淡入，离开 ~0.18s 淡出。
2. 红点：单击后真实窗口先出现在替身矩形（动画从替身开始），随后关闭；TextEdit 未保存文档的保存 sheet 出现在替身位置；关闭期间无重新 park 抖动。
3. 极小替身（<84×36）：只有 band、无按钮、band 不溢出。
4. `standinControls.enabled = false` 时与改动前一致；`blur = false` 保留控件但不画 band；1x/2x、浅色/深色外观。
5. 真机确认 band 模糊副本方向与截图对齐（CG 位图往返的垂直方向未在确定性测试中验证）。
