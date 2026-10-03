# 呈现值由「坐标 + 变换」组合，动画只改变换

Id: 05
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: none

## Question（用户 2026-10-02 提出，待评估）

借 React 与动画库的做法：**状态与坐标可以直接算出来**（纯函数），**动画只影响「变换」的值**，窗口的**呈现位置 = 坐标 ⊗ 变换**。用户的问题：这样是不是能减少很多问题，值不值得做？

## 现状（基线 `3bca571`）

今天已经是「两个字段」而非一个：

| 作用 | 载体 | 写者 |
|---|---|---|
| 目标/坐标 | `DesiredWindowFrame`（由 Render 从状态派生） | Render |
| 呈现 | `PresentedWindowFrame` | `WindowSpring`（持 position+velocity，目标是 desired） |
| 条带坐标 | `StripOffset`（保留） | `set_strip_offset`（唯一） |
| 条带呈现 | `Position` | 动画趋近保留值；偷看期间覆盖 |

**与用户提案的实质差别是参数化**，不是字段划分：

- 今天：动画态 = 绝对 `presented`（+速度），目标是 `desired`。
- 提案：动画态 = 相对 `transform`（+速度），目标是 `0`；`presented = coordinates + transform`。

两者可互相转换（`transform = presented − coordinates`），所以这不是"多一层"，而是"换一个基准"。**`WindowFrameMotion` 标记今天承担的"是否在动"，在提案里就是 `transform != 0`。**

### 一个真实的反例：今天靠优先级仲裁，提案靠求和

`commit_window_frames` 要在多个运动来源里挑一个写入目标（[systems.rs](../../../../src/ecs/systems.rs)）：

```rust
let target = if let Some(request) = transfer { request.target }
    else if let Some(request) = default_frame { … }
    else if let Some(request) = interactive { … }
    else if correcting { desired.0 }
    else { presented.0 };
```

这是**优先级链**。若各来源是独立的变换层，它们应当**相加**而不是择一——拖动、转移、动画本可以同时成立。

### 提案本可避免的一个已修 bug

04 号票那个缺陷（偷看期间的布局变化被吞）在提案下**结构上不存在**：`presented = retained + peek_delta`，布局变化照常更新 `retained`，偷看只贡献自己的 delta，释放时 delta 归零。而快照式实现必然要么丢弃布局变化、要么需要额外记账。这是提案的具体价值。

## 可行性

**高，且改动面可控。** 涉及：

- `WindowSpring` 从"持绝对位置 + 趋近目标"改为"持 delta + 趋近零"（同样的二阶系统，只是基准平移）。
- 组合点：`presented = coordinates + Σ layers`。今天只有两处需要组合（窗口呈现、条带呈现）。
- 重定目标的语义统一成一次操作：目标变化时把目标差吸进 delta（以保持呈现连续），速度自然延续——今天这靠 spring 的重定目标逻辑承担。

**约束（必须诚实列出）**：

1. **macOS 没有独立的变换属性。** 窗口的最终位置仍要算成绝对 X/Y/W/H 再写。所以拿不到 CSS `transform` 那种"跳过布局"的好处，只是内部表示变了。
2. **不能只做平移。** 现有 spring 让四条边（位置**与尺寸**）独立收敛，最大化/还原需要尺寸动画。所以"变换"必须是四元组（平移 + 尺寸增量），与今天同样的四个数——**表达能力没有变多**。
3. **取整**：每帧由 `坐标 + delta` 现算、末尾取整一次，不会累积漂移；但 delta 是浮点而坐标是整数，边界上要留意。
4. **`Position`/`Bounds` 的兼容输入**（ADR 0001 记为临时）仍会被卷入。

## 值不值得做

**值得，但不是因为"减少很多问题"，而是因为一处具体收益。**

- 它**不会**减少字段或概念数量：仍然是"坐标 + 动画态"，各一个。
- 它**不会**解决"两个写者争一个保留值"——那是**状态归属**问题，04 号票已用"唯一写入者 + 保留/呈现分离"解决；这两类问题不同源。
- 它**会**解决的是**多个运动来源共存**：今天靠 `commit_window_frames` 的优先级链择一，任何新增来源都要再插一层判断，而每次插入都可能与既有来源冲突（03 号票就是这类冲突的一个实例）。变换层靠求和，天然无冲突，且"谁在动、动了多远"成为可读的值而非标记。

**建议的推进方式**：不整体重写 Present，而是**先做组合点**——定义一个 `MotionLayers` 概念（每层一个四元 delta 和一个速率），把今天的 `interactive`/`transfer`/spring 三类来源先并列为层，观察 `commit_window_frames` 的优先级链是否可整段删除。若那一段变简单，再把 spring 的基准换成 delta；若没有变简单，说明收益不成立，就此停手。

## 边界

- 不重开 ADR 0001 的三投影，也不重开 ADR 0014/04 号票的保留/呈现分离——本票是在它们之上换参数化。
- 不改 `PositionMode` 语义。
- 不做"真机桌面验收"之外的新验证机制。

## 验证契约

若实施：`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
需有鉴别力的测试：**两个运动来源同时作用于一个窗口时，结果是两者之和而非择一**（今天会失败）。
