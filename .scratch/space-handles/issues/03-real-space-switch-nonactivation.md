# 03: 真机验证 Space 切换、拖动中止与把手非激活

Status: ready-for-human
Blocked by: 01 — Split Handle 绑定 Visible Space 并中止跨 Space 拖动

**需要构建：** 真实 macOS Space A→B→A 中，用户看不到 A 的把手残留在 B；返回 A 后原数量、位置与比例恢复。拖动 A 的把手时切到 B，手势与 resize cursor 立即中止，B 不继续变形；点击把手前后 frontmost 应用焦点不变，把手不出现在 managed 窗口、Window Chain 或 Focus Owner 中。

- [ ] `RM-SPACE-003` 自动读取真实把手 on-screen、frame、collection affinity 与跨 Space 生命周期，A→B→A 无残留且切回复用。
- [ ] 合成或真实指针验证拖动中切 Space 后 cursor、Gate 与 ratio mutation 均停止，B 不继承手势。
- [ ] 点击/悬停把手不改变 frontmost 应用；Spool 把手不出现在 managed 窗口、Window Chain 或 Focus Owner。
- [ ] 原生全屏/缩放场景只有真实可调边界时显示把手；不新增 maximize 状态。
- [ ] 缺少 `macos-27`、`accessibility`、`input-monitoring`、`multi-space` 或 `skylight` profile 时结果为 `BLOCKED`，不得置为 resolved。
- [ ] 证据 JSON 位于本 feature 目录并满足 `spool-feature-evidence-v1`；人类视觉边界未观察时明确写 `UNVERIFIED`。

## Answer

（实现后填写。）
