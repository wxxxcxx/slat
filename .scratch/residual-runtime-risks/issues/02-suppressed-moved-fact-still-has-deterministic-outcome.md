# 02: 真实拖动的唯一 moved 事实被抑制时仍需确定行为

Status: claimed

Blocked by: 01 - 被拒绝或未生效的写入不得种下 echo 抑制

Requires: macos-27, accessibility, input-monitoring, screen-recording

Evidence: .scratch/residual-runtime-risks/evidence.json

**需要构建：** 当一次真实标题栏拖动只产生一条窗口移动事实、且该事实恰好落在布局几何回声的抑制窗内时，结果必须是确定的、用户可预期的两种之一：正常成为换位候选并完成换位，或者松手后登记 Manual Reconcile 把已被移走的窗口收回原槽位。不再出现"拖了但什么都没发生"。

**为什么：** 真实窗户要成为换位候选，必须同时满足指针位移超过 `8pt` 和"同一源窗口收到可归属于本次拖动的窗口移动事实"。事实入口在到达手势之前就被回声抑制提前返回，所以抑制一旦命中，手势永不 arm：不显示目标反馈、不换位、也不登记对账。持续拖动会不断产生事实，第二次就能 arm，因此只有极短拖动命中——这也正是最难被人工发现、最容易在评审中被当成"偶发"的一类缺陷。

必须在两件事之间做出明确选择并在票据 Answer 中说明：让抑制不阻断"这次事实能否 arm 当前手势"的判定（抑制只影响脏标记），还是允许手势在松手时因"无法确认源窗口是否移动"而登记 Manual Reconcile。**不得**通过延长或缩短抑制窗、或取消抑制来实现。

**为什么需要真机**：只有真实标题栏拖动才能证明极短拖动的实际事实序列，`RM-INPUT-001` 是该行为的既有入口。

- [x] 抑制窗内只到达一条源窗口移动事实时，行为确定且被测试固定下来
- [x] 该场景不产生 stuck Drag Gate，松手后闸门与光标状态都已复位
- [x] 抑制窗之外的正常拖动换位行为不变，既有换位与 Drop Zone 测试全部通过
- [x] 在冻结的 runtime commit 上跑 core 真机套件并保存证据，`RM-INPUT-001` 通过
- [ ] 证据文件与 runbook 的当前证据小节记录本次运行

## Answer

选择“抑制事实不 arm；无法及时确认时登记 Manual Reconcile”的方案。`DragGesture` 现在把源窗口移动事实记录为 `Unseen`、`Suppressed` 或 `Confirmed`：

- `Suppressed` 不满足 arm 条件，因此不会显示目标反馈或交换窗口。
- 500ms 等待窗内若收到未被抑制的同源 `WindowMoved`，仍按既有的 mouse-up/AX 事件乱序路径完成换位。
- 等待窗到期或下一次 MouseDown 提前结束时，只有 `Suppressed` 手势会登记一次 `ManualReconcile`；普通内容拖动保持 `Unseen`，不会因超时产生脏标记。
- mouse-up 会立即打开共享 Drag Gate 并恢复光标；suppressed fallback 只在闸门已经打开后登记对账。

确定性回归覆盖了 suppressed 不 arm、超时 fallback、下一次 MouseDown 提前消费、普通内容拖动不产生脏标记、cursor/gate 复位，以及既有正常换位和 Drop Zone 测试。

停止外部 daemon 后，干净 core run `20261121T152332-92508` 中 `RM-INPUT-001` PASS（21.100s）；独立复验 run `20261121T152826-93658` 同样 PASS（21.195s），覆盖真实热键、双向 drag-to-swap、内容拖动、Zone 外 miss、overlay 与 quiescence。结构化证据已写入 `.scratch/residual-runtime-risks/evidence.json`；runbook 的 Current HEAD Evidence 仍须等完整 core 收尾，因此票据保持 `claimed`。
