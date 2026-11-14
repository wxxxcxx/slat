# 07: 接入私有写 dispatcher，只启用通过能力卡的候选

**需要构建：** 当窗口写入需要判断是否使用私有快速路径时，系统能力层只查询准入注册表；eligible 能力可以使用，未准入、运行期 no-op、状态分叉或恢复失败时立即回退 AX，用户仍得到与现有实现相同的写入结果。

**阻塞于：** 03 - 用 WindowServer frame 验证 place 写入；06 - 建立私有写能力卡和可逆真机探针

**状态：** ready-for-agent

- [ ] 私有写 dispatcher 只能调用准入注册表中明确标记为 eligible 的能力。
- [ ] 当前探针中已证伪的 move、transform、alpha、sub-level 和 tag 写入保持禁用。
- [ ] 私有写成功后仍通过 WindowServer 与 AX/app frame 验证实际结果；视觉与 AX 语义不一致时按失败处理。
- [ ] 私有写失败、no-op、超时或状态分叉时回退 AX，并保持现有容差、慢路径和未确认停手规则。
- [ ] Core 仍只依赖 `WindowWriting` 的语义，不出现私有写开关或能力名。
- [ ] 当前构建即使没有任何 eligible 第三方写能力，也保持全部现有行为且不报假成功。
- [ ] 测试覆盖 eligible、rejected、no-op、回退、并发和恢复。
- [ ] 现有测试套件全绿，且不删除测试来换取绿灯。
