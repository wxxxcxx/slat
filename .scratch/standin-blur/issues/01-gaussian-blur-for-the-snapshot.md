# 01: 替身快照加高斯模糊，强度可配置，默认轻

**需要构建：** 替身窗口里显示的那张截图**整体带高斯模糊**，一眼能看出它是替身而不是真实窗口；模糊强度可配置；默认给一个较轻的值（默认 6pt）。

**阻塞于：** 无

**状态：** ready-for-agent

**依据：** ADR-0025（替身显示快照）、Item #159

## 已知实现位置

- 捕获：`crates/spool-platform/src/system_capture.rs`（ScreenCaptureKit → `CGImage`）。
- 呈现：`crates/spool-platform/src/system_standin/presenter.rs`（把快照设进替身图层）、`standin_controls/band.rs:214` 的 `blurred_band_image`（**注意：它其实是「降采样 + 低插值质量」的近似，不是真模糊**，只用于标题带）。
- 配置：`standinControls = { enabled, blur }`（`crates/spool-domain/src/config.rs:181-193`）。

## 设计（已定，照此实现）

1. **在哪里做**：在**捕获之后、交给呈现层之前**做一次整体模糊，使替身的主图与标题带取自同一张已模糊的源图（避免两处模糊参数不一致）。
2. **怎么做**：**不新增 Apple 框架依赖**。已用 `CGBitmapContext` 把 `CGImage` 解成 RGBA 缓冲（`band.rs` 已有同类代码），在其上做**可分离盒式模糊 ×3 遍**（≈ 高斯），半径按「points × backing scale」换算成像素；`radius = 0` 表示不模糊。理由：CoreImage 的 `CIGaussianBlur` 需要新增 `objc2-core-image` 依赖，而这段数学很小、可测；将来若要换 CIGaussianBlur 是一次内部替换。
3. **配置**：`standinControls.blur` 同时接受两种写法——
   - 布尔（**兼容**既有配置与 `true`/`false` 语义）：`true` → 默认半径，`false` → 关；
   - 对象：`{ enabled = <bool>, radius = <f64> }`，`radius` 单位 pt，`0` = 关，上限夹到 40pt。
   默认：`enabled = true`、`radius = 6`。错误的类型/负值仍报错（值/类型错误规则不变）。
4. **性能边界**：模糊只在捕获那一次发生（不是每帧）；一张 1000×700 的图 3 遍盒式模糊在 release 下应在 20ms 量级。若实测超预算，允许先 2× 降采样再模糊、呈现时放大（观感等价，成本 1/4）。
5. **纯函数可测**：`gaussian_like_blur(rgba, width, height, radius)` 放在 `spool-platform` 的可测模块里（或 `spool-domain` 若无需 AppKit 类型），用合成图断言「边缘软化半径随参数单调」。

## 验收标准

- [ ] 替身主图经过模糊；`blur.radius = 0` 或 `enabled = false` 时与今天完全一致（逐像素不变）
- [ ] 配置两种写法都接受：`blur = true/false` 与 `{ enabled, radius }`；默认 `enabled = true, radius = 6`；非法值报错
- [ ] 纯函数测试：半径单调性、半径为 0 恒等、边界不越界、alpha 处理正确
- [ ] 图层事实测试：开启模糊时替身图层持有的是已模糊的图像（可用既有 `standin_controls/tests.rs` 或 `system_standin/types.rs` 的 facts 扩展一个字段）
- [ ] 性能：给出一次 1000×700 模糊的实测耗时（写进回报，不设硬门禁）
- [ ] `cargo test -p spool-domain -p spool-platform`、`./scripts/check` 全绿；**不新增依赖**；未改 `crates/spool-cli`、动画、焦点环、Monocle、Toast
- [ ] 真机项登记为 `待人工验收`：替身与真实窗口一眼可分、默认模糊不过度、调大后明显仍可读
