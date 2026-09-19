# 窗口身份对照：yabai / Rift / paper.spoon（Hammerspoon）

调研日期：2026-09-18。范围：三个同类工具各自**如何跟踪窗口**、**"唯一标识"是什么**、**如何防护标识不稳定**、**如何排除非窗口 surface**、**如何在断连/重启后重新发现窗口**。仅源码与官方文档阅读；**没有安装、运行或实测**任何一个工具。

固定快照：

| 项目 | 固定版本 | 提交时间 | 备注 |
| --- | --- | --- | --- |
| yabai | `dd845723416f5fe92af49fad5ebab00369e07edd` | 2026-06-14 | 与 `window-tiling-policy.md` [Y1]-[Y5] 同一 pin |
| Rift | `beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1` | 2026-09-04 | 与 `window-tiling-policy.md` [RF1]-[RF5] 同一 pin |
| PaperWM.spoon | `e86139b4dfe9a181be900c7b21a54ee10a4a5a5d`（main HEAD，2026-09-03） | 2026-09-03 | 本次新 pin（上游为 `mogenson/PaperWM.spoon`） |
| Hammerspoon | `23e387e2805a9890066366e0ac96c71b27f0cfd5`（master HEAD，2026-07-08） | 2026-07-08 | paper.spoon 依赖的一手 API 契约来源 |

上一轮结论见 [窗口身份：编号复用、NSWindow.windowNumber 与 CFHash](window-identity-2026-09-16.md)：`kCGWindowNumber` 只被文档保证"当前用户会话内唯一"，寿命与复用无保证。本文回答的是**同类工具在这同一片不确定上各自做了什么选择**。

行号说明：本文的行号取自 GitHub blob 页自带的 symbol 元数据（0-based）+1；这一约定用三处交叉验证过——`src/misc/helpers.h` 的 `ax_window_id` 元数据 498 / 实际 L499、`src/window.h` 的 `id_ptr` 实际 L92、`src/window.c` 的 `window_create` 元数据 1092 / 实际 L1093（与既有文档 [Y2] 的 1093 一致）。

---

## 结论摘要

- **三者都没有发明新的身份类型，最后都落回 `CGWindowID`（window number）**：yabai 把 `uint32_t id` 当主键；Rift 的 `WindowId { pid, idx }` 里 `idx` 就是 `CGWindowID`（拿不到时退化成"应用内自增序号"）；paper.spoon 用 `hs.window:id()`，即 Hammerspoon `HSwindow.winID`（`CGWindowID`）。yabai / Rift / Hammerspoon 三家**都通过同一个私有 API `_AXUIElementGetWindow(AXUIElementRef, CGWindowID*)` 从 AX 元素取出这个编号**。
- **"复用防护"其实不存在**：三者的查找都是纯表查找（yabai `table_find`、Rift `HashMap<WindowId,_>`、Hammerspoon `hs.window.get(id)` 的 id/标题匹配），没有 pid 校验、几何校验或"这个新窗口真的是新窗口吗"的确认。yabai 和 Rift 在 id 已存在时的行为是**丢弃新窗口**（`if (existing_window) { CFRelease(context); return; }` / `"Window already registered; skipping duplicate"`），而不是重绑定。
- **只有 Rift 明确承认"AX 侧窗口身份会被系统重键（rekey）"**，并为它写了双向映射与迁移路径（`WindowServerId ↔ WindowId`、`transfer_persistent_window_metadata`、stale 清理、`Request::WindowMaybeDestroyed` 存活查询）。yabai 只有一个 `uint32_t *volatile id_ptr` 的 CAS 做"这条 window 记录是否还有效"；paper.spoon 完全押在 `hs.window.filter` 的事件 + `hs.window.get(id)` 重新查询上。
- **原生 tab 三家都没有正面答案**：yabai 官方文档全文搜不到 "tab"；Rift 靠 WindowServer 侧身份与 native-fullscreen 记录间接兜住；paper.spoon 用 `hs.window:tabCount()` 判定"带 tab 的窗口不支持"并弹通知（它自己的注释还提到 Finder/Terminal 的 tab 会以独立窗口出现）。
- **公开文档对"身份"的承诺都很弱**：最强的一句是 Hammerspoon 的 *"Gets the unique identifier of the window"*；yabai 只有 `WINDOW_SEL := ... | <window id>` 这一级别；最保守的反而是 Rift 的源码注释 *"It is not stable across restarts of the window manager."*。这与 2026-09-16 的结论一致：**没有任何一方承诺寿命**。

---

## 一、yabai

### 1.1 唯一标识是什么（类型 / 产生位置 / 比较点）

- **类型**：`struct window` 同时持有 AX 元素引用和一个 `uint32_t` 编号（**源码原句**，`src/window.h`）：

  ```c
  struct window {                       // window.h:87
      struct application *application;  //  :89
      AXUIElementRef ref;               //  :90
      uint32_t id;                      //  :91
      uint32_t *volatile id_ptr;        //  :92
      ...
  ```

  `id` 就是 `kCGWindowNumber`；`id_ptr` 是指向自己的 `id` 的指针，被当作"记录有效性信号量"使用（见 1.2）。

- **产生位置**：`ax_window_id()`（`src/misc/helpers.h:499`）——**源码原句**：`static inline uint32_t ax_window_id(AXUIElementRef ref) { uint32_t wid = 0; _AXUIElementGetWindow(ref, &wid); return wid; }`。同一个文件里紧跟着 `ax_window_pid()`：`return *(pid_t *)((void *) ref + 0x10);`（直接按内存偏移读 AX 元素里的 pid，不是 API 调用）。
- **赋值位置**：`window_create()`（`src/window.c:1093`）——**源码原句**：`window->id = window_id; window->id_ptr = &window->id;`。`window_id` 由调用方传入：AX 通知路径里是 `EVENT_HANDLER(WINDOW_CREATED)` 的 `uint32_t window_id = ax_window_id(context);`；枚举路径里是 `window_manager_add_application_windows` 的 `uint32_t window_id = ax_window_id(window_ref);`。
- **比较/查找点**：`window_manager_find_window()`（`src/window_manager.c:1394`）——**源码原句**：`return table_find(&wm->window, &window_id);`；哈希与比较就是 `*(uint32_t *) key`（`hash_wm` / `compare_wm`，紧邻 `window_manager_is_window_eligible`（`:19`）之前的两个宏定义函数）。`window_manager_remove_window:1399` / `window_manager_add_window` 同样以 `&window->id` 为键。**所有**事件处理函数都以 `window_manager_find_window()` 开头，再用 `window->id` 与 view/node/space 里的记录比对。
- **注册点**：`window_manager_create_and_add_window()`（`window_manager.c:1438`）；批量枚举在 `window_manager_add_application_windows:1546` 与 `window_manager_add_existing_application_windows:1607`。

### 1.2 稳定性假设与防护

| 机制 | 源码事实 | 结论 |
| --- | --- | --- |
| 记录有效性 | `window->id_ptr` 的原子 CAS：`__sync_bool_compare_and_swap(&window->id_ptr, &window->id, &window->id)`（WINDOW_FOCUSED / WINDOW_MOVED / WINDOW_RESIZED / WINDOW_MINIMIZED / WINDOW_DEMINIMIZED / WINDOW_TITLE_CHANGED / SLS_WINDOW_DESTROYED / MOUSE_UP / MOUSE_DRAGGED 开头都有） | 这是一个**"这条 window 记录还在不在"的检查**，不是"这个编号是否被复用"的检查（我们的推断） |
| 唯一的置空处 | 只有 `EVENT_HANDLER(APPLICATION_TERMINATED)` 里 `__sync_bool_compare_and_swap(&window->id_ptr, &window->id, NULL)` → 之后同一窗口的排队事件会被忽略 | debug 文案写的是 *"has been marked invalid by the system, ignoring event.."*，但**置空者是 yabai 自己**，不是"系统"（我们的推断） |
| 应用退出 | `APPLICATION_TERMINATED` 逐窗口 CAS→`window_manager_remove_window`→`window_unobserve`→`window_destroy()`（`window.c:1136`，第一行 `window->id = 0;`） | 跨应用重启靠"整应用销毁重建"，没有跨进程持久化身份 |
| id 复用 | **没有** pid / 几何 / 存活查询式防护。重复 id 的处理是**丢弃新窗口**：`WINDOW_CREATED` 里 `if (existing_window) { CFRelease(context); return; }`；枚举里 `if (!window_id || window_manager_find_window(wm, window_id)) continue;` | 若 WindowServer 真的复用编号，yabai 会把新窗口当成"已存在"而忽略，事件也会被派发到旧的 `struct window`（推断） |
| 源码注释 | 我读到的 window.c / window_manager.c / event_loop.c 中没有关于 id 复用、寿命的注释；文档（asciidoc）没有 "tab" 一词 | 上游**没有**任何承认或否认复用的一手文字 |

### 1.3 非窗口 surface / 附属窗口的排除

