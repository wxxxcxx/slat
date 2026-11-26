# 阶段 1 实现报告（issues 01–05）

> 分支：`wxxxcxx/overlay-phase1-impl`（`851ac8fb` 之上）
> 日期：2026-11-24
> 范围：01–05；票 06 的真机 spike 与 case 登记**未执行**（按任务要求留给 owner）。

## 提交

| 票 | Commit | 内容 |
| --- | --- | --- |
| 01 | `34bc4939` | 私有输入形状能力 seam、窗口局部/图层坐标纯函数、自检与 fail-closed 诊断载荷 |
| 02 | `b6927946` | 每 Space 一个常驻 Floating 全屏 overlay，Slot Drag Handle 迁入，组合根按 level 分派 |
| 03 | `b582d991` | 全部 Split Handle 迁入，input shape = slot ∪ splits，删除每把手窗口 |
| 04 | `91633b8a` | 拖动三态轮廓与最大化边框作为 T 层纯绘制 layer；B 层只留背景色 |
| 05 | `b7b81fa5` | 暂停常驻、Space/显示变化重算、内存估算与实测诊断、probe 契约 |
| 集成修复 | `e117c0a9` | 别名 fallback、内存计数、装饰层清理、z 序进 domain、SpaceChanged 立即刷新、probe 命中测试、GLOSSARY/ledger |

## 关键实现

- **能力 seam**：`spool-platform/src/input_shape.rs` 一次性 dlsym
  `SLSSetWindowEventShape`（或 `CGSSetWindowEventShape` 同地址别名）、
  `CGSNewRegionWithRect`、`CGSUnionRegionWithRect`；任一缺失返回 `Unsupported`。
  自检用一个**不透明** 8×8 窗口先确认命中、再确认空形状穿透；失败只记录 `desktop`
  诊断并禁用 overlay，不 panic、不做第二套 presenter。
- **空形状**：逻辑并集为空时安装窗口外的哨兵矩形。研究只验证了
  `CGSNewRegionWithRect` 的 ABI；`CGRegionCreateEmptyRegion` 只验证存在，因此不调用未知签名。
- **overlay**：`spool-platform/src/overlay.rs` 每 Space 一个 borderless nonactivating panel，
  frame = owner display 的 `display.frame`，`Transient | IgnoresCycle`、非
  `CanJoinAllSpaces`；content view 支持 first mouse，mouse down 冻结形状、mouse up
  立即按刚呈现的布局重算（失败则落回空形状）。
- **形状不变量**：每次呈现 pass 都从**同一份已存 handle 集合**重算并**重新安装**私有
  region（约 12–19 µs），不因“逻辑矩形没变”而跳过——macOS 在 Space 显隐时可能丢弃 region。
  纯绘制层（拖动轮廓、最大化边框）永不进入形状。
- **分派**：domain 的 `band_style` / `overlay_paint` / `route_backdrop_surfaces` 决定
  BelowNormal 与 Floating 的归属；`spool-daemon/src/level_dispatch.rs` 让 daemon 继续只调用
  `present(space, surfaces)`。`band_style` 永远剥掉拖动边框，避免双轮廓。
- **生命周期**：新增 `InteractionPresenting::clear_interaction_presentation`；暂停 /
  tiling off / Stage Manager 只清 layer 与 shape，窗口保持 ordered-in。
  `retain_split_handle_spaces(空集合)` 仍是唯一的计划内销毁路径（shutdown/退休）。
- **诊断**：每 Space overlay 暴露 window number、frame、level、collection behavior、
  shape 矩形、可交互/纯绘制 layer 数、每层 surface 估算；创建/退休时记录
  `overlayCount`、`estimatedTotalBytes` 与进程 `ri_phys_footprint`。

## 确定性证据（本分支最终树）

在仓库根目录执行：

