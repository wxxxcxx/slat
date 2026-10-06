# 复核汇总 · 第一轮（四模型独立核实）

日期：2026-10-06 · 基线 `acc4d72` · 对象：[同一数据的多种读取路径](../../reviews/code-read-path-inconsistency-2026-10-06.md) 与子票 `issues/01`–`18`

四个会话以同一提示词、**只读**独立复核 18 项，互不可见。未修改任何源码。

| 复核者 | 模型 | 会话 |
| --- | --- | --- |
| Nemotron | `opencode/nemotron-3-ultra-free` | `ses_eefa2952affeB8IxUk5mrwOzOH` |
| Muse Spark | `opencode/muse-spark-1.3-contributor-free` | `ses_eefa2952affdwg0V2oHsazHO5F` |
| Big Pickle | `opencode/big-pickle` | `ses_eefa29524ffeA5YSCy4HWzK214` |
| GLM | `opencode-go/glm-5.3-flash` | `ses_eefa29522ffeG32bn5w03fQNZv` |

## 结论：没有一项被证伪；三项需修正定性

四份都确认 18 项**存在**。分歧在**定性**上，经本人复核后收敛为三处修正：

1. **04/W2 收窄**：Muse 与 GLM 都指出「setter 不回读」不准确。已核实：`reposition`/`resize_preserving_origin`/`set_frame` 都经 `observe_geometry_write`（`src/manager/windows.rs:1071-1077`）调用 `update_frame` 回读（`:1440` 写回缓存）。漂移是**两次轮询之间 / 外部移动**的窗口，不是缓存永久停在目标。问题仍真实（命中读缓存 vs 诊断读观测），但定性从「永久两个真值」降为「观测与缓存并存 + 消费方分裂」。
2. **09/D4 降级**：GLM 指出「准入基于与布局不同的视口」不成立。已核实：`admission.rs:745-746` 的 `checked_actual_display_bounds` 与布局的 `actual_display_bounds` 读**同一个 ECS Display 的同一 `menubar_height()`**；`admission.rs:732` 的 `update_geometry` 只用于检测 **native** 漂移，而 override/notch 是本地 ECS 状态，本就不该参与 native 比较。残留仅剩「notch 单独变化不触发 staleness」这一窄缝，且通常伴随 `DisplayResized`。**改判：有意分层 + 窄残留。**
3. **15/F3 降级**：GLM 指出该字段是「**活动 Space 内**的焦点窗口」作用域投影，直接改读全局 `focused_entity` 并不等价；失真只发生在 S1（marker 与拓扑可见性）已分歧时。**改判：并入 10/S1，或降级。**

## 逐项共识