- `window_manager_is_window_eligible()`（`window_manager.c:19`）：`window->is_root && (window_is_real(window) || window_check_rule_flag(window, WINDOW_RULE_MANAGED))`——**eligibility 与 tiling admission 分开**。
- `window_is_real()`（`window.c:1044`）：`role == kAXWindowRole` 且 subrole ∈ {`AXStandardWindow`, `AXFloatingWindow`, `AXDialog`}。
- `window_is_standard()`（`window.c:1062`）：只认 `AXStandardWindow`；`window_level_is_standard()`（`window.c:1078`）：`window_level(window->id) == g_layer_normal_window_level`；`window_is_unknown()`（`window.c:1084`）：subrole == `kAXUnknownSubrole`。
- root 判定：`window->is_root = !window_parent(window->id) || window_is_root(window)`（`window_create`），其中 `window_is_root()` 读 AXParent 并与 `application->ref` 比较（AXParent 指向应用 ⇒ 认为是 root）。
- 显式丢弃：枚举里 `if (!window_id) continue;` 附带注释说明 Finder 会返回空 window id 的窗口（*"This is likely the desktop window"*）。
- 自己的附属窗口：`window_manager_find_window_at_point*` 系列对进程名为 `borders` 的连接做额外一次 `SLSFindWindowAndOwner`（`window_manager_window_connection_is_jankyborders`），避免把外部 bar 当成普通窗口。

### 1.4 重新发现的路径

- **AXObserver 事件为主**：每应用一个 `AXObserver`（`application_observe`），应用启动 → `APPLICATION_LAUNCHED` → `window_manager_add_application_windows()` 遍历该应用的 AX 窗口列表。
- **窗口服务器事件为补充**：`update_window_notifications()`（`src/event_loop.c:16`）调用 `SLSRequestNotificationsForWindows`；注释写明 Sequoia/Tahoe 起改为**订阅全部已知窗口**：*"Subscribe to all windows because of window_destroyed (and ordered) notifications"*。`SLS_WINDOW_DESTROYED` 事件走与 AX `kAXUIElementDestroyedNotification` 相同的销毁路径。
- **枚举不完整时的 workaround（关键）**：`window_manager_add_existing_application_windows()`（`window_manager.c:1607`）比较"全局窗口数 vs 该应用已解析窗口数"，不一致时打日志 *"has %d windows that are not yet resolved, attempting workaround"*，注释原文：**"MacOS API does not return AXUIElementRef of windows on inactive spaces. However, we can just brute-force the element_id and create the AXUIElementRef ourselves."** 之后把重建出的元素交给 `window_manager_create_and_add_window(sm, wm, application, element_ref, element_wid, false)`。**这两个函数名是我读到的调用点；重建 element_ref 的具体私有 API 未逐行确认**（见"未验证"）。
- **应用重启 / yabai 重启**：没有持久化身份；应用重启走 `APPLICATION_LAUNCHED` 全量重枚举，yabai 自身重启后由 `update_window_notifications` + 各应用 launch 路径重新订阅（推断，基于 1.1–1.4 的调用链）。

### 1.4b 补读：element_id 重建的确切实现（父代理，2026-09-18）

原文把这条列为"未验证"（未验证第 2 条）。补读 pin `dd84572` 的 `src/window_manager.c`
后确认：workaround 就在 `window_manager_add_existing_application_windows()` 内，**没有**
单独的 helper——`src/misc/helpers.h` 里没有任何 token/remote/element_id 构造函数（已核对）。
以下为源码原句（`window_manager.c:1661-1710`）：

```c
                //
                // NOTE(asmvik): MacOS API does not return AXUIElementRef of windows on inactive spaces.
                // However, we can just brute-force the element_id and create the AXUIElementRef ourselves.
                //
                // :Attribution
                // https://github.com/decodism
                // https://github.com/lwouis/alt-tab-macos/issues/1324#issuecomment-2631035482
                //

                CFMutableDataRef data_ref = CFDataCreateMutable(NULL, 0x14);
                CFDataIncreaseLength(data_ref, 0x14);

                uint8_t *data = CFDataGetMutableBytePtr(data_ref);
                *(uint32_t *) (data + 0x0) = application->pid;
                *(uint32_t *) (data + 0x8) = 0x636f636f;

                for (uint64_t element_id = 0; element_id < 0x7fff; ++element_id) {
                    int app_window_list_len = ts_buf_len(app_window_list);
                    if (app_window_list_len == 0) break;

                    memcpy(data+0xc, &element_id, sizeof(uint64_t));
                    AXUIElementRef element_ref = _AXUIElementCreateWithRemoteToken(data_ref);

                    const void *role = NULL;
                    AXUIElementCopyAttributeValue(element_ref, kAXRoleAttribute, &role);

                    if (role) {
                        if (CFEqual(role, kAXWindowRole)) {
                            uint32_t element_wid = ax_window_id(element_ref);
                            bool matched = false;

                            if (element_wid != 0) {
                                for (int i = 0; i < app_window_list_len; ++i) {
                                    if (app_window_list[i] == element_wid) {
                                        matched = true;
                                        ts_buf_del(app_window_list, i);
                                        break;
                                    }
                                }
                            }

                            if (matched) {
                                window_manager_create_and_add_window(sm, wm, application, element_ref, element_wid, false);
                            } else {
                                CFRelease(element_ref);
                            }
                        }

                        CFRelease(role);
                    }
                }
```

**token 布局（20 字节 = 0x14）**：

| 偏移 | 内容 | 值 |
| --- | --- | --- |
| `+0x0` | pid（4 字节） | `application->pid` |
| `+0x4` | 填充（4 字节） | 0（`CFDataIncreaseLength` 清零） |
| `+0x8` | 魔数（4 字节） | `0x636f636f`（`"coco"`） |
| `+0xc` | `element_id`（8 字节） | 暴力枚举 `0 .. 0x7fff` |

**与 Spool 自己的发现路径逐项对照**（`src/manager/discovery.rs:580-600`）：

| 维度 | yabai | Spool |
| --- | --- | --- |
| token 布局 | pid / 0 / `coco` / element_id，20 字节 | **完全相同**（`bytes[0..4]=pid`、`[4..8]=0`、`[8..12]=0x636f_636f`、`[12..20]=element_id`） |
| `element_id` 上界 | `< 0x7fff` | `ELEMENT_LIMIT: u16 = 0x7fff` |
| 触发条件 | 计数不一致：`global_window_count != window_count - empty_count` | 分步发现：候选来自窗口服务器清单减去 `remaining` |
| 匹配方式 | 重建元素读 `AXRole`，`ax_window_id()` 必须命中该应用"尚无 `struct window`"的 id 列表 | `try_ax_window_id(element).filter(\|id\| remaining.contains(id))` |
| 每次候选的 AX 调用 | 1 次 role + 1 次 `_AXUIElementGetWindow` | 同样每步一次同步 AX 调用（`ProbeStage` 状态机） |
| 预算/阻塞 | 单次循环最多 32767 次，靠 `app_window_list_len == 0` 提前 break；仍有一次性长时间同步循环 | 每 tick 有预算（`take_budget`/`take_step`），跨 tick 分步，不阻塞主线程 |
| 失败处理 | 未解决的窗口把应用推进 `wm->applications_to_refresh` 重试 | 有界重试与 `METADATA_ATTEMPTS` 上限 |
| 资源释放 | `role` 为 NULL、或 role 非 `kAXWindowRole` 时 **`element_ref` 未释放**（只在 `matched == false` 分支里 `CFRelease`）——最多可泄漏 0x7fff 个元素句柄 | 不适用（Rust 侧不持有裸 CF 引用） |

**对 Spool 的三条含义（我们的推断，不是上游结论）**：

1. **我们已经在用同一个 workaround**，yabai 在这条路上没有额外能力可借鉴；差别只在编排（"计数不一致才扫 + 失败入重试队列" vs 我们的按 tick 分步预算）。若将来要减少首次发现延迟，可以考虑 yabai 那种"只在计数不一致时启动全量扫描"的触发式思路，而不是无条件扫描。
2. **上游注释独立佐证了本文第四轮的实测**：yabai 自己写着 *"MacOS API does not return AXUIElementRef of windows on inactive spaces"*，正是我们观测到的"窗口进入不可见 Space 后从 `AXWindows` 消失"。这条从两个独立来源得到确认。
3. **它解决不了 tab 身份问题**：重建出来的元素正是按**表面**存在的那个 AXWindow 元素，`element_wid` 也是同一个 `CGWindowID`；对多 tab 窗口，暴力枚举只会枚举到"当前被公开的那个表面"。所以 yabai 的门路与"跨 tab 识别同一扇窗"是两件事，不构成替代方案。
4. 顺带：这条 trick 的出处被上游标注为 `decodism` 与 `lwouis/alt-tab-macos` issue #1324 的评论——如果要追这条私有 API 用法的原始来源，应从那两个引用继续。

### 1.4c 父代理实测：element_id 重建在 macOS 26.6.2 上的行为

给 `examples/native_window_probe/ax_element_tree.m` 加了 `brute` 模式（`brute [ids...]`）：
按上面的 20 字节 token 逐 `element_id` 重建元素，**先读 wid 再读 role**（与 Spool 的
`ProbeStage::Identify` 同序；yabai 是先读 role），命中待查集合即打印并从集合移除。
样本为本机 macOS 26.6.2：Ghostty（对照组）与 Google Chrome（存在 `AXWindows` 不公开的
窗口）。