```shell
cargo fmt --all
cargo test -p spool-domain --lib        # 207 passed
cargo test -p spool-platform --lib      # 80 passed
cargo test -p spool-daemon --lib        # 281 passed
cargo test -p spool-config              # 0 tests（该 crate 无 lib 测试）
cargo check -p spool-platform --bins    # pass
cargo check --workspace --all-targets   # pass
cargo clippy -p spool-domain -p spool-platform -p spool-daemon --all-targets -- -D warnings  # pass
```

未运行（按任务要求）：`cargo test --workspace`、`./scripts/check`、`test-fast`、
`test-contract`、`test-e2e`、`build`、`test-system`、`real-machine-regression`。

覆盖点：

- 坐标：主/副屏 origin、菜单栏 offset、`display.frame` 与 `visible_frame` 的区别、1x/2x
  points、AppKit 图层 y 翻转。
- 形状：空列表、精确边界、重复矩形去重、重叠/多矩形并集输入、1470×956@2x 与 6K 估算。
- 领域：band/overlay 归属、拖动边框只走 overlay、maximized 只走 overlay、路由与禁用下沉。
- 平台：pill 几何逐值对齐已删除的 per-handle 窗口（含纵向边界历史居中方式）。
- daemon：覆盖窗口仍保留拖动轮廓面、不可见 Space 取消拖动时清空该 Space、
  Stage Manager 暂停保留常驻窗口但清空 presentation、shutdown 退休、空间切换复用。
- 能力自检/真实穿透：`spool-system-probe` 的 `verify_interaction_overlay_contract`
  与 `verify_slot_drag_backdrop_contract`（真机入口，未运行）。

## 不可确定性测试的部分（理由）

- 私有 API 的**真实命中/穿透**、Space 切换后 region 是否被 macOS 重置、Mission Control /
  Stage Manager / 原生全屏下的可见性、真实焦点与键盘行为、多显示器/混合 scale、
  WindowServer 实际显存：都只能在真机证明，属于票 06 的 `RM-INPUT-003` / `RM-VISUAL-006`。
- AppKit 窗口/layer 属性、`NSWindow.windowNumber(at:)` 命中：需要 live GUI 会话；
  cargo test 里不创建窗口。纯逻辑已抽成纯函数并单测。
- probe 的临时 daemon 使用默认 `LayoutConfig`（`init.lua = keys = {}`），因此
  `slot_handle_rect_from_tree` / `split_handle_placements_from_tree` 用默认配置重建几何；
  这是 probe fixture 的前提，不是产品假设。

## w-code-review 修掉的问题（摘要）

- 01：移除 daemon 调用点改动与既有 probe 契约的额外门禁；修 `CGSUnionRegionWithRect`
  错误路径的 region 泄漏；诊断载荷改为可单测。
- 02：删除票 03 的 Split Handle 脚手架；修 slot pill 每次 hide/show 新建 layer 的泄漏；
  overlay 只在有 owner display 时创建；坐标 helper 去重到 `appkit.rs`。
- 03：拖动结束立即重算形状（daemon 的 mouse-up 早于 AppKit 派发），失败落回空形状；
  profile probe 改从树几何推导 handle；legacy `update_split_handles` 记录一次性告警。
- 04：拖动轮廓不受 B 层 coverage 过滤影响；不可见 Space 取消拖动时立即清该 Space；
  `overlay_paint` 只暴露 outline；`from_config` 合并循环。
- 05：每次 pass 强制重装 region；pause clear 解除拖动冻结；owner display 读失败时保留
  既有 overlay frame；内存日志改为剩余 overlay 计数；`SpaceChanged` 立即刷新。
- 集成：修 `CGSSetWindowEventShape` 别名 fallback 的必失败逻辑；真实穿透 probe 改用
  WindowServer 命中测试；z 序进 `InteractionPresentationSpec`；GLOSSARY/ledger 同步。

## 已知边界 / caveat

- `./scripts/check-workspace` 在基线 `851ac8fb` 就已经红：`crates/spool-domain/src/backdrop.rs`
  与 `crates/spool-platform/src/backdrop.rs` 不在 `PUBLIC_FILE_ALLOWLIST`，且期望 façade 仍写
  `pub use focus_backdrop::SystemFocusBackdrop;`。本分支按任务要求未跑/未修这组既有 drift；
  新增/删除的 façade 行已同步。若在最终验收前跑 `./scripts/check`，需要先补这两处基线问题。
