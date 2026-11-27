# 07 — 真机验收：遮挡、把手点击、maximized ring 与 Space 绑定

Status: ready-for-agent
Blocked by: 01 — 通用 Proxy；02 — Proxy 事实落点；03 — Underlay 画板；04 — maximized ring；05 — 把手输入迁入 Underlay；06 — 静止态诊断与不变式
Requires: macos-27, accessibility, input-monitoring, multi-space, visual-observation

Type: task

## 用户可见结果

三层模型在真实桌面上成立：常驻物被窗口遮挡是预期结果；可见把手能点、被遮住的把手不吃点击；最大化窗口留 ring 且边框可见；切换 Space 后 Underlay/Proxy 不重绑、不闪空白；静止态没有残留反馈或点击陷阱。

## 要做的

1. **前置**
   - 在最终代码树上先跑完整确定性套件：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
   - 按 `docs/agents/real-machine-regression.md` 确认环境 profile；外部 daemon 占用 socket 时整轮 `BLOCKED`，先 `spool quit`，跑完再把用户自己的 daemon 起回。
   - 桌面是独占资源：同一时刻只有一个 agent 做真机；所有 desktop-disruptive 入口经共享测试锁串行。
2. **自动 case**（用户显式要求真机时执行）
   - `RM-FOCUS-001`：焦点 band 的 level、collection behavior、frame、radius、border 与 presentation spec 一致；band 现在来自 Underlay 面板。
   - `RM-CAPTURE-001`：Stand-in/Proxy 生命周期、徽标与 Space membership；`dismiss` 两次仍幂等，隐藏代理不被报成在场。
   - `RM-INPUT-001`：精确热键、普通窗口原生拖动、内容拖动不进入 Slot Drag。
   - `RM-INPUT-002`：从可见 Slot Drag Handle 中心开始拖动能交换；原生拖动不产生 interactive layout 或残留 overlay。
   - `RM-SPACE-001` / `RM-SPACE-002`：Space 切换/容器移动后 Underlay 与 Proxy 的 Space 归属不被重绑；错位走销毁重建而不是搬运。
   - `RM-SPACE-003`：Space 切换动画期间代理若出现，`Shown` 为 `Normal` 层级、参与窗口遮挡，不浮到最上层。
3. **human-required 观察清单**（Agent `prepare`，人操作，Agent `verify`）
   - 遮挡：把普通窗口/浮动窗口盖在焦点 band、把手、最大化边框上，确认「被遮住」是可见结果，不是残影或错误层级。
   - 把手输入：可见把手像素可点并拖动；被窗口覆盖的把手像素不响应，点击落到窗口；屏幕其余像素穿透；hover 光标正确、不粘住；点击不抢下面应用焦点。
   - maximized：窗口四周 ring 宽度可接受，边框在窗口下方仍清晰可见；进入/退出无桌面闪烁（cover-first）；目标为 proxy 时无空白帧；全屏 Space、菜单栏自动隐藏、Stage Manager 暂停下行为符合预期。
   - Space：切走再切回，Underlay/Proxy 无重绑、无空白；代理在目标 Space 不可见时不强行显示。
   - 静止态：没有手势/动画时 Overlay 无可见反馈、不吞点击；代理只在需要时 `Shown`。
4. **证据**
   - 每个 case 的 run JSON、截图/录屏、观察结论写入 `.scratch/layer-model/` 下的 evidence 文档；`待人工验收` 项在真正执行前保持未勾选，不能写成 PASS。
   - 失败、超时或中断后仍检查 helper、临时 bundle、socket 与 lock 残留。

## 验收

Evidence: `.scratch/layer-model/evidence/real-machine-acceptance.json`

- [x] 确定性套件在最终代码树上全部通过。(`a7964174`, dirty=false: build / check / swift 15 / cargo 1326 passed 0 failed / test-fast / test-contract / test-e2e)
- [ ] `RM-FOCUS-001`、`RM-CAPTURE-001`、`RM-INPUT-001`、`RM-INPUT-002`、`RM-SPACE-001`、`RM-SPACE-002`、`RM-SPACE-003` 的结果按 evidence 契约记录；缺少 multi-space/multi-display 时按文档记 `BLOCKED`，不写成 `PASS`。
      — 已记录：FOCUS-001 PASS、CAPTURE-001 PASS、INPUT-001 PASS、SPACE-001 PASS、INPUT-002 `BLOCKED`（owner Chrome 遮挡 fixture handle）、SPACE-002 `FAIL`（daemon `switchSpace` 原生手势未落地）、SPACE-003 `BLOCKED`（拓扑不足）。因存在 `FAIL` 与非 `PASS`，本项整体未通过，保持未勾选。
- [ ] 遮挡行为符合「常驻物可被遮挡」的预期，且没有残留的不可见命中区。`待人工验收`（自动侧证据：Input-002/Perf-002/Profile-001 中 Chrome 覆盖 handle 点后点击穿透到覆盖窗口）
- [ ] 可见把手点击/拖动、被遮把手穿透、其余像素穿透与光标行为均通过人工观察。`待人工验收`
- [ ] maximized ring 的观感、边框可见性、cover-first、全屏 Space/菜单栏/Stage Manager 行为均通过人工观察。`待人工验收`
- [ ] Space 切换与错位重建不重绑、不闪空白。`待人工验收`；自动侧 `RM-SPACE-002` 当前为 `FAIL`，见上。
- [x] 所有未执行的真机项保持未勾选并标 `待人工验收`/`BLOCKED`；Evidence 文件属于本 feature 目录。

## 测试范围

真机命令（用户显式要求时）：

```shell
./scripts/feature-preflight --deep --json
./scripts/real-machine-regression run --dry-run --changed faac67ec
./scripts/real-machine-regression run --suite core --json
./scripts/real-machine-regression run --case RM-INPUT-002 --json
./scripts/real-machine-regression run --case RM-SPACE-003 --json
```

另加 human-required 观察流程，按 `docs/agents/real-machine-regression.md` 的 prepare/verify 契约执行。

## 真机项

本票整张都是真机验收；没有 `Requires: none` 的替代路径。缺少任一必需 profile 时保持 `BLOCKED`。

## 执行说明

从干净 worktree 与最终 runtime commit 起步；先 `./scripts/build`，用 `.build/product/spool run` 起产品（日志重定向到 `/tmp`），不要启动 `SpoolApp`。记录 commit、OS build、架构、权限、显示器与 Space 数；`desktop-disruptive` 默认允许执行，`human-required` 必须 prepare/verify 并附证据。
