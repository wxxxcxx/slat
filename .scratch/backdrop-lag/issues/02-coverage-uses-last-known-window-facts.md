# 02: 覆盖判断使用每窗最近事实缓存

**需要构建：** backdrop 的“整屏覆盖要不要画边框”判断读取后台维护的每窗最近一次 live-window 事实；快照被 invalidate 后仍可用。没有事实时保持气泡可见；后一次成功事实覆盖前一次。

Status: resolved

**Blocked by:** 01

**Requires:** none

- [x] 从未有事实的窗口：判定为未知，backdrop 保持可见。
- [x] 已记录整屏事实、随后 snapshot invalidate：仍按已知整屏事实隐藏。
- [x] 已记录非整屏事实、随后 snapshot invalidate：仍保持可见。
- [x] 同一窗口的新事实发布后，覆盖判断使用最新事实而不是旧事实。
- [x] deterministic 单测通过。
- [ ] 真机整屏/覆盖视觉观感：待人工验收。

## Answer

`WindowSnapshotCacheState` 新增 `recent_window_facts`，每次成功 publish 记录每窗最近一次 `frame` 与 `is_full_screen` 事实；snapshot invalidate 只清当前快照，不清这些事实，后一次 publish 覆盖前一次。`spool_domain::WindowFact` 与 `WindowReading::latest_window_fact` 暴露该读模型，`SystemDesktop::latest_window_fact` 转成平台事实。

焦点 backdrop 的覆盖判断改为三态 `Unknown / NotCovered / Covered`：未知或未覆盖都保持气泡可见，只有已知整屏或已知覆盖 frame 才隐藏。新增 daemon 测试 `focus_command_hides_for_a_known_full_screen_fact`、`focus_command_hides_for_a_known_screen_covering_frame` 与 `focus_command_uses_the_latest_remembered_coverage_fact`；`window_snapshot` 覆盖 `recent_window_fact_survives_snapshot_invalidation`、`recent_window_fact_uses_the_latest_published_generation` 与 `recent_window_fact_is_unknown_before_any_snapshot`。真机整屏/覆盖视觉未执行，保持 `待人工验收`。
