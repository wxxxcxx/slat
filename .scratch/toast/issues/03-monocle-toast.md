# 03: Monocle 开关的 Toast（`MONOCLE ON` / `MONOCLE OFF`）

**需要构建：** 按现有最大化快捷键开关 Monocle 后，屏幕上方出现 `MONOCLE ON` 或 `MONOCLE OFF` 并自动淡出——只在模式真的切换成功时出现。

**阻塞于：** 02「Toast 其余四类场景与 ADR/GLOSSARY 收口」、Item #150 票 05「Monocle」

**状态：** ready-for-agent

**依据：** `.scratch/toast/spec.md` 场景 2

- [ ] `ToastText` 增加 Monocle 开/关两条；触发点为 Monocle 状态实际改变之后（关闭时无须空转一次）
- [ ] `toast.enabled=false` 时不发；操作被拒绝/失败时不发
- [ ] 测试：开/关两条文案与触发条件各一条 host 测试
- [ ] 真机项登记为 `待人工验收`：与焦点环同时出现时的观感（互不覆盖、位置不重叠）