| 目标窗口号 | `AXWindows` 是否公开 | 命中的 element_id | 该元素 role | 扫描数 | 耗时 |
| --- | --- | --- | --- | --- | --- |
| Ghostty 42463 | 是 | 63 | `AXRadioButton`（tab 按钮） | 64 | 0.04s |
| Ghostty 65680 / 65684 / 5066 / 5083 / 2309 | 部分 | 657 / 665 / 65 / 71 / 51 | `AXWindow` / `AXRadioButton` / `AXTextArea` | 666 | 0.06s |
| Chrome 46791（1470x842） | **否** | 3803 | `AXWindow` | 12507 | 0.15s |
| Chrome 66188 | 曾公开 | 12506 | `AXWindow` | 12507 | 0.15s |
| Chrome 51710（1470x149） | **否** | 3805 | **`AXButton`** | 3806 | 0.08s |

结论：

1. **这个 trick 在 macOS 26.6.2 上仍然有效**，并且能找回 `AXWindows` 完全不公开的窗口
   （Chrome 46791、51710 都不在 `AXWindows` 里，同进程的 `AXWindows` 当时只剩菜单栏）。
   上游注释说的 *"windows on inactive spaces"* 与本文第四轮的实测（窗口进入不可见 Space
   后从 `AXWindows` 消失）是同一件事，这里得到第三种证据。
2. **`_AXUIElementGetWindow` 对任意元素返回"它所属窗口"的 wid**，因此 wid 与元素是
   **多对一**：同一扇窗的 tab 按钮（`AXRadioButton`）、文本区（`AXTextArea`）、甚至工具栏
   按钮（`AXButton`）都会报同一个 wid。**不能用"wid 相等"判定"同一个元素"**，身份判定必须
   叠加 role；这也解释了本文前面几轮里"Finder 的 AXTab 子元素全部报当前公开窗口的 wid"。
3. **单次候选成本约 12µs**（wid 优先，`_AXUIElementGetWindow` 不跨进程）⇒ 扫满
   `0x7fff` 上限约 **0.4 秒**，Ghostty 这类小 AX 树几十毫秒。yabai 先读 role（跨进程 IPC），
   按本机实测的 AX 读延迟（常态 0.1ms 级、冷查询可达 56ms）推断，同一上限的扫描会慢两三个
   数量级——**这是推断，没有实测 yabai**。
4. **观察到一次瞬态全不命中**：同一 pid、同一批目标窗口号，先扫 32767 个 id **一个都没命中**
   （每候选仍 12µs，说明元素创建成功但没有窗口归属），几分钟后同样的扫描**全部命中**
   （3803 / 12506 / 3805）。同一时刻该进程的 `AXWindows` 读也失败过，随后一次 AX 树遍历
   （`children` 模式）之后恢复正常。最可能的解释是**该应用的 AX 服务当时处于冷/未就绪状态**，
   机制**未隔离**（见"未验证"）。含义：**一次扫描不命中不能当"窗口不存在"**，必须允许稍后
   重试——Spool 现有的有界重试与"失败不等于缺失"分界方向正确。
5. 本次观测到的 element id 都 `< 0x7fff`（Ghostty 51–665、Chrome 3803–12506），所以
   yabai / Rift / Spool 共用的 `0x7fff` 上界在样本内够用；但 id 由应用的 AX 服务分配，
   **不能假定它稳定**——第 4 点本身就是同一进程前后行为不同。

复现命令：

```sh
clang -fobjc-arc -Wall -Wextra -framework Cocoa -framework ApplicationServices \
  -o /tmp/ax_element_tree examples/native_window_probe/ax_element_tree.m
/tmp/ax_element_tree pid:820 32767 brute 42463 2309        # 对照组
/tmp/ax_element_tree pid:91292 32767 brute 46791 12506     # AXWindows 不公开的窗口
```

仍未实测：**重建出的元素能否可靠写入几何**（本次只读；写入会改动他人窗口，未做）。

**对 Spool 的含义：冷启动没复现，但我们的扫描有两个"静默放弃"形态。**

- **冷启动没复现**：新开 Calculator（`open -a Calculator`）后第一次 AX 交互就是扫描，直接命中
  （`with_wid=6, distinct_wids=1` → `wid=66784 role=AXWindow`）；对 Chrome 连续测 6 次全部稳定
  （`created=32767 with_wid=33 distinct_wids=10`，每轮 0.38–0.40s），而同一时刻 Chrome 的
  `AXWindows` 里 **0 个 `AXWindow`**。所以那次"整轮零命中"是瞬态、机制未隔离；顺带得到一条确定
  事实：**token 扫描能否命中与 `AXWindows` 是否公开该窗口完全独立**（Chrome 现在就是"AXWindows
  空、但扫描能找到它 10 个窗口号"）。
- **形态一：整轮零命中后无声结束。** `src/manager/discovery.rs` 的任务在
  `job.element >= ELEMENT_LIMIT && job.retry.is_none()` 时直接 `continue`（丢弃），既不告警也不重排；
  而 `discovery.enqueue` 的生产调用点只有应用首次出现时的 `systems.rs:292`。⇒ 若冷/异常状态
  恰好发生在应用启动那一刻，该应用的屏外窗口会一直不被发现，直到应用（或 daemon）重启。
  当时加测试钉住现状：`a_pass_that_resolves_nothing_is_dropped_without_a_retry`（断言"只扫一轮、
  无告警、队列判定 settled"）；该测试已于 2026-09-19 反转为
  `a_pass_that_resolves_nothing_is_walked_again_and_then_resolves`。