- 票 06 的 `RM-INPUT-003` / `RM-VISUAL-006` 未登记、未执行：真机结论不能由本报告替代。
- 票 01–05 的 `Status:` 与验收框仍保持 issue tracker 原状；本报告只提供实现与证据范围。

## 给 owner 的真机验证步骤

前置：干净构建 `./scripts/build`；临时 profile/config（不改 `~/.config/spool/init.lua`）；
Accessibility + Input Monitoring + Screen Recording 已授权；至少两个普通 Space；
建议 TextEdit + 两个可选 Chrome 窗口。每步失败都记录日志（`com.spool` `engine`/`desktop`）。

1. **基本把手与穿透**
   - 平铺 2–3 个窗口；确认 Slot Drag Handle 与 Split Handle 可见。
   - 在 TextEdit 正文上点击/拖选：必须由 TextEdit 接收，overlay 不得拦截。
   - 点击 Slot Drag Handle / Split Handle：Spool 仍按原路径开始拖动。
2. **切 Space（A→B→A）**
   - 在 A 记住把手位置与形状；切到 B（B 的把手属于 B）、再切回 A。
   - A 的把手仍在原位置、仍可点击；A 的非把手区域仍穿透；不出现一帧“整屏吃点击”
     （在 A 的空白处立刻点击 TextEdit 验证）。
   - 观察日志无 `input shape unavailable` / `interaction overlay input shape failed`。
3. **拖动轮廓（Slot Drag）**
   - 从 Slot Drag Handle 拖过源槽、多个目标与空白/浮窗区域。
   - 源/目标/悬停各一条轮廓，宽度 3/2/4pt；同一状态只出现一条（B 层只有背景色）。
   - 点击轮廓本身（不开始拖动）：点击穿透到下面的窗口。
   - 无效松手后轮廓全部消失，无残留 layer；cursor 恢复。
4. **拖 Split Handle**
   - 从把手中心开始拖动，拖到把手外、跨窗口继续拖，松手。
   - 拖动期间形状保持开始时的并集，不因指针离开而缩小；拖完立即按新布局收缩。
   - cursor 在把手上为对应 resize，离开恢复 arrow；切 Space 或取消后不粘住。
5. **最大化**
   - 最大化目标窗口：边框贴在 `visible_frame` 四边、画在窗口之上、圆角正确。
   - 点击边框区域：穿透到窗口；边框不进入 input shape。
   - 退出最大化：边框消失，焦点底板恢复。
6. **暂停 / Stage Manager**
   - 开启 Stage Manager 或 tiling off：把手/轮廓/最大化边框不可见，overlay 窗口仍在
     （日志有 resident/clear 记录），空白处点击正常穿透；恢复后内容按新布局重建。
7. **Mission Control / 原生全屏 / 多显示器**
   - Mission Control、原生全屏 Space：Transient overlay 按 macOS 规则隐藏，不残留。
   - 双屏：每个可见 Space 的 overlay 落在 owner display；切换另一块屏的 Space 不影响
     本屏把手；改变分辨率/排列后 overlay 移动且手写位置仍可点。
8. **`backdrop.enabled = false`**
   - 焦点底板、拖动背景与拖动轮廓都不出现；把手仍可见可点；点击穿透正常。
9. **内存**
   - 访问 K 个 Space 后读取日志的 `overlayCount` / `estimatedTotalBytes` /
     `residentFootprintBytes`；与 `footprint`/`vmmap` 对照。1470×956@2x 约 21 MiB/层/Space，
     6K 约 78 MiB；确认切 Space/暂停不增加 overlay 数。
10. **私有 API 缺失（可选，需人工）**
    - 若能在测试系统上模拟符号缺失，确认 daemon 继续运行、无 overlay、`desktop` 诊断记录
      `Unsupported`，且不出现吃点击的窗口。