| 票 | 数据 | 共识 | 备注（至少两位提出） |
| --- | --- | --- | --- |
| 01/D1 | 可用视口 | 确认 | GLM：ECS 侧也并非只走未检查版（`systems.rs:1854`、`native_space.rs:1491` 用 checked），影响面更广 |
| 02/D2 | 显示器矩形坐标系 | 确认（高） | GLM/Muse：遗漏调用点更多（`focus.rs:838-843`、`exit_restore.rs:226-231`、`ecs/state.rs:207`）；GLM 实测菜单栏带内 `display_at` 返回 `None` |
| 03/W1 | 四个 frame 访问器 | 确认 → **改判「语义命名收敛」** | GLM：四者各有文档化语义，风险在调用方误选而非数据漂移；`moving`/`requested` 只差 Desired 优先级仍属重复 |
| 04/W2 | 缓存 vs 观测 | **收窄** | 见上第 1 条 |
| 05/F1 | 选中 Tab | 确认 | Muse：措辞应改为「1 个 focus 偏置 vs N 个 `tabs[0]`」；GLM 补 `project_confirmed_focus`（`focus.rs:708`）是不跑 `move_to_front` 的 marker 写入路径 |
| 06/F2 | confirmed vs requested | 确认 → **收窄到单点** | Muse/GLM：混用多为有意（`ARCHITECTURE` 明示），真正偏离只有 `column_width.rs:124-131`；GLM 修正引用：`transfer.rs:108` 实为 `confirmed_entity()`，`admission.rs:200-201` 行号已漂移 |
| 07/W3 | 窗口所属显示器 | 确认 → **收窄** | GLM：`focus.rs` 的 strip 成员反推是**有意**布局权威；真正待修是 inspection 同行双源 + 重叠算法两份拷贝（`state.rs:29-45` vs `spool.rs:136-147`） |
| 08/D3 | 菜单栏高度 | 确认 | — |
| 09/D4 | 几何过期字段集 | **降级** | 见上第 2 条 |
| 10/S1 | 活动工作区 | 确认 | GLM：cleanup 观察者保证单例，漂移是暂态的；`triggers.rs:527` 的写入有注释，是**有意的「导航锚」fallback**，收口前需先裁决语义 |
| 11/S2 | Space 可用性 | 确认（低-中） | GLM：`native_space.rs:520-521` 注释与实现不符，属「注释级 bug」，修起来便宜；Big Pickle 认为这是「报告口径」选择 |
| 12/C1 | 预设列宽回退 | 确认 | GLM：`lua/worker.rs:883-884` 已是现成收口挂点 |
| 13/C2 | hex 颜色解析 | 确认 | — |
| 14/C3 | 窗口规则解析 | 确认 | GLM：严格说是「同一规则表的两套匹配契约」，非两份存储 |
| 15/F3 | 活动焦点 id 重导 | **降级** | 见上第 3 条 |
| 16/D5 | NSScreen→id 映射 | 确认（低） | GLM：`read_screen_property` 已是共享 helper，顺手收编即可 |
| 17/C4 | 变暗访问器 | 确认（低） | GLM：三个访问器当前答案一致，属顺手清理 |
| 18/C5 | 圆角 Auto/10.0 | 确认（低，限定） | GLM：两处 `Auto` 分支**互斥不重叠**（`config.rs:426` 处理非-26，`systems.rs:1519` 仅 macOS 26 可达）；重复的只是魔数 `10.0` 与语义 |

## 复核者新报的同类问题（原文档未列）

两位以上提出：

- **A. `ActiveDisplayMarker` 与 S1 同构**：三个写入者、两套新鲜度 —— `systems.rs:184-207`（采样）、`display.rs:100-122`（`DisplayChanged` 时**实时**读 `active_display_id()`）、`native_space.rs:1657-1671`（reconcile，读不可用时保持现值）。GLM、Muse 都提出与 S1 一起入票。
- **B. D2 的遗漏调用点**：`focus.rs:838-843`（warp 鼠标）、`exit_restore.rs:226-231`（启动帧匹配）、`ecs/state.rs:207`（对外 display frame 直接用 `bounds()`）。Muse、GLM、Nemotron 分别提出。
- **C. 「窗口可见」两个报告面同名不同义**：state 文档 `state.rs:313-315`（含 `space_visible` 与 sliver 重叠）vs inspection `spool.rs:154`（`!hidden && !parked`，几何另放 `on_screen`）。Big Pickle、GLM。
- **D. 同一文件内混用访问器**：`targeted.rs:98` 用 `requested_frame`、`:127` 用 `moving_frame`；`triggers.rs:888` 用投影、`:1494,2108` 用缓存。Muse。

## 需要用户裁决的语义问题（非事实分歧）

1. **S1**：焦点落在**非可见 Space** 的 strip 上时，`ActiveWorkspaceMarker` 应指向谁？这决定「导航锚 fallback」是保留、改写还是删除，是收口 S1 的前置。
2. **F3**：`active.focused_window_id` 应是「活动 Space 内焦点」还是「全局 confirmed 焦点」？决定 F3 并入 S1 还是独立保留。
3. **D4**：结案（判为有意分层）还是保留「notch-only staleness」窄票。
4. 上述 A–D 四项新发现是否立为 `19`–`22` 号票。

## 对票据的影响

- `03`：定性改为「语义命名收敛」。
- `04`：重写现状（回读存在），收窄为「消费方分裂 + 轮询间漂移」。
- `06`：收窄到 `column_width` 单点，并修正引用行号。
- `07`：明确 strip 成员反推为有意；保留 inspection 同行双源与重叠算法两份拷贝。
- `09`：降级/结案，见裁决项 3。
- `15`：并入 `10` 或降级，见裁决项 2。
- `18`：限定为魔数重复。
- 其余维持。
