# Finder selected-close failure — concrete trace

Date 2026-09-20. Workdir `/Users/W/.orca/workspaces/spool/cowfish`. Runtime NOT
edited. Fixture PID **87963** (stock Finder, bundle `com.apple.finder`), fixture
window **75371**; all ids below are Finder's.

## Where this log came from (important)

The daemon's stdout/stderr are **not** in a file and **not** in Orca's terminal
inventory. PID 72386 was started through the harness **process manager**, which
allocates a PTY:

```
$ lsof -p 72386 -a -d 0,1,2
0u CHR /dev/ttys007
1u CHR /dev/ttys007
2u CHR /dev/ttys007
$ ps -t ttys007 -o pid,command
72386 /Users/W/.orca/workspaces/spool/cowfish/target/debug/spool service run
```

`/dev/ttys007` is a private PTY owned by the daemon; its output was **read
through the harness log API** (`hub logs`, process name `spool-verify`), e.g.

```
hub op=logs name=spool-verify grep='23:46:34\.0[3-8]' lines=40
```

Terminal3 in the Orca UI is a different, unrelated PTY — that is why the daemon
log was not there. To reproduce offline, start the daemon with a redirect:

```
./target/debug/spool service run > /tmp/spool-acc2/daemon.log 2>&1
```

Timestamps are **UTC** (`23:46:34.047Z`); local wall clock is UTC+8
(`07:46:34.047`).

## The failing close, exact slice

Raw, unfiltered, in order. `Cmd+W` (close selected tab) action window was
`07:46:33.716`–`07:46:34.058` local = `23:46:33.716Z`–`23:46:34.058Z`.

```
23:46:32.062083Z DEBUG notify_handler: spool::platform::notify: src/platform/notify.rs:414: SpaceWindowCreated space = 1, window_id = 75505
23:46:32.062121Z DEBUG notify_handler: spool::platform::notify: src/platform/notify.rs:385: SpaceWindowDestroyed space = 1, window_id = 75499
23:46:32.076453Z DEBUG replace_target: spool::ecs::handover: src/ecs/handover.rs:320: rebound native target from Space handover without editing layout source=270v1 target=75505
          ^ previous switch (SUCCEEDED): pair left=75499 joined=75505, entity 270v1 kept, target 75505

23:46:33.939403Z DEBUG spool::focus_diagnostics: src/ecs/focus.rs:293: focus_observation signal=Resolve { pid: Some(87963), candidate: None } result=Started(596) before=FocusSnapshot { generation: 595, observed: Tracked { entity: 270v1, window_id: 75505 } ... }
23:46:34.041948Z DEBUG window_focused_trigger: ... focus_observation signal=Candidate { generation: Some(596), pid: Some(87963), window_id: 75499 } result=Accepted(596) before=... observed: Tracked { entity: 270v1, window_id: 75505 }...

23:46:34.047329Z DEBUG spool::ecs::reconcile: src/ecs/reconcile.rs:1475: AX and WindowServer inventories confirmed missing window window_id=75505 pid=87963
23:46:34.047395Z DEBUG spool::manager::app: src/manager/app.rs:801: removing AXUIElementDestroyed AXUIWrapper 0xad71a7930
23:46:34.047426Z DEBUG spool::manager::app: src/manager/app.rs:805: error removing AXUIElementDestroyed AXUIWrapper 0xad71a7930: -25202
          ^ THE SOURCE IS RETIRED HERE. entity 270v1 (window 75505) is destroyed.
            This is 27.7 ms BEFORE the handover event below is consumed.

23:46:34.071742Z DEBUG notify_handler: spool::platform::notify: src/platform/notify.rs:414: SpaceWindowCreated space = 1, window_id = 75499
23:46:34.071780Z DEBUG notify_handler: spool::platform::notify: src/platform/notify.rs:385: SpaceWindowDestroyed space = 1, window_id = 75505
          ^ the pair IS delivered: left=75505 joined=75499, space_id=1.
            Pairing itself is intact.

23:46:34.074987Z  WARN spool::ecs::handover: src/ecs/handover.rs:376: handover source is not tracked; refusing to infer continuity left=75505 joined=75499 space_id=1
          ^ source entity already gone -> endpoint(world, 75505) == None -> refuse.
            validate() is never reached.

23:46:34.075665Z DEBUG spawn_window_trigger: spool::manager::windows: src/manager/windows.rs:660: window admission window_id=75499 decision=Track
23:46:34.076336Z DEBUG spawn_window_trigger: spool::ecs::triggers: src/ecs/triggers.rs:1531: created 75499 title: W role: AXWindow subrole: AXStandardWindow element: 0xacf2aa940
23:46:34.076363Z DEBUG spawn_window_trigger:ax_observer_registration: spool::manager::app: src/manager/app.rs:766: adding AXUIElementDestroyed ... which=Window(75499, 1735443578)
23:46:34.076676Z DEBUG window_destroyed_trigger: spool::ecs::triggers: src/ecs/triggers.rs:1290: Duplicate event: window 75505 already destroyed.
23:46:34.135132Z DEBUG spool::ecs::triggers: src/ecs/triggers.rs:1780: Applying window defaults for '75499'
23:46:34.143021Z DEBUG apply_window_positions: spool::ecs::triggers: src/ecs/triggers.rs:2017: New window 263v1 adding at [Single(198v0), Single(228v0), Single(229v0), Single(335v1), Single(199v0), Single(202v0), Single(203v0), Single(204v0)]
23:46:34.143059Z DEBUG apply_window_positions: spool::ecs::triggers: src/ecs/triggers.rs:2020: New window inserted at 4
          ^ 75499 admitted as a NEW window (entity 263v1) and a NEW column was
            allocated (branch "New window inserted") -> column id 15 -> 16.
23:46:34.143106Z DEBUG apply_window_positions: spool::ecs::triggers: src/ecs/triggers.rs:2049: Synthesizing WindowFocused for newly spawned window 263v1
```