- **形态二：预算先于范围结束。** `app_time` 默认 250ms，而本机实测扫满 `0x7fff` 约 **0.37s**
  （≈12µs/元素），因此触发 `AX discovery exhausted its active-work budget` 时任务同样是**丢弃**而
  非从断点续跑，元素范围尾部实际不可达。当时加测试钉住现状：
  `the_active_work_budget_drops_a_job_before_the_range_ends`（断言预算在 200–300 次探测内触发、
  远未扫完、且队列 settled）；该测试已于 2026-09-19 反转为
  `the_active_work_allowance_covers_the_laps_it_retries`。

  **已实施（2026-09-19，`src/manager/discovery.rs`）**：按上述建议的修法落地，取的是"把额度调到
  覆盖它要重走的那几圈"这一形式，而不是引入按窗口重新计量的续跑状态：

  1. 新增 `LAP_STEPS = 0x7fff` 与 `LAP_ATTEMPTS = 2`；`DiscoveryBudget` 默认值改为
     `app_steps = LAP_STEPS × LAP_ATTEMPTS = 65534`、`app_time = 1500ms`。步数是权威上限，墙钟
     只兜底慢速 AX 服务器。（旧默认 `app_steps = 0x7fff × 8` 在本机从来没生效过——250ms 墙钟
     约 20800 次探测就先触发，实测 `highest == 20833`。）
  2. `DiscoveryJob` 增 `laps: u8`。走到元素范围末尾（`element >= ELEMENT_LIMIT && retry.is_none()`）
     且 `remaining` 非空时：`laps += 1`，未达上限就把 `element` 归零重走一圈（`deferred` 重试队列
     保留，因为那些 id 仍在 `remaining` 里）；达上限则 `warn!("AX discovery gave up with window ids
     still unresolved")` 并丢弃。
  3. 预算触发仍丢弃，但 `warn!` 带上 `unresolved` 的 id 列表（之前只有 `element`）。
  4. "轮间退避"不需要额外的定时字段：一个任务每 tick 最多用 2ms，一圈 ~0.37s 的探测本来就摊在
     约 200 个 tick 上，第二圈排在该应用队列尾部、与其它应用轮转。

  **残留（已知，未修）**：若某个应用的一圈探测比 1.5s 还慢（即 >45µs/元素），额度会在第二圈中途
  触发，尾部仍不可达；此时至少会告警并带上未解析的 id。要彻底消除就得把"预算"改成"每窗口计量 +
  断点续跑"，那会让 `job.steps`/`job.elapsed` 从终身累计变成按窗口重置，`discovery_metadata_retry_
  does_not_reset_the_application_budget`、`discovery_round_robins_across_ticks_and_only_charges_
  active_work`、`discovery_bounds_total_work_when_clock_and_cursor_never_advance`、
  `discovery_all_owner_errors_are_finite_and_do_not_starve_a_live_owner` 四条"有限性"测试的
  断言都要跟着改。

  回归：`a_pass_that_resolves_nothing_is_walked_again_and_then_resolves`（第二圈命中）、
  `the_active_work_allowance_covers_the_laps_it_retries`（按本机 12µs/元素计，两圈都走完才放弃，
  `highest == 0x7ffe`）；原有 20 条 discovery 测试一行未改仍全绿（`cargo test --workspace`：
  spool 1196 通过 / 0 失败 / 2 忽略）。

### 1.5 公开文档的原话（`doc/yabai.asciidoc`）

- `WINDOW_SEL := prev | next | first | last | recent | mouse | largest | smallest | sibling | first_nephew | second_nephew | uncle | first_cousin | second_cousin | STACK_SEL | DIR_SEL | <window id>`
- `*--window* ['<WINDOW_SEL>']:: Constrain matches to the selected window.`（`query` 域）
- `*scratchpad='<LABEL>'*:: Unique identifier used to identify a window scratchpad. + An identifier may only be assigned to a single window at any given time.`（这是文档里唯一出现 "unique identifier" 的地方，指的是 scratchpad label，不是窗口身份）
- 全文没有 "tab"（含 `--windows` 数据格式一节）。

### 1.6 yabai 汇总表

| 维度 | 结论 | 一手依据 |
| --- | --- | --- |
| 标识 | `kCGWindowNumber`（`uint32_t`），由 `_AXUIElementGetWindow` 从 AX 元素取出；哈希表键 | `window.h:87-93`、`helpers.h:499`、`window.c:1093`、`window_manager.c:1394` |
| 稳定性防护 | 只有 `id_ptr` CAS 的"记录有效性"；无 pid/几何/存活校验；id 已存在即丢弃新窗口 | `event_loop.c` 各 handler、`WINDOW_CREATED`、`create_and_add_window:1438` |
| 排除规则 | role/subrole 白名单（`window_is_real:1044`）、standard（`:1062`）、normal level（`:1078`）、AXUnknown（`:1084`）、root（AXParent==app）、window_id==0、`borders` 进程 | `window.c`、`window_manager.c:19`、`window_manager.c:961` 附近 |
| 重新发现 | AXObserver + `SLSRequestNotificationsForWindows`；枚举数不一致时"自造 AXUIElementRef"覆盖 inactive space | `event_loop.c:16`、`window_manager.c:1607` 注释 |

---

## 二、Rift

### 2.1 唯一标识是什么

- **类型**（`src/actor/app.rs:126`，**源码原句 + 文档注释**）：

  ```rust
  /// An identifier representing a window.
  ///
  /// This identifier is only valid for the lifetime of the process that owns it.
  /// It is not stable across restarts of the window manager.
  #[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
  pub struct WindowId {          // app.rs:126
      pub pid: pid_t,            // app.rs:127
      pub idx: NonZeroU32,       // app.rs:128
  }
  ```

  这是本次调研中**唯一一段上游主动写下"身份不稳定"的一手文字**。
- **`idx` 的真实语义 = `CGWindowID`**（两条独立证据）：
  - `impl From<WindowId> for WindowServerId { fn from(id: WindowId) -> Self { Self(id.idx.into()) } }`（`src/sys/window_server.rs`）；
  - `AXUIElement::fframe(&self, wid: WindowId)` 直接把它当 window number 用：`CGSGetWindowBounds(*G_CONNECTION, wid.idx.get(), &mut frame)`（`src/sys/axuielement.rs`）。
- **产生位置**：`impl TryFrom<&AXUIElement> for WindowServerId`（`src/sys/window_server.rs`）——**源码原句**：

  ```rust
  let mut id = 0;
  let res = unsafe { _AXUIElementGetWindow(element.raw_ptr().as_ptr(), &mut id) };
  if res != AXError::Success { return Err(AxError::Ax(res)); }
  if id == 0 { return Err(AxError::NotFound); }
  Ok(Self(id))
  ```

  注册路径（`src/actor/app.rs`，约 L1582，锚点同 [RF1]）——**源码原句**：

  ```rust
  let idx = window_server_id.and_then(WindowServerId::as_nonzero).unwrap_or_else(|| {
      self.last_window_idx += 1;
      NonZeroU32::new(self.last_window_idx).unwrap()
  });
  let wid = WindowId { pid: self.pid, idx };
  if self.windows.contains_key(&wid) {
      trace!(?wid, "Window already registered; skipping duplicate");
      return None;
  }
  ```

  即：**优先用 WindowServer 编号当 `idx`，拿不到时退化为"应用内自增序号"**（`State.last_window_idx`，字段见 `app.rs:407`）。
- **反向映射**（`fn id(&self, elem)`，同一文件）：先试 `WindowServerId::try_from(elem)` 且该 `wid` 已注册；否则回落到 `self.elem_to_wid.get(elem)`——`elem_to_wid: HashMap<AXUIElement, WindowId>`（`app.rs:406`）。另有 `AXUIElement::from_window_id(wid)` 用 `_AXUIElementCreateWithRemoteToken` 从 `(pid, idx)` 反向重建 AX 元素（token 里 offset 0xc 放的是 `element_id`），并且上游自己留了注释 **`// TODO: im not sure this works...`**——对"编号→元素"重建的不确定性有明确记录。
- **双重登记（Rift 与另两家的最大区别）**：`WindowStore`（`src/model/window_store.rs`）同时维护

  ```rust
  pub struct WindowStore {
      windows: HashMap<WindowId, WindowRecord>,
      window_servers: HashMap<WindowServerId, WindowServerRecord>,
      ...
  }
  struct WindowServerRecord {
      window_id: Option<WindowId>, visible: bool, observed: bool,
      space: Option<SpaceId>, info: Option<WindowServerInfo>,
      pending_native_fullscreen: Option<PendingNativeFullscreenState>,
  }
  ```

  并有 `track_window_server_id(wsid, window_id)`、`tracked_window_id(wsid)`、`remove_window_server_state(wsid)`。

### 2.2 稳定性假设与防护

- **明确承认 AX 身份会变**（`window_store.rs`，`transfer_persistent_window_metadata` 的文档注释，**源码原句**）：
  *"Move workspace/rule metadata from an old AX window id to a new one when macOS rekeys the same WindowServer window across sleep/wake or similar churn. The caller remains responsible for replacing any layout/window state that still references `from`."*
- **native fullscreen 也保存两份 id**：`NativeFullscreenRecord { original_window_id, current_window_id, window_server_id, workspace, last_known_user_space, fullscreen_space, transition }`——同一个"物理窗口"在进入/退出原生全屏前后可能对应不同 AX 窗口 id。
- **stale 清理 + 存活查询**：
  - `identify_stale_windows()`（`src/actor/reactor/events/window_discovery.rs`）产出 `StaleWindowObservation { info, suitable, ordered_in }`，判定 `unsuitable || invalid_layer || too_small || ordered_out`（`MIN_REAL_WINDOW_DIMENSION = 2.0`）；
  - 注释原文（**源码原句**）：*"A failed private WindowServer query is not evidence that a window died. Only explicit negative observations may retire an AX-omitted window."*
  - WindowServer 侧消失（`handle_window_server_destroyed`，`src/actor/reactor/events/space.rs`）：若 `ordered_in == Some(false)` 就直接 *"Promoting WindowServer disappearance to immediate WindowDestroyed"*；否则只标 hidden 并发出 `Request::WindowMaybeDestroyed(wid)` 回问 app actor（AX 侧是否还在）。这是三家当中**唯一的显式存活查询**。
- **事件源**：AX 侧 `src/sys/observer.rs`（每 pid 一个 `AXObserver`，`AXError::CannotComplete` 时 10 秒后重试注册一次，`remove_notification` 保留 refcon 防止 CF 竞态）；窗口服务器侧 `src/actor/window_notify.rs` 的 CGS 事件（`SpaceWindowDestroyed` / `SpaceWindowCreated`），注释说明 *"CGS emits SpaceWindowDestroyed when the window's connection drops out of the WindowServer membership for that space."*
- **重复 id**：注册时 `return None`（"skipping duplicate"）——与 yabai 同策略（丢弃，不重绑定）。

### 2.2b 补读：身份迁移的三条路径（父代理，2026-09-18）

原文把 Rift 的 rekey 与存活查询列为"仍未解决"（未验证第 4、5 条）。在 pin `beeac0e`
上补读后，三条路径都找到了生产调用点。

**（a）AX 重键迁移：唯一生产触发点是 WindowServerId → WindowId 的绑定变化。**

```rust
// src/actor/reactor/events/window_discovery.rs:108-124（源码原句）
    if let Some(new_wsid) = new_sys_id {
        if let Some(previous_wid) = state.windows.track_window_server_id(new_wsid, wid)
            && previous_wid != wid
        {
            let previous_state = state.windows.window(previous_wid).cloned();
            layout
                .layout_engine
                .rekey_window_identity(&mut state.windows, previous_wid, wid);
            ...
            outcome =
                outcome.with_layout_event(LayoutEvent::WindowRemovedPreserveFloating(previous_wid));
            state.windows.remove_window(previous_wid);
        }
```

`track_window_server_id`（`src/model/window_store.rs:337-360`）写 `window_servers[wsid].window_id = Some(wid)`、
清空旧 owner 的 `window_server_id`，并返回旧 owner。所以触发条件是：**同一个
`CGWindowID` 被一个新的 `WindowId` 认领**——旧记录被删除，其"布局/工作区偏好"
（`workspace`、`rule_floating`、`placement`、`visibility`、`pending_operation`、
`operation_generation`，见 `transfer_persistent_window_metadata:742-760`）搬给新 id。

注意它与 Spool 的做法不同：**Rift 迁移的是用户可见状态，`WindowId` 本身仍然是新的**
（旧的被移除）；Spool 是"实体不变、只换控制目标"。两者都能保持布局不裂，但只有后者
能保住"这一列还是那一扇窗"的身份连续性。

