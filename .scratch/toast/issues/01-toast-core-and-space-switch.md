# 01: Toast 载体、配置与 Space 切换提示

**需要构建：** 切换 Space 后，屏幕上方居中出现一段大字「3 / 4」，停留约 0.8 秒后淡出消失；只有一个 Space 时不出现；连续快速切换时后一条直接替换前一条；提示不拦截任何点击，静止后 Overlay 仍为零可见图层。

**阻塞于：** 无（实现排期：与 Item #150 票 03 同改 `overlay/`，必须先等 #150 票 03 合入 main）

**状态：** ready-for-agent

**依据：** `.scratch/toast/spec.md`

- [x] `spool-domain::presentation` 新增 `ToastPresentationSpec`（停留 800ms、淡出 300ms、上方居中 inset、字号随 `visible_frame` 高度成比例、`latest wins`）与 `ToastText`（一行主文本 + 可选副文本），字面常量集中在这里
- [x] 配置新增 `toast = { enabled, durationMs, position }`（默认 `true` / `800` / `"top"`，`position` 只接受 `top`），并出现在 `config effective` 与 `default.toml`
- [x] Interaction Overlay 上新增独立文件承载 Toast（`CATextLayer` + 淡出动画，动画完自删），**永不进入 `input_shape`**，几何写入走既有唯一漏斗；新文件同步 `scripts/check-workspace` 的 Apple token 白名单
- [x] `OverlayPanelFacts` 新增 `active_toast_count`，`visible_layer_count` 不计入在途 Toast
- [x] Space 切换落地后发 `ToastText`「当前序号 / Known Spaces 总数」；总数为 1 或 `toast.enabled=false` 时不发；切换失败/被拒绝时不发
- [x] 同一 Space 同一时刻最多一条：新 Toast 替换在途 Toast，不排队、不叠加
- [x] 测试：六类文案中的 Space 类逐分支（总数 1、总数 4、序号显示）；`panel_facts` 在 0/1 条在途 Toast 时的两条计数；新文件通过文件策略与唯一几何漏斗守卫；`enabled=false` 零 Toast
- [x] 真机项登记为 `待人工验收`：`3 / 4` 的位置与字号观感、快速连切替换、不拦截点击、静止态零可见图层
- [x] `cargo test -p spool-domain -p spool-platform -p spool-daemon -p spool-config` 全绿，`./scripts/check` 绿；未修改 `.scratch/toast/spec.md`、`docs/`、`GLOSSARY.md`
