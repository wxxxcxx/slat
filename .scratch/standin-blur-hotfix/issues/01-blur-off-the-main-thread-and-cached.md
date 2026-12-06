# 01: 模糊只算一次、且不卡引擎主线程

**需要构建：** 替身模糊仍然生效（替身与真实窗口一眼可分），但**引擎主线程永不被模糊阻塞**：`spool status` / `spool action` 在替身出现、交换、重排期间都能即时响应；同一张截图 + 同一半径只模糊一次。

**阻塞于：** 无（这是 #159 引入的回归）

**状态：** ready-for-agent

**依据：** 实测事故（2026-12-07）：重启到含 #159 的二进制后 `spool status` / `spool action` 全部超时（客户端 `Resource temporarily unavailable`、daemon 侧 `response_write_failed: Broken pipe / Socket is not connected`）。`sample <pid> 2` 显示**主线程整整 2 秒**停在
`snapshot_blur::gaussian_like_blur`，调用链是 `reconcile::tick → standin_host::engine → system_standin::port::apply_content → blur_image`。当前临时绕过：`standinControls.blur = false`。

## 根因推断（实现时逐条确认）

1. **每次 apply_content 都重算**：模糊挂在呈现层，而不是「新截图 × 半径」的一次性计算；同一张快照被反复 apply（交换/重排/动画 tick 都会 apply）时每次重算。
2. **跑在引擎主线程**：`apply_content` 在 reconcile 趟里同步执行，于是主线程被占，RPC 响应全部迟到（客户端超时后 daemon 写响应报 Broken pipe）。
3. **debug 构建慢两个数量级**：release 实测 1000×700 一次 12.9–16.6ms；debug 下同尺寸可到数百 ms，owner 的窗口更大（Orca 窗口 1143×1025 pt @2x ≈ 2286×2050 px），叠加第 1 条的反复计算就是秒级。

## 修法（已定）

1. **只在截图更新时算一次**：把模糊从 `apply_content` 挪到「拿到新 `CGImage` 之后」——最自然的位置是快照线程（`crates/spool-daemon/src/snapshot_worker/`）或平台捕获回调用位置；presenter 只接收**已模糊**的图。
2. **按「截图身份 + 半径」缓存**：同一 `CGImage`（指针/世代号）与同一 radius 复用上一次结果；radius 改变才重算。
3. **不在主线程做重活**：若必须留在平台层，至少放到后台队列并把结果回投主线程（`dispatch_async` 到主队列应用图层），且**不要**在 reconcile 趟里同步等待。
4. **像素预算保护**：源图超过预算（例如 4M 像素）时先降采样模糊再放大（观感等价），保证最坏情况有界。
5. **回归守卫**：一条测试或脚本级断言「debug 下 1000×700 模糊 ≤ 400ms」「同一图 + 同半径第二次不重算」；再加一条「引擎主线程在替身呈现期间不被占用超过 X ms」的证据（可用 sample 或计时探针，写进回报）。

## 验收标准

- [ ] 模糊只按「新截图 × 半径」计算一次（同一图第二次 apply 不重算，有测试或计时证据）
- [ ] 引擎主线程不再同步执行模糊：`spool status` 在替身呈现/交换/重排期间都能在客户端超时前响应（给出实测：三次 status 的往返耗时）
- [ ] 超大图有像素预算/降采样保护
- [ ] debug 构建下不再出现 2 秒卡死（给出实测数字）
- [ ] `cargo test --workspace`、`./scripts/check`、`./scripts/test-e2e` 全绿
- [ ] 真机项登记为 `待人工验收`：替身正常显示、模糊仍生效、交换/重排期间 CLI 无超时
