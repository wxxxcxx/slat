# Native tab 展示连续性：协调者验收

日期：2026-09-20。**状态：通过本轮列出的自动化与真机验收。**

对应[批准方案](native-tab-presentation-plan-2026-09-20.md)。OMP 实施和测试，协调者提出问题、审查、构建并独占真机验收。基准为任务开始时的 dirty 源码快照 `/tmp/spool-presentation-baseline-20260920`，不是 HEAD；保留此前的全屏还原、焦点和不可见 Space 布局工作。

## 修复与审查结论

1. Bar 与边框以完整 ECS Entity（含 generation）为展示身份，WinID 只作为可变原生目标。同一展示状态的换绑不再触发图标退出/进入、位移、透明度或 Overlay 重排。普通新增/删除仍由状态差异派生动画。
2. 未决离开复用原有有界 intake 生命周期，保留槽位和最后确认的边框；不把保存几何冒充新观察。未决窗口禁止原生写入、焦点和拖动。重复观察不延长期限，没有新增等待定时器。
3. Ghostty 的真实漏配来自回调层贪心消费：新 tab join 后先收到未管理辅助 surface leave，真正旧 tab leave 随后才到。保留原始 Space halves，在 ECS 统一检查已绑定 source、incarnation、候选资格和唯一性；辅助事件不再抢走有效证据，歧义拒绝而不是先到先得。
4. 全屏回归发现已有缺口：同进程邻窗在隐藏 Space 中被完整 AX 列表遗漏，但 CG、原生 Space 和保留的 AX 控制目标仍有效。现仅在同一已绑定窗口有唯一且匹配布局的非全屏 Space、唯一连接显示器、明确不同的可见 Space、安全控制目标时恢复可操作状态。未知可见性、歧义、迁移、已确认缺席等仍阻止恢复；这不是跨 surface 身份识别。

仍严格遵循 [ADR 0012](../adr/0013-space-handover-only-native-identity.md)：跨 surface 身份只由 Space 交接决定，没有标题、几何、应用名或消失/出现间隔后备方案。审查纠正了拖动锚点检查、Wait 证据被提前消费、无效测试夹具、未知可见性被当作隐藏状态等问题。最终没有未解决的阻塞审查项。

实施记录：[Bar](native-tab-presentation-bar-implementation-2026-09-20.md)、[生命周期与边框](native-tab-presentation-implementation-2026-09-20.md)、[Space 配对](native-tab-space-pairing-fix-2026-09-20.md)、[独立 raw-event 测试](native-tab-raw-intake-tests-2026-09-20.md)、[隐藏邻窗](native-tab-hidden-neighbor-followup-2026-09-20.md)。

## 最终构建与检查

最终 SHA256：`6cbf83aa8d85d536a671afc3f61b6b2eb6237612ce5c0d904c3b2e10ebd3172c`。
运行 PID 21224，映像 inode 100225469；已验证磁盘二进制、进程映像与构建来源一致。

- `cargo fmt --check` 通过。
- `cargo test --workspace`：1,409 通过，0 失败，2 忽略；其中 Spool 1,277 通过。
- `cargo clippy --workspace --all-targets` 通过，无编译警告。
- `cargo build -p spool` 通过。
- 完整检查前后及真机验收结束时 Rust/manifest 哈希相同。

[检查日志和源码哈希](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/final-verification-2)、[运行映像](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/final-daemon-2.json)。

## 最终构建的真机结果

| 场景 | 结果与证据 |
| --- | --- |
| Finder 普通 6 次 | Entity 204v0、固定 Bar 位置与透明度、原生外框稳定，6 次交接，边框检查 1,327 帧无缺失。[分析](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/finder-final2-normal/analysis.json) |
| Finder 快速 12 次 | 同一 Entity，12 次交接，无 Bar 插入/退出、无 Overlay 撤回，1,314 帧边框检查无缺失。[分析](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/finder-final2-rapid/analysis.json) |
| Ghostty 普通 6 次 | Entity 200v0、固定 Bar 和外框、独立邻窗不移动，6 次交接，1,322 帧边框检查无缺失。[分析](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/ghostty-final2-normal/analysis.json) |
| Ghostty 快速 12 次 | 同一 Entity，12 次交接，无 Bar 插入/退出、无 Overlay 撤回，独立邻窗稳定，1,310 帧边框检查无缺失。[分析](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/ghostty-final2-rapid/analysis.json) |
| 两应用关闭选中 tab | 原生已验证转到另一个自建 tab；各一次 Space 换绑，保留 Entity，Bar 没有插入/退出。 |
| 两应用关闭最后 tab | 原生外框消失；Bar 正常派生退出动画并收敛，不留图标。Finder 在 0.5 秒读回仍有 unavailable 生命周期条目，但图标已移除，最终条目也已退役。[Finder](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/finder-final2-close/summary.json)、[Ghostty](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/ghostty-final2-close/summary.json) |
| Ghostty 全屏往返 | 隐藏源 Space 1 的同进程邻窗 80897 从原生 x=870 收缩到 x=8，保持 available=true；10:37:32.126 UTC 的 frame_commit 明确完成写入，退出全屏输入在 10:37:45.314 才发生。隐藏阶段两次读回均保持 x=8；还原后焦点为还原窗口 80892，布局按还原接入流程派生动画。[阶段读回](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/ghostty-final2-fullscreen/compact.json)、[写入日志](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/ghostty-final2-fullscreen/daemon-slice.log) |

36 次切换共 11,500 次原生采样，最大采样间隙约 57.1ms。协调者查看了两应用截图与四组 Bar 时间拼图。像素检查覆盖全部解码视频帧中的固定、已核实边框线段（共 5,273 帧）；不声称覆盖每个边框像素或录制帧之间的瞬间。拼图尾部黑块是未填充格子。

## 失败证据与覆盖边界

初版候选 `390205…` 曾通过 Finder 却在 Ghostty 失败，未被接受。原始 UTC 08:58:46 事件为 join80868 `.674774`、未管理辅助面板 leave80886 `.674820`、真实旧 tab leave80892 `.674868`。旧回调错误消费前两者导致重建实体。[原始日志](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/ghostty-raw-1/daemon-slice.log)。最终真机切换未再次出现该辅助面板插队，已用原始事件序列进行回归测试，不能将最终真机成功描述为重新触发了该特定干扰。

候选 1 `7a4656…` 的 36 次切 tab 已通过，但全屏测试暴露隐藏邻窗问题；其失败日志保留，最终通过以候选 2 为准。新增正向测试先用完整 AX 遗漏夹具证明失败，再验证实际原生写入；未知可见性保护有反向突变失败证据。布局 strip 匹配保护经代码审查，但没有独立的突变判别测试。浮动窗口、多显示器全部排列和所有第三方 tab 实现未在本轮逐项真机覆盖。

## 清理

仅关闭自建 Finder 80913/80918 和专用 Ghostty 58008 的空白测试窗口；保留用户 Finder 80657、原有 Ghostty 进程及用户 Spaces。专用 Ghostty 进程已退出，Spool 与原生列表均无自建 tab 残留。已恢复 Space 1、测试前 Chrome 窗口 46791 的焦点。[清理读回](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/cleanup-final.json)。本轮 OMP worker 均已释放，最终已验收构建保持运行。
