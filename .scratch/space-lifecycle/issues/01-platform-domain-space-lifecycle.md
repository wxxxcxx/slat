Status: ready-for-agent
Blocked by: none
Requires: space-lifecycle
Evidence: .scratch/space-lifecycle/evidence-01.json

# 01 - Platform, Domain & EngineHost Space Lifecycle Primitives

## 目标

在 `spool-domain`、`spool-platform`、`spool-daemon` 实现 `createSpace`、`destroySpace`、`moveSpace` 的平台封装、领域类型/目标解析与引擎执行原语，以及全套确定性单元测试。

## 范围

1. **领域层（`spool-domain`）**：
   - 新增 Space 生命周期结果与目标类型：`CreateSpaceOutcome`、`DestroySpaceOutcome`、`MoveSpaceOutcome`、`DestroySpaceTarget`（`Current` / `SpaceId` / `Index`）、`MoveSpaceTarget`（`Prev` / `Next` / `Index`）。
   - 纯函数护栏与索引解析（可完全确定性单测）：
     - 解析销毁目标并校验护栏（非普通桌面或该屏仅剩 1 个普通桌面 → `Refused`）；
     - 解析重排目标索引（全屏 Space → `Refused`，同位置 → `NoChange`，越界 → `OutOfRange`）。
   - 扩展写端口 trait（或独立 `SpaceLifecycleWriter` 端口）：`create_space_on_display`、`destroy_space_on_display`、`move_space_on_display`（带默认 `Unsupported` 实现与转发）。
2. **平台层（`spool-platform`）**：
   - `skylight/` 新增 `SLSMoveManagedSpaceToDisplayIndex` 动态加载与读回轮询封装（支持 `dlsym` 缺失时返回 `Unsupported`）。
   - 新增独立模块实现 Mission Control 生命周期原语：`CoreDockSendNotification("com.apple.expose.awake", NULL)` 打开/关闭保障、`WindowManager` 进程 `mc.spaces.add` `AXPress` 创建与 `mc.spaces.list` 子节点 `AXRemoveDesktop` 销毁，均带 `SLSCopyManagedDisplaySpaces` 读回验证。
3. **引擎层（`spool-daemon`）**：
   - `EngineHost` 实现 `create_space`、`destroy_space(target)`、`move_space(target)`：基于当前焦点显示器读取 live Space 列表 → 调领域护栏/解析 → 调平台原语 → 触发快照失效与结果返回。
   - 确定性测试覆盖全部护栏、目标解析、成功/失败/不支持分支与读回逻辑。

## 验收标准

- [ ] `createSpace`、`destroySpace`、`moveSpace` 在 `spool-domain`、`spool-platform`、`spool-daemon` 完整实现，核心护栏与索引解析均为纯函数并有全覆盖单测。
- [ ] 相关 crate 测试通过（`cargo test -p spool-domain -p spool-platform -p spool-daemon`）且 `./scripts/check` 通过。