**（b）跨重启恢复：`WindowFingerprint` + 三证齐备否则宁缺勿滥。**

持久化身份只有四个字段（`src/layout_engine/engine/persistence/mod.rs:88-95`）：

```rust
struct WindowFingerprint {
    window_server_id: Option<u32>,
    title: Option<String>,
    width: f64,
    height: f64,
    app_id: Option<String>,
}
```

`choose_match`（`persistence/matcher.rs:24-120`）的优先级是：

1. **同 `WindowId`（进程内直配）**：`candidate.window == live` 且
   `direct_identity_compatible_with` 成立；
2. **同 `window_server_id`**：`server_identity_compatible_with`，候选按
   `(是否就是 live、是否在首选位置、是否同 Space)` 排序；
3. **回退匹配**：`app_id` 已知且相同 + 标题相同 + 尺寸差 ≤ 8——**三项必须全中**，
   否则返回 `None`（宁可让存档槽空着）。源码原句：

   > `// This deliberately prefers leaving a saved slot empty over manufacturing a convincing ghost match.`

   另有防跨应用串台的守卫：`app_compatible_with` 的注释原句 *"A non-exact fallback must
   never cross two known bundle identities. Titles such as \"Untitled\" and common default
   sizes are not globally unique across applications."*

4. 同一 `window_server_id` 的多个存档候选记为 `duplicate_identities`，由调用方
   `discard_candidates` 清掉，避免"下一个无关窗口偷走旧工作区位置"。

**（c）疑似死亡：降级为一次带修订号的完整清单刷新，而不是就地枚举。**

reactor 侧发 `Request::WindowMaybeDestroyed(wid)`（`events/space.rs:154`、`:213`），
app actor 侧**不自己枚举 AX**（`src/actor/app.rs:778-790`，源码原句）：

```rust
            Request::WindowMaybeDestroyed(wid) => {
                if wid.pid != self.pid {
                    return Ok(false);
                }
                // If we don't know this window, nothing to verify.
                if !self.windows.contains_key(&wid) {
                    return Ok(false);
                }
                // Destruction is verified by the reactor's revisioned inventory
                // coordinator. Do not enumerate AX windows independently here.
                self.send_event(Event::WindowInventoryRefreshRequested(self.pid));
                return Ok(false);
            }
```

即：**"疑似死亡"不是一个布尔判断，而是"请求一次带修订号的完整清单，由协调器在清单完整
的前提下判定"**。这与 Spool 的"AX 与窗口服务器都成功才判定缺失"是同一条原则，属于独立
来源的印证。

**对 Spool 的含义（推断）**：

- Rift 把"标题"当跨重启证据（`same_title_and_size`），我们刻意不把标题当身份——标题可变
  且多窗口可分叉。Rift 用"三项全中否则空着"把这一风险压住了，方向与我们一致，但证据
  集合比我们宽。
- Rift 的 `WindowId` 在 rekey 时会被替换、旧记录删除，说明**它没有解决"同一扇窗跨 tab
  切换保持同一身份"**，只是把布局偏好搬过去。
- 值得直接借鉴的是（c）的形状：**把"疑似死亡"变成一次有修订号的清单刷新请求**，而不是
  在事件处理里就地做存活探测。

### 2.3 非窗口 surface / 附属窗口的排除

- 启发式准入 `refresh_heuristic()`（`src/actor/reactor/utils.rs`）——**源码原句**：

  ```rust
  let manageable = !window.info.is_minimized
      && window.info.is_standard
      && window.info.is_root
      && server_id.is_none_or(|wsid| {
          !state.windows.get_window_server_info(wsid).is_some_and(|info| info.layer != 0)
              && !window_is_sticky(wsid)
              && window_level(wsid.0).is_none_or(|level| level == NSNormalWindowLevel)
      });
  ```

- WindowServer 侧新窗口的粗筛（`handle_window_server_appeared`，`events/space.rs`）：`layer != 0` 直接 *"Ignoring non-normal window"*；`MIN_MANAGEABLE_WINDOW_SIZE = 50.0`，小于该尺寸的注释为 *"Ignoring tiny window ({}x{}) - likely tooltip"*。
- `manage_override` / 规则可以放宽准入（细则见 [RF1][RF4]），`clear_rule_admission()` 清除规则准入。

### 2.4 重新发现的路径

- **窗口服务器快照**：`get_visible_windows_raw()` = `CGWindowListCopyWindowInfo(OptionOnScreenOnly | ExcludeDesktopElements, kCGNullWindowID)`，另有 SLS window-query 迭代器（`WindowIterator`）用于 parent/level/tags/constraints。
- **Space 快照协调**：`analyze_space_snapshot()`（`events/space.rs`）计算 authoritative spaces 与 `topology_window_delta`；`process_window_list` / `update_window_states` / `emit_layout_events`（`events/window_discovery.rs`）把观察到的窗口并入状态。
- **AX-only 回落**：`emit_layout_events` 中当"没有可见 WindowServer id"时，回落到应用自报的 `known_visible` AX 列表，注释说明一旦活动 Space 快照已含该应用的窗口，就**不再让 AX-only 路径复活其它窗口**（避免幽灵窗）。
- **AX 清单是异步且按 Space 过滤的**（`src/actor/app.rs` 注释：*"AX window enumeration is asynchronous and space-filtered. A response is only safe to reconcile while both this request and its topology revision..."*），因此 reactor 区分 discovery snapshot 与 authoritative snapshot。
- **应用重启/断连**：`handle_window_server_appeared` 对新 `wsid` 发 `with_window_inventory_request(pid)`；`WindowServerDestroyed(Fullscreen)` 分支会 `record_fullscreen_window` + `Request::WindowMaybeDestroyed`。

### 2.5 公开文档的原话

- `README.md`：只有功能清单（多布局、mission control、hot reload、*"Does not require disabling SIP"*、*"Works with 'Displays have separate Spaces' enabled"*），**没有任何关于窗口标识/唯一性的表述**；`manifesto.md`、`roadmap.md` 同样没有。
- 也就是说：Rift 关于身份最强的一手文字就是 2.1 的源码文档注释 *"This identifier is only valid for the lifetime of the process that owns it. It is not stable across restarts of the window manager."*

### 2.6 Rift 汇总表

| 维度 | 结论 | 一手依据 |
| --- | --- | --- |
| 标识 | `WindowId { pid, idx }`，`idx` = `CGWindowID`（`_AXUIElementGetWindow`），拿不到时用 `last_window_idx` 自增；另有 `WindowServerId(CGWindowID)` 与 `elem_to_wid` | `app.rs:126-129`、`app.rs:405-407`、`sys/window_server.rs`、`sys/axuielement.rs` |
| 稳定性防护 | 明确承认 AX id 会 rekey；`WindowServerId↔WindowId` 双向登记、`transfer_persistent_window_metadata`、stale 清理、`Request::WindowMaybeDestroyed` 存活查询；重复 id 仍为"丢弃" | `model/window_store.rs`、`events/window_discovery.rs`、`events/space.rs` |
| 排除规则 | `is_minimized/is_standard/is_root` + layer==0 + 非 sticky + normal level；`layer != 0` 与 <50px 直接忽略 | `reactor/utils.rs`、`events/space.rs` |
| 重新发现 | CGWindowList / SLS 迭代器快照 + Space 快照协调 + 异步、按 Space 过滤的 AX 清单 + AX-only 回落 | `sys/window_server.rs`、`events/window_discovery.rs`、`actor/app.rs` |

---

## 三、paper.spoon（Hammerspoon 上的 PaperWM.spoon）

### 3.1 唯一标识是什么（含 Hammerspoon 侧的产生位置）

- **产生位置（Hammerspoon 内核）**：`HSwindow` 的初始化器 `-[HSwindow initWithAXUIElementRef:]`（`Hammerspoon/HSuicore.m`）——**源码原句**：

  ```objc
  pid_t pid;
  if (AXUIElementGetPid(winRef, &pid) == kAXErrorSuccess) { _pid = pid; }
  CGWindowID winID;
  AXError err = _AXUIElementGetWindow(winRef, &winID);
  if (!err) { _winID = winID; }
  ```

  类声明（`Hammerspoon/HSuicore.h`）：`@property (nonatomic, readonly) CGWindowID winID;`，同文件末尾还有 `extern AXError _AXUIElementGetWindow(AXUIElementRef, CGWindowID* out);`。**⇒ Hammerspoon 的窗口 id 与 yabai / Rift 是同一个 `kCGWindowNumber`，取自同一个私有 API。**
- **对外型号**：`hs.window:id() -> number or nil`，文档说明 *"Gets the unique identifier of the window"*，实现 `lua_pushinteger(L, win.winID);`（`extensions/window/libwindow.m`；官方 docs 页把该条目标注为 master `libwindow.m line 576`）。
- **spoon 侧使用/比较点**：
  - `state.lua`：`index_table[window:id()]`、`ui_watchers[id] = window:newWatcher(...)`（`uiWatcherCreate` / `uiWatcherDelete` 都以 `window:id()` 为键）；
  - `windows.lua`：`x_positions[space][window:id()]`、宽度缓存、日志都用 `window:id()`；`Window.get(id)`（即 `hs.window.get`）用于从 id 反查窗口对象；
  - `events.lua`：`slide_windows()` 里逐个 `Window.get(id)`。