## Identity summary

| Role | WindowServer id | incarnation | entity |
| --- | --- | --- | --- |
| source (retired at 34.047) | **75505** | 1752218410 | **270v1** |
| successor / joined | **75499** | 1735443578 | new **263v1** |
| Space for the pair | 1 | — | — |

`SpaceHandover { left: 75505, joined: 75499, space_id: 1 }` — emitted, delivered,
paired; refused only because `left` no longer resolves to a live entity.

Same pair, opposite direction, 2 s earlier, **succeeds** (`source=270v1
target=75505`) because no retire had happened yet at `23:46:32.076`.

## Conclusion for the fix

`destruction-before-edge`, not missing pairing and not validation rejection:

1. `audit_application_windows` ([reconcile.rs:1475](../../../../src/ecs/reconcile.rs#L1475),
   arm `(false, false) if inventory.complete`) → `retire_tracked_window(270v1)`
   at `34.047329`.
2. `SpaceHandover` halves arrive at `34.071742` / `34.071780`.
3. `handover.rs:376` guard `endpoint(world, left)` fails → refuse → successor
   admitted fresh at `triggers.rs:1531`, new column at `triggers.rs:2020`.

Relevant entity/incarnation state to preserve across the 27.7 ms gap is exactly
`(270v1, window 75505, incarnation 1752218410, space 1)`.

## Reproduce

```
spool window focus 75499
python3 /tmp/spool-native-tab-verify2/finder_repro.py 87963 /tmp/spool-acc2/frepro.jsonl
# Cmd+T -> Ctrl+Shift+Tab -> Ctrl+Tab -> Cmd+W   (Cmd+1/2 are inert in Finder)
# observed column id: 15 -> 16, ordinal 5 and width 928.0 preserved
```

Evidence: `/tmp/spool-acc2/frepro.{jsonl,sampler.jsonl,actions.jsonl}`,
`/tmp/spool-acc2/f3.jsonl` (original replay, col 13→14→15). Fixture 75371 still
present, left running.
