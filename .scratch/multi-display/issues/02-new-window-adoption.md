# 02: 新窗口在它实际归属的 Space 里被纳管

Status: ready-for-agent

Blocked by: 01（归属显示器只有一条推导规则）

Requires: none

**需要构建：** 当一个窗口由 B 屏报告、而引擎当前 Space 属于 A 屏时，窗口被纳入它 live Space 归属所指向的 Visible Space 链，而不是被插进 A 屏的链；Spool 不为了“纠正归属”移动这个窗口。平台的按屏枚举是按 CG bounds 相交过滤的，所以判定不能只用几何。本票按 spec Q3/Q13 的推荐默认实现；答复改变默认时随之修订。

- [ ] 纳管判据是 live `spaces_of_window` 与各屏当前 Visible Space 的交集，不是 `bounds ∩ display.frame`。
- [ ] 用两份 fake 显示器与两串 Space，构造“引擎当前在 A 屏 Space、新窗口 live 归属 B 屏 Space”的一趟对账；断言窗口进入 B 屏 Visible Space 的链，A 屏链不变。
- [ ] 构造 bounds 同时与两块屏相交的窗口；断言它只进入一个 Visible Space 的链，不出现双链成员。
- [ ] 构造 live Space 归属为空（不可见 Space）的窗口；断言不纳管、不写几何，并留下诊断。
- [ ] 构造 live Space 归属不可读的窗口；断言只用几何提示纳管，且诊断标明这是回退（ADR-0032：不可读不是“不存在”）。
- [ ] 断言首次纳管不写窗口位置（记录型 writer 零几何写入）。
- [ ] 布局按窗口归属屏的 `visibleFrame` 计算，而不是引擎当前 Space 的屏。
- [ ] 同一窗口的归属在两趟对账之间不变时，链位置稳定，不被两块屏来回搬。

## Answer

（实现后填写。）