- **跨 Space / 跨应用**：id 只是 number，spoon 不附加 pid；所属 Space 另用 `Spaces.windowSpaces(window)` / `Spaces.activeSpaces()` 查（`space.lua` / `Events`）。

### 3.2 稳定性假设与防护

- **没有任何 id 复用防护**；窗口的加入/移除完全由 `hs.window.filter` 事件驱动（`events.lua`，**源码原句**）：

  ```lua
  Events.PaperWM.window_filter:subscribe({
      WindowFilter.windowFocused, WindowFilter.windowVisible,
      WindowFilter.windowNotVisible, WindowFilter.windowFullscreened,
      WindowFilter.windowUnfullscreened, WindowFilter.windowDestroyed,
  }, function(window, _, event) Events.windowEventHandler(window, event, Events.PaperWM) end)
  ```

- **每个窗口额外挂 AX watcher，但只订阅两个通知**（`state.lua`）：`watcher:start({ Watcher.windowMoved, Watcher.windowResized })`——**不订阅 destroyed**，销毁依赖 windowfilter 的 `windowDestroyed`。
- **新窗口的 Space 可能缺失 → 定时重试**：`windowEventHandler` 的注释说明 *"When a new window is created, We first get a windowVisible event but without a Space. Next we receive a windowFocused event for the window, but this also sometimes lacks a Space."*，于是存 `state.pending_window` 并用 `Timer.doAfter(Window.animationDuration, ...)` 重跑。
- **id → 窗口对象**依赖官方 API `hs.window.get(id)`（`Window.get(id)`），文档只承诺"按 `hs.window:id()` 的 id 或标题匹配返回第一个匹配窗口"，**无 pid/几何校验**。
- **原生 tab**：`HSwindow` 提供 `-(int)getTabCount` 与 `-(BOOL)focusTab:(int)index`（`HSuicore.h`）。paper.spoon 直接用它把 tab 窗口挡在门外（`windows.lua`）：`if add_window:tabCount() > 1 and … com.apple … ~= com.apple.Safari then hs.notify.show("PaperWM", "Windows with tabs are not supported!", ...)`，注释说明 *"It's mostly built-in Apple apps like Finder and Terminal whose tabs show up as separate windows. Third party apps like Microsoft Office use tabs that are all contained within one window and tile fine."*

### 3.3 非窗口 surface / 附属窗口的排除

- **spoon 的准入**（`config.lua`，**源码原句**）：

  ```lua
  ---filter for windows to manage
  Config.window_filter = WindowFilter.new():setOverrideFilter({
      visible = true,
      fullscreen = false,
      hasTitlebar = true,
      allowRoles = "AXStandardWindow",
  })
  ```

  `hasTitlebar = true` 与 `allowRoles = "AXStandardWindow"` 是它挡 sheet / dialog / 工具窗的主要手段；README 也把它作为用户可定制的入口（`rejectApp` / `setAppFilter` / `setScreens`）。
- **Hammerspoon 侧（paper.spoon 依赖的契约）**：
  - `hs.window.filter.allowedWindowRoles = {['AXStandardWindow']=true,['AXDialog']=true,['AXSystemDialog']=true}`，文档称 *"A table for window roles (as per `hs.window:subrole()`) that are allowed by default."*；
  - 过滤维度：*"visibility, focused and/or fullscreen status | title length or patterns | position on screen | accessibility role (standard window, dialog, etc.) | whether they're in the current Mission Control Space or not"*；
  - `ignoreAlways`（无 GUI 的 app，"root filter"）与 `ignoreInDefaultFilter`（`SKIP_APPS_TRANSIENT_WINDOWS`：Spotlight、Notification Center、1Password mini…）；
  - 官方对默认过滤器的表述：*"A default windowfilter … is provided as convenience; it excludes some known apps and windows that are transient in nature, therefore unlikely to be 'interesting' for e.g. window management."*
- **注意（已补读）**：`WindowFilter.new()`（无参）是默认 windowfilter 的副本，`setOverrideFilter` 是**前置硬门**；`isWindowAllowed` 的完整顺序是 override → 非 GUI 检查 → 该应用 filter → default filter → 放行（`window_filter.lua:241-272`）。所以 paper.spoon **既继承默认 app 排除、又叠加了自己的 override**，后者不能替代前者。
- **Hammerspoon 用"没有窗口号"排除 Finder 桌面**（`window_filter.lua:274-279`，源码原句）：

  ```lua
  local id=theWindow.id and theWindow:id()
  --this filters out non-windows, as well as AXScrollArea from Finder (i.e. the desktop)
  --which allegedly is a window, but without id
  if not id then return end
  ```

  这与 Spool 用 `wid == 0` 排除 Finder 桌面是同一个判据，属于独立来源的印证（另见本文前面几轮实测：Finder 的桌面元素确实以 `wid=0` 出现在 `AXWindows` 里）。

### 3.4 重新发现的路径

- **启动**：`init.lua` 的 `PaperWM:start()` → `self.windows.refreshWindows()`——"populate window list, index table, ui_watchers, and set initial layout"，随后 `self.events.start()` 订阅上述 6 个 windowfilter 事件。`PaperWM:stop()` 则遍历 `self.window_filter:getWindows()` 归还窗口。
- **窗口服务器枚举**：`HSwindow.orderedWindowIDs()` 用 `CGWindowListCreate(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID)` + `kCGWindowNumber`（`HSuicore.m`）；`hs.window.list(allWindows)` 还有一条"以 Dock 窗口为分界、取 Dock 之下窗口"的过滤路径（`extensions/window/libwindow.m`）。
- **Space 切换后的重查**：官方文档明确写了代价——*"Spaces-aware windowfilters might experience a (sometimes significant) delay after every Space switch, since (due to OS X limitations) they must re-query for the list of all windows in the current Space every time."*
- **屏幕变化**：`events.lua` 里 `hs.screen.watcher` 在动画结束后调用 `refreshWindows()`；Space 变化走 `hs.spaces.watcher` → `space_tracker.lua`。

### 3.5 公开文档的原话

- `hs.window:id()`：*"Gets the unique identifier of the window"* / *"A number containing the unique identifier of the window, or nil if an error occurred"*（官方 API 页）。
- `hs.window.find(hint)`：hint 可以是 *"an id number as per `hs.window:id()`"* 或标题匹配串；`hs.window.get(hint)` 同。
- `hs.window.filter.default`：*"The default windowfilter; it filters apps whose windows are transient in nature so that you're unlikely (and often…"*（官方 API 页常量描述）。
- PaperWM.spoon `README.md` 的 `## Limitations` 只讲两件事：*"MacOS does not allow a window to be moved fully off-screen."* 与 *"It's difficult to detect when a window is dragged from one space or screen to another."*——**没有关于窗口 id 稳定性/复用的任何声明**。

### 3.6 paper.spoon 汇总表

| 维度 | 结论 | 一手依据 |
| --- | --- | --- |
| 标识 | `hs.window:id()` = `HSwindow.winID` = `CGWindowID`（`_AXUIElementGetWindow`）；spoon 侧只当 number 用（`index_table[id]`、`ui_watchers[id]`） | `HSuicore.h`、`HSuicore.m`、`libwindow.m`、`state.lua`、`windows.lua` |
| 稳定性防护 | 无 id 复用防护；靠 windowfilter 的 6 个事件 + `Window.get(id)` 反查 + pending_window 重试；tab 窗口直接拒绝 | `events.lua`、`state.lua`、`windows.lua` |
| 排除规则 | spoon：`visible/fullscreen=false/hasTitlebar/allowRoles=AXStandardWindow`（override filter）；Hammerspoon：默认 windowfilter 的 transient app 排除 + `allowedWindowRoles` | `config.lua`、`window_filter.lua`、官方 docs |
| 重新发现 | `refreshWindows()`（CGWindowList OnScreenOnly + ExcludeDesktopElements→`kCGWindowNumber`）+ 屏幕/Space watcher + Space 切换后整表重查 | `init.lua`、`events.lua`、`HSuicore.m`、官方 docs |

---

## 四、横向对照与对 Spool 的直接含义

| 问题 | yabai | Rift | paper.spoon |
| --- | --- | --- | --- |
| 主键类型 | `uint32_t` = `CGWindowID` | `WindowId{pid, CGWindowID}`（缺 WS id 时 `pid + 自增序号`） | `number` = `CGWindowID` |
| 取出方式 | `_AXUIElementGetWindow`（`helpers.h:499`） | `_AXUIElementGetWindow`（`sys/window_server.rs`） | `_AXUIElementGetWindow`（`HSuicore.m`，经 `HSuicore.h` 声明） |
| 是否有第二身份 | 无（`id_ptr` 只是有效性标志） | 有：`WindowServerId` 与 `WindowId` 双向表 | 无（但可经 `hs.window:id()`/`get()` 反查） |
| id 已存在时 | 丢弃新窗口 | 丢弃（"skipping duplicate"） | 不适用（filter 事件驱动，重复即同一对象） |
| 承认 AX 身份会变 | 无文字，只有 CAS | **有**（"macOS rekeys the same WindowServer window"） | 无文字；改为拒绝 tab 窗口 |
| 存活/失效查询 | 无（只有事件驱动的销毁） | 有（`Request::WindowMaybeDestroyed` + stale 清理） | 无（`hs.window.filter` 的 windowDestroyed） |
| tab 支持 | 文档零提及 | 靠 WindowServer 映射与 native-fullscreen 记录兜 | 明确不支持（`tabCount()` + 通知） |

