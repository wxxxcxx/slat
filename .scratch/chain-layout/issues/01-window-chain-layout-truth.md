# 01: Window Chain 成为布局真值并持久化 Slot Profile

Status: ready-for-agent

Blocked by: none

Requires: macos-27, accessibility, screen-recording

**需要构建：** 用户看到的多窗口平铺由 Window Chain + Slot Profile 唯一决定。每个 Known Space 独立保存有序窗口链与槽位比例，Spine Tree 只作为每趟布局临时计算结构；新窗口插到焦点窗口之后，焦点跟随，默认按 `1/φ` 分布，并且 profile 在 daemon 重启后恢复而窗口顺序不恢复。

- [ ] 每个 Known Space 的平铺真值是有序 Window Chain 加 Slot Profile；不存在另一份可编辑 Container Tree 状态或长期双写路径。
- [ ] Spine Tree 每个布局趟次从链与 profile 临时重建，第 i 个窗口位于第 i 层，按深度交替使用 Horizontal/Vertical split。
- [ ] 第 k 层主轴比例取 profile[k]，默认 `1/φ ≈ 0.618`；Spine Tree 的 ratio 由 `profile[k] / (1 - profile[k])` 派生，profile 不绑定窗口身份。
- [ ] 单窗口铺满可用区域；2、3、5 个窗口的目标 frame 和交替方向有确定性测试。
- [ ] 新窗口插到当前焦点窗口之后，并立即获得焦点；没有平铺焦点时按链初始化规则落位。
- [ ] 同一轮多个新窗口先按 First Seen Sequence 排序，序号相同则保持桌面快照顺序。
- [ ] profile 按 Known Space 隔离，新增槽位缺省补 `1/φ`，关闭窗口不删除槽位比例。
- [ ] 只有符合 AXSubrole、resizable、标题栏与非 sheet/modal 白名单的窗口进入 Window Chain。
- [ ] Profile Store 只持久化 `SpaceId -> Slot Profile`，不持久化 WindowID、链顺序、焦点、浮动层或 Layout Memory。
- [ ] Profile Store 使用原子写入；文件缺失、不可读或内容非法时使用默认 profile、产生诊断，并保证 daemon 仍可启动。
- [ ] daemon 重启后同一 Known Space 的 profile 恢复，桌面重新发现的窗口按新会话顺序建立链，不恢复旧窗口顺序。
- [ ] EngineHost + scripted desktop 的端到端测试证明新窗口落位、同轮排序、焦点跟随、多 Space profile 隔离与重启恢复；纯几何测试证明 Spine Tree 与目标 frame。
- [ ] 旧的可编辑树真值和相关测试在本次切片内被替换或删除，覆盖账本记录了可执行替代 evidence。
