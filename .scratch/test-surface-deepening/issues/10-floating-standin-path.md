# 10: 收拢浮动动作与 stand-in 呈现

**需要构建：** 浮动切换、分类缓存回退、截图权限降级、stand-in 呈现与销毁形成一条协调器路径。测试按用户可见状态和呈现顺序组织，不再按历史缺陷编号组织。

**阻塞于：** 06（建立协调器布局场景与诊断路径）

Status: resolved

- [x] subrole 变化与暂时不可读时，浮动/平铺分类缓存保持正确行为。
- [x] 浮动焦点回退、空浮动层和 re-entrancy 保护通过协调器结果验证。
- [x] 截图成功、缺权限和恢复权限分别产生正确的 proxy、icon-only 或 snapshot。
- [x] stand-in 必须先呈现再停车，窗口重新适配后恰好销毁一次。
- [x] stand-in 保持 transient，不进入 Mission Control，也不跨 Space 泄漏。
- [x] `swift test` 全绿，迁移账本中对应条目完成。

## Answer

`FloatingDefectTests` 的 14 条缺陷批次声明收敛为 `Coordinator floating actions` 的 9 条用户行为场景：运行时 subrole 变化与 AX hiccup 的分类缓存、关闭焦点浮动窗口的两级焦点回退、空浮动层、最后一个平铺窗口往返、结算中的命令闸门，以及重建平铺树时排除浮动窗口。分类测试直接观察协调器的分类结果与探测次数；焦点、层切换、re-entrancy 和重建树通过 `CoordinatorScenario` 注入桌面事实，再断言公开树、浮动层、焦点和命令结果。

原有截图 3 条、stand-in 呈现 4 条改为复用同一 `CoordinatorScenario`，并给场景最小限度暴露注入的 `FakeCapture`。截图成功、缺权限与权限恢复分别观察 snapshot、icon-only 和恢复后的 snapshot；stand-in 场景覆盖容器矩形、icon-only 阈值、先呈现后停车，以及重新适配后连续布局仍只销毁一次。`StandInWindowBehaviorTests` 保留 2 条真实 AppKit 窗口属性断言，分别证明替身是 transient / 不受系统管理且不会加入所有 Space。

迁移声明数：相关四组从 23 条降为 18 条。减少的 5 条来自：分类缓存原有 2 条保留为 2 条；焦点原有 3 条保留为 3 条；平铺候选 6 条收敛为经 `retileAll()` 的 2 条场景；re-entrancy 2 条合并为 1 条；其余 3 组保持原数。删除的是重复的纯候选过滤与多处内部闸门状态断言，对应覆盖由协调器可观察结果保留。

验证：

- 开工前：`swift test` — **403 tests / 48 suites passed**。
- TDD 红灯：截图成功场景先引用尚不存在的 `CoordinatorScenario.capture`，测试 target 编译失败。
- 目标 suite：**16 tests / 3 suites passed**（Coordinator floating actions 9、Screen capture stand-in content 3、Stand-in presentation order 4）；Stand-in window behavior 另保留 2 条。
- 提交前：`swift test` — **398 tests / 48 suites passed**。
- 迁移账本：第 09、33、38、39 行已记录完成后的声明数与覆盖去向。

- 合并后的集成分支：`swift test` — **267 tests / 47 suites passed**；`scripts/test-pre-commit.sh` — **4/4 passed**。

**合并提交：** `817ea498987960e6ab7c50683f260f003b2b7faa`。

### Review correction

删除了两条直接调用 `TilingCoordinator.classify` 的断言；分类规则与 size-probe 边界由 `WindowClassifier` 的公共契约覆盖，协调器不再为测试保留分类 seam。“tiling tree” 文案统一改为术语表里的 **Container Tree**。

`isApplyingFloatingGeometry` 是唯一保留的内部测试 seam 例外，理由记录在 `.scratch/test-surface-deepening/spec.md` 的“内部 seam 例外”一节：测试只借它进入生产 RPC busy gate 同样读取的 synchronous settle 状态，随后断言公开命令结果不改变树、浮动层或焦点。