对 Spool 的直接含义（推断，不是上游结论）：

- **"用编号当主键 + 表查找"是三家的共同选择，但这三家也都没有解决我们担心的复用问题**——它们的做法是把风险交给"编号碰撞时丢弃新窗口"和"依赖销毁事件及时清理"。Spool 若要保持"编号不单独充当身份"，这一点上是**比三家更保守**的，不应因为三家这么做就放松。
- **Rift 是目前唯一提供了"可借鉴的结构"的实现**：把 `WindowServerId`（服务器侧身份）与 AX 侧身份分开登记、显式承认 rekey、把"疑似死亡"降级为一次存活查询而不是立刻销毁。这三条都对应我们 2026-09-16 文里未解决的那一半（tab 切换导致的 AX 窗口号变化、销毁与不可见区分）。
- **paper.spoon 的做法是"拒绝而不是跟踪"**：它承认原生 tab 窗口在自己的模型里无解，就直接不管理。Spool 若是选择"跟踪 + 跨 tab 识别同一窗口"，就不能照抄这条。
- **三家都没有为 `AXIdentifier` / `NSWindow.identifier` 留位置**：没有任何一家把它当窗口身份使用（本次调研中三家的代码与文档均未出现该属性）。

## Primary Sources

### yabai（pin `dd845723416f5fe92af49fad5ebab00369e07edd`）

