# 06: 焦点环观感重做（现在像一块蓝色遮罩盖上窗口并闪一下）

**需要构建：** 点窗口时看到的是一圈**贴住窗口真实外缘**的细发光，柔和淡出，不遮挡窗口内容、不闪；浮窗与多环并发保持现有行为。

**阻塞于：** 无（焦点环已合入 main）

**状态：** ready-for-agent

**依据：** ADR-0038 2026-12-06 Amendment（焦点环是 Overlay 瞬态过渡层）；owner 真机反馈（Item #156）

## 真机现象（owner 原话）

「B 7 出现了，它不是一个环，看起来像一块蓝色的遮罩盖在窗口上面，然后会闪烁一下。我感觉光环不是很好。」

## 已知实现（供定位，不是结论）

- 呈现常量：`crates/spool-domain/src/presentation/focus_ring.rs`（`FOCUS_RING_OUTSET = 8`、`FOCUS_RING_STROKE_WIDTH = 2`、`FOCUS_RING_GLOW_RADIUS = 10`、`FOCUS_RING_GLOW_OPACITY = 0.55`、`FOCUS_RING_ALPHA = 0.9`）。
- 平台：`crates/spool-platform/src/overlay/focus_ring.rs`（`CAShapeLayer`、`setFillColor(None)`、`setStrokeColor`、`setShadowOpacity(spec.glow_opacity)`、`setShadowPath`、`CABasicAnimation("opacity")`）。
- 可能成因（**需要你在真机上先确认，不要只改参数**）：
  1. **遮罩感**：`shadowPath` 与填充路径不一致，或 layer frame 覆盖整窗而阴影在层内被裁 → 观感像色块；也可能是 `masksToBounds`、`shadowOpacity` 偏高 + 强调色半透明导致整块发蓝。
  2. **闪一下**：`CABasicAnimation` 的 `fromValue` 未设（起点取当前值）或 `isRemovedOnCompletion` + 首帧未禁用隐式动画 → 第一帧跳变；或 layer 加入后先以默认 `opacity` 显示一帧再起动画。
  3. 若面板本身在环之外还有一层常驻颜色，则问题不在环。

## 验收标准

- [ ] **先诊断再改**：用一次性探针或日志把「修饰后的 layer 几何 / fill、stroke、shadow 的实际取值 / 动画 from-to / 首帧 opacity」记录下来，写清「遮罩感」与「闪一下」各自的确切成因（`/tmp/facts-150-ring-look.md`），再动手
- [ ] 观感目标：环只是**窗口外缘一圈约 2pt 的细线 + 外侧柔和光晕**，窗口内容零遮挡；进入即满强度、淡出到 0，无首帧跳变；去掉造成色块感的任何填充/层内阴影
- [ ] 参数与依据写进 `spool-domain::presentation`（不留平台侧魔法数）；`focusRing = { enabled, color, durationMs }` 语义不变
- [ ] 多环并发、每 Space 上限 8、浮窗环、`active_focus_ring_count` 与静止态零可见图层不变
- [ ] 测试：几何（外缘外扩量、描边宽度不变形）、动画起点为满强度、`enabled=false` 不播、并发上限
- [ ] ADR-0038 Amendment 若参数语义变化则同步（只改「观感常量」不必新增 Amendment，改「环的构成」才要）
- [ ] 真机项登记为 `待人工验收`：环像细发光不像色块、不闪、浮窗环、多环并发
