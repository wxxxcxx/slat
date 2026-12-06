# 02: Toast 其余五类场景与 ADR/GLOSSARY 收口

**需要构建：** 开关 Monocle、开关平铺、被 Stage Manager 暂停、循环比例预设、切换窗口层级、在多显示器上聚焦或移动容器——这几类操作都会出现对应的一行大字提示（`MONOCLE ON`、`TILING PAUSED — <原因>`、`0.618`、`FLOATING`、显示器名），单显示器时不显示显示器提示；所有提示都遵守同一条「状态实际改变后才发、失败不发」的规则。

**阻塞于：** 01「Toast 载体、配置与 Space 切换提示」；其中 Monocle 两条文案还阻塞于 Item #150 票 05（Monocle 本身）

**状态：** ready-for-agent

**依据：** `.scratch/toast/spec.md`

- [ ] `ToastText` 新增五类文案与触发条件：Monocle 开/关、平铺开/关、暂停（带原因副文本）、比例预设循环的当前 share、窗口层级 `FLOATING`/`TILING`、显示器聚焦/移动容器（显示显示器名，**单显示器不发**）
- [ ] 每类都在状态**实际改变之后**发；操作被拒绝/失败时不发；`toast.enabled=false` 时全部不发
- [ ] 多显示器时 Toast 落在事件目标所在显示器的 Space 面板上（显示器聚焦/移动 = 目标屏；Space 切换 = 新 Space 的 owner display）
- [ ] 测试：五类文案逐分支（含单显示器抑制、暂停原因拼接、比例 share 格式化）；每类一条「改变后发 / 失败不发」的 host 测试
- [ ] ADR-0038 追加一条 Amendment：Toast 是 Overlay 的瞬态过渡层，`active_toast_count` 不计入 `visible_layer_count`，静止态 = 无手势且所有环与 Toast 已结束；`GLOSSARY.md` 新增 **Toast（瞬态提示）** 词条（含 `_避免_`：HUD / notification / banner）
- [ ] 真机项登记为 `待人工验收`：五类提示的观感、多显示器落点、暂停原因可读性
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-daemon` 全绿，`./scripts/check` 绿；未修改 `.scratch/toast/spec.md`、`crates/spool-cli`、`scripts/test-e2e.py`