- [src/window.h:87-93](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window.h#L87) — `struct window` 的 `ref` / `id` / `id_ptr` 字段
- [src/misc/helpers.h:499](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/misc/helpers.h#L499) — `ax_window_id()` = `_AXUIElementGetWindow`（紧跟其后的 `ax_window_pid()` 按内存偏移读 pid）
- [src/window.c:1093](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window.c#L1093) — `window_create()`：`window->id = window_id; window->id_ptr = &window->id;`
- [src/window.c:1044](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window.c#L1044) / [:1062](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window.c#L1062) / [:1078](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window.c#L1078) / [:1084](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window.c#L1084) / [:1136](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window.c#L1136) — `window_is_real` / `window_is_standard` / `window_level_is_standard` / `window_is_unknown` / `window_destroy`
- [src/window_manager.c:19](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window_manager.c#L19) / [:272](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window_manager.c#L272) / [:1394](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window_manager.c#L1394) / [:1399](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window_manager.c#L1399) / [:1438](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window_manager.c#L1438) / [:1546](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window_manager.c#L1546) / [:1607](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/window_manager.c#L1607) — eligibility、hash/compare 与 `window_manager_find_window`、create/remove、注册、批量枚举、inactive-space workaround
- [src/event_loop.c:16](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/event_loop.c#L16) — `update_window_notifications()` 与 Sequoia/Tahoe 注释；（同文件的）`WINDOW_CREATED` / `APPLICATION_TERMINATED` / 各 handler 的 `id_ptr` CAS
- [src/message.c](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/src/message.c) — `parse_window_selector()`：`TOKEN_TYPE_INT` → `window_manager_find_window(&g_window_manager, value.int_value)`
- [doc/yabai.asciidoc](https://github.com/asmvik/yabai/blob/dd845723416f5fe92af49fad5ebab00369e07edd/doc/yabai.asciidoc) — `WINDOW_SEL` 定义、`--window` query、scratchpad 的 "Unique identifier"（全文无 "tab"）

### Rift（pin `beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1`）

- [src/actor/app.rs:126-129](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/actor/app.rs#L126) — `pub struct WindowId { pid, idx }` 及其"不稳定"文档注释
- [src/actor/app.rs:405-407](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/actor/app.rs#L405) — `State` 的 `windows` / `elem_to_wid` / `last_window_idx`
- [src/actor/app.rs（注册路径）](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/actor/app.rs#L1582) — `idx` 取自 WindowServer id 或自增；重复即跳过
- [src/sys/window_server.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/sys/window_server.rs) — `WindowServerId(pub CGWindowID)`、`TryFrom<&AXUIElement>`（`_AXUIElementGetWindow`）、`From<WindowId>`、CGWindowList/SLS 枚举
- [src/sys/axuielement.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/sys/axuielement.rs) — `from_window_id`（`_AXUIElementCreateWithRemoteToken` + `// TODO: im not sure this works...`）、`fframe` 用 `CGSGetWindowBounds(id.idx)`
- [src/model/window_store.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/model/window_store.rs) — `WindowStore` / `WindowServerRecord` / `NativeFullscreenRecord` / `transfer_persistent_window_metadata`
- [src/actor/reactor/utils.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/actor/reactor/utils.rs) — `refresh_heuristic()`
- [src/actor/reactor/events/window_discovery.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/actor/reactor/events/window_discovery.rs) — `sync_window_server_id_mapping`、`identify_stale_windows`、`process_window_list`、`emit_layout_events`
- [src/actor/reactor/events/space.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/actor/reactor/events/space.rs) — `handle_window_server_destroyed/appeared`、`MIN_MANAGEABLE_WINDOW_SIZE`
- [src/sys/observer.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/sys/observer.rs) / [src/actor/window_notify.rs](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/src/actor/window_notify.rs) — AXObserver 包装、CGS SpaceWindowDestroyed 注释
- [README.md](https://github.com/acsandmann/rift/blob/beeac0e5c7dc5c6ae442bd55964af6c316dcd3b1/README.md) — 公开文档（无身份相关表述）

### PaperWM.spoon（pin `e86139b4dfe9a181be900c7b21a54ee10a4a5a5d`）

- [config.lua](https://github.com/mogenson/PaperWM.spoon/blob/e86139b4dfe9a181be900c7b21a54ee10a4a5a5d/config.lua) — `Config.window_filter` 的 override filter
- [state.lua](https://github.com/mogenson/PaperWM.spoon/blob/e86139b4dfe9a181be900c7b21a54ee10a4a5a5d/state.lua) — `index_table[window:id()]`、`ui_watchers[id]`、只订阅 `Watcher.windowMoved/windowResized`
- [events.lua](https://github.com/mogenson/PaperWM.spoon/blob/e86139b4dfe9a181be900c7b21a54ee10a4a5a5d/events.lua) — 6 个 windowfilter 事件订阅、`windowEventHandler` 的 pending/Space 重试
- [windows.lua](https://github.com/mogenson/PaperWM.spoon/blob/e86139b4dfe9a181be900c7b21a54ee10a4a5a5d/windows.lua) — `tabCount() > 1` 拒绝并通知；`window:id()` 用法；`Window.get(id)`
- [init.lua](https://github.com/mogenson/PaperWM.spoon/blob/e86139b4dfe9a181be900c7b21a54ee10a4a5a5d/init.lua) / [README.md](https://github.com/mogenson/PaperWM.spoon/blob/e86139b4dfe9a181be900c7b21a54ee10a4a5a5d/README.md) — `start()/stop()`、`refreshWindows()`、Limitations

### Hammerspoon（pin `23e387e2805a9890066366e0ac96c71b27f0cfd5`）

- [Hammerspoon/HSuicore.h](https://github.com/Hammerspoon/hammerspoon/blob/23e387e2805a9890066366e0ac96c71b27f0cfd5/Hammerspoon/HSuicore.h) — `HSwindow.winID : CGWindowID`、`getTabCount`、`focusTab:`、`extern AXError _AXUIElementGetWindow(...)`
- [Hammerspoon/HSuicore.m](https://github.com/Hammerspoon/hammerspoon/blob/23e387e2805a9890066366e0ac96c71b27f0cfd5/Hammerspoon/HSuicore.m) — `initWithAXUIElementRef:` 里 `_AXUIElementGetWindow` 赋 `_winID`；`orderedWindowIDs` 用 CGWindowListCreate
- [extensions/window/libwindow.m](https://github.com/Hammerspoon/hammerspoon/blob/23e387e2805a9890066366e0ac96c71b27f0cfd5/extensions/window/libwindow.m) — `hs.window:id()` 文档与实现（`win.winID`）
- [extensions/window/window_filter.lua](https://github.com/Hammerspoon/hammerspoon/blob/23e387e2805a9890066366e0ac96c71b27f0cfd5/extensions/window/window_filter.lua) — `allowedWindowRoles`、`ignoreAlways`、`ignoreInDefaultFilter`、`isWindowAllowed`
- 官方 API 文档：[hs.window](https://www.hammerspoon.org/docs/hs.window.html)、[hs.window.filter](https://www.hammerspoon.org/docs/hs.window.filter.html)
- 上游 issue：[#3036 "Questions re hs.window"](https://github.com/Hammerspoon/hammerspoon/issues/3036)（询问 `hs.window:id()` 是否保证唯一/不复用，**无回复**）、[#1469](https://github.com/Hammerspoon/hammerspoon/issues/1469)（维护者提到 `_AXUIElementGetWindow` 是 `hs.window`/`hs.application` 用到的私有函数）

## 未验证与边界

**方法与证据等级**

- 全部结论来自 pinned 快照的源码阅读与官方文档；**没有安装、运行、重启或实测任何一个工具**，因此本文不含任何运行时观测。
- 行号来源：GitHub blob 页的 symbol 元数据（0-based）+1。已交叉验证三处（`helpers.h` `ax_window_id`=L499、`window.h` `id_ptr`=L92、`window.c` `window_create`=L1093）。以下位置**未给出行号**（本次只用 raw 抓取，没有行号视图）：yabai `src/message.c`、`src/application.c`、`src/event_loop.c` 的各事件处理函数；Rift 除 `src/actor/app.rs` 外的所有文件；paper.spoon 全部 Lua 文件；Hammerspoon 的 `HSuicore.m` / `libwindow.m` / `window_filter.lua`（后者只在官方 docs 页的 "Source ... line N" 注记里出现过行号，那是 master 的注记，未在 pin 上复核）。
- 标注约定：**源码原句** = 直接引号代码/注释；**文档原句** = 官方文档或上游 README；**我们的推断** = 我基于调用链的推理，上游没有这样写。

**仍未解决 / 无法一手证实的问题**

1. **yabai 文档 `<window id>` 的实际接受形式**：**父代理补读已完成**（`src/message.c:871-884`、`:397-416`）：`parse_window_selector` 只在 `value.type == TOKEN_TYPE_INT` 时按 id 查找，而 `token_to_value` 把正十进制整数判为 `TOKEN_TYPE_INT`、把 `0x...` 判为 `TOKEN_TYPE_U32` ⇒ **只有十进制形式会走"按窗口号查找"，十六进制不走这条分支**；负数也不接受（`token_is_positive_integer` 先判）。
2. **yabai 在 inactive space 上"自造 AXUIElementRef"的具体私有 API**：**父代理补读 + 本机实测均已完成**（1.4b 源码、1.4c 实测）：token 布局与 Spool 逐字节相同、上界同为 `0x7fff`；trick 在 macOS 26.6.2 上仍有效，并成功找回 `AXWindows` 不公开的 Chrome 窗口；同时观察到一次"同一进程、同一目标、先全不命中、随后全部命中"的瞬态，以及 `_AXUIElementGetWindow` 的多对一语义。仍未验证的是：上游注释引用的原始出处（`decodism` / `alt-tab-macos` #1324）、瞬态的机制、以及重建出的元素能否可靠写入几何。
3. **yabai 是否真的不处理原生 tab**：**父代理补读已完成**。取 pin `dd84572` 的完整源码包（85 个文件），对 `src/` 全目录搜 `AXTabGroup` / `TabGroup` / `kAXTabs` / `tab`（忽略大小写），**唯一命中是注释里出现的 URL `alt-tab-macos`**（`window_manager.c:1665`）。⇒ yabai 的源码里没有任何原生 tab 处理；文档面之前已确认全文无 "tab"。仍未做的是查上游 issue/CHANGELOG（不是源码问题）。
4. **Rift `transfer_persistent_window_metadata` 的调用者**：**父代理补读已完成**，见 2.2b（a）：生产调用点是 `events/window_discovery.rs:119`，触发条件为"同一 `CGWindowID` 被新的 `WindowId` 认领"；`window_store.rs` 里另外三处是单元测试。
5. **Rift `Request::WindowMaybeDestroyed` 的应答路径**：**父代理补读已完成**，见 2.2b（c）：app actor 不自己枚举 AX，而是发 `WindowInventoryRefreshRequested`，由协调器按完整清单判定。
6. **Hammerspoon `hs.window:id()` 的复用承诺**：issue #3036 正是问这个（*"Is `hs.window:id()` guaranteed to be unique across the lifetime of a Hammerspoon run? I.e. is it guaranteed that IDs are not re-used?"* 以及"窗口关闭后如何安全检测"），但该 issue **没有任何评论**（GitHub comments API 返回 `[]`）⇒ **一手来源里没有官方回答**。另外 `hs.window:id()` 的文档只说 "unique identifier"，没有寿命/复用措辞。
7. **`hs.window:tabCount()` 的实现**：`HSuicore.h` 只有声明；`getTabCount` 具体用什么（AXTabGroup 还是私有属性）未读 ⇒ 无法判断它在 tab 切换时的行为是否比 yabai/Rift 更可靠。**（父代理抽查已补：走 `kAXTabsAttribute`，见文末「本仓核实记录」第 2 条）**
8. **paper.spoon 的 filter 继承关系**：**父代理补读已完成**（`extensions/window/window_filter.lua:241-272`，pin `23e387e`）。`isWindowAllowed` 的顺序是：**override filter → 非 GUI 应用检查 → 该应用自己的 filter → default filter → 都没有则放行**。override 只起"事前否决/放行"作用（否决即拒，通过则继续），default filter 仍然会在其后生效 ⇒ 结论修正为"**override 是前置硬门，Hammerspoon 的默认排除依然叠加在其后**"，不是二选一。
9. **paper.spoon 的其余模块**（`floating.lua`、`mission_control.lua`、`space.lua`、`tiling.lua`）未读，可能含有额外的窗口身份处理（例如 floating 列表的键）。**父代理已补**：取 pin `e86139b` 的完整源码包，全仓搜 `window:id()` / `index_table` / `ui_watchers` / `Window.get(`，除 `windows.lua`、`state.lua` 外**只命中测试夹具**（`spec/*_spec.lua`）⇒ 窗口身份处理集中在 `state.lua` 与 `windows.lua`，其余模块没有第二种键。
10. **`hs.window.filter` 的 Space 语义**：官方文档说 currentSpace 相关的过滤"每次 Space 切换都要重查全部窗口、可能明显延迟"——这是文档陈述，我没有实测；且这与我 2026-09-16 文中"原生 tab 切换会更换公开的 AX 窗口元素"没有直接对照（Hammerspoon 侧未验证 tab 切换后 `hs.window:id()` 是否变化）。

---

## 本仓核实记录（父代理抽查，2026-09-18）

本文由后台研究代理产出（**没有在本机安装、运行或实测任何被调研工具**）。落盘前抽查了四条最关键的论断，按 pinned commit 的 `raw.githubusercontent.com` 源文逐字比对：

| # | 论断 | 抽查结果 |
| --- | --- | --- |
| 1 | yabai `struct window` 的 `ref` / `id` / `id_ptr` 字段 | ✅ 逐字一致（`src/window.h`，pin `dd84572`） |
| 2 | yabai `ax_window_id()` 走 `_AXUIElementGetWindow`，且 `ax_window_pid()` 按内存偏移读 pid | ✅ 逐字一致（`src/misc/helpers.h`，pin `dd84572`） |
| 3 | Rift `WindowId{pid, idx}` 及其 "not stable across restarts" 文档注释 | ✅ 逐字一致（`src/actor/app.rs`，pin `beeac0e`） |
| 4 | paper.spoon 用 `tabCount() > 1` 拒绝带 tab 的窗口并弹通知 | ✅ 逐字一致，且原文比研究者摘到的更完整（见下） |

两处补充（原文列为"未验证"，本次抽查已补上）：

- **`hs.window:tabCount()` 的实现已确认**（原文"未验证"第 7 条）：`Hammerspoon/HSuicore.m` 的 `-(int)getTabCount` 先 `get_window_tabs(self.elementRef)` 取元素，再用 `AXUIElementGetAttributeValueCount(tabs, kAXTabsAttribute, &count)` 计数——走的是 **`kAXTabsAttribute`**，不是私有属性。
- **paper.spoon 的 tab 判定注释比原文引用的更有信息量**，直接引用（`windows.lua`，pin `e86139b`）：

  ```lua
  -- A window with no tabs will have a tabCount of 0 or 1
  -- A new tab for a window will have tabCount equal to the total number of tabs
  -- All existing tabs in a window will have their tabCount reset to 0
  -- We can't query whether an exiting hs.window is a tab or not after creation
  ```

  它同时给出了通知文案与上游 issue：`hs.notify.show("PaperWM", "Windows with tabs are not supported!", "See https://github.com/mogenson/PaperWM.spoon/issues/39")`。

  这一条对我们的意义：**paper.spoon 从另一侧独立观测到了同一现象**（原生 tab 会被系统当作独立 `hs.window` 报出来），并且明确写下"窗口创建之后无法再判断一个已存在的 `hs.window` 是不是某个 tab 的成员"。也就是说，三家当中唯一正面处理 tab 的实现，其处理方式是**拒绝**，而不是识别"同一个窗口换了 tab"。

抽查方法：用 `fetch_content` 直取对应 pin 的原文，逐字比对，不经过渲染页或二手来源。未抽查的论断仍按原文的证据等级表述（源码原句 / 文档原句 / 推断）。
