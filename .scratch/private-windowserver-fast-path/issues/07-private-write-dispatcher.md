# 07: 接入私有写 dispatcher，只启用通过能力卡的候选

**需要构建：** 当窗口写入需要判断是否使用私有快速路径时，系统能力层只查询准入注册表；eligible 能力可以使用，未准入、运行期 no-op、状态分叉或恢复失败时立即回退 AX，用户仍得到与现有实现相同的写入结果。

**阻塞于：** 03 - 用 WindowServer frame 验证 place 写入；06 - 建立私有写能力卡和可逆真机探针

**状态：** resolved

- [x] 私有写 dispatcher 只能调用准入注册表中明确标记为 eligible 的能力。
- [x] 当前探针中已证伪的 move、transform、alpha、sub-level 和 tag 写入保持禁用。
- [x] 私有写成功后仍通过 WindowServer 与 AX/app frame 验证实际结果；视觉与 AX 语义不一致时按失败处理。
- [x] 私有写失败、no-op、超时或状态分叉时回退 AX，并保持现有容差、慢路径和未确认停手规则。
- [x] Core 仍只依赖 `WindowWriting` 的语义，不出现私有写开关或能力名。
- [x] 当前构建即使没有任何 eligible 第三方写能力，也保持全部现有行为且不报假成功。
- [x] 测试覆盖 eligible、rejected、no-op、回退、并发和恢复。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

- 新增 OS 内部 `PrivateWriteAdmissionRegistry` 与 `PrivateWindowWriteDispatcher`。registry 只接受 `capability == .frame`、`verdict == eligible`、至少 20 次、stable 且 restored 的能力卡结果。
- 当前生产 registry 明确为空：move/alpha/sub-level/transform/tags 已被证伪；order/Space 没有可逆准入结论；brightness 缺视觉证据。因此现有 AX `place` 协议仍是唯一生产写入路径。
- Dispatcher 不信任返回值：eligible 候选返回成功后仍独立 readback，并按共享 1pt/2pt 容差判断；no-op 返回 `noOp`，其余失败、超时和状态分叉均返回显式 fallback outcome。
- `SystemWindowWriter.place` 只把 dispatcher 当作候选快路径；私有写成功后还必须同时满足 WindowServer frame 与 AX/app frame，任一侧不一致都会继续完整 AX 协议。
- 同窗口 dispatcher 调用按 WindowID 串行化；一次失败不会留下粘滞状态，下一次 dispatch 仍可成功。
- Core 不出现 dispatcher、private write 或 capability-card 类型；新增源码扫描固定该边界。
- 测试覆盖 eligible、rejected 不调用、no-op、failure、timeout、state divergence、恢复、同窗口并发、生产空 registry，以及私有写必须双路 frame 一致的判定。
- `swift test --package-path .`：294 tests / 50 suites，全绿。

未覆盖：当前没有任何 eligible 第三方 frame 写能力，因此生产路径没有行为变化，也不会报私有写假成功。

## Answer

- 新增 OS 内部 `PrivateWriteAdmissionRegistry` 与 `PrivateWindowWriteDispatcher`。registry 只接受 `capability == .frame`、`verdict == eligible`、至少 20 次、stable 且 restored 的能力卡结果。
- 当前生产 registry 明确为空：move/alpha/sub-level/transform/tags 已被证伪；order/Space 没有可逆准入结论；brightness 缺视觉证据。因此现有 AX `place` 协议仍是唯一生产写入路径。
- Dispatcher 不信任返回值：eligible 候选返回成功后仍独立 readback，并按共享 1pt/2pt 容差判断；no-op 返回 `noOp`，其余失败、超时和状态分叉均返回显式 fallback outcome。
- `SystemWindowWriter.place` 只把 dispatcher 当作候选快路径；私有写成功后还必须同时满足 WindowServer frame 与 AX/app frame，任一侧不一致都会继续完整 AX 协议。
- 同窗口 dispatcher 调用按 WindowID 串行化；一次失败不会留下粘滞状态，下一次 dispatch 仍可成功。
- Core 不出现 dispatcher、private write 或 capability-card 类型；新增源码扫描固定该边界。
- 测试覆盖 eligible、rejected 不调用、no-op、failure、timeout、state divergence、恢复、同窗口并发、生产空 registry，以及私有写必须双路 frame 一致的判定。
- `swift test --package-path .`：294 tests / 50 suites，全绿。

未覆盖：当前没有任何 eligible 第三方 frame 写能力，因此生产路径没有行为变化，也不会报私有写假成功。

