# S3 Scope Note: Restore

S3 moves only the pure restore layer into `slat-core`: the restore geometry
(`centered`, `is_offscreen`, `frame_is_visible`, `reanchored_park_frame`),
constants and result/group types (`RESCUE_SIZE`, `RESTORE_*`, `RescueOutcome`,
`RescueSummary`, `RestoreGroup`, `group_windows_by_pid`). Those are pure
geometry, values, and grouping with no ports, threads, clocks, or IO, so they
satisfy the core zero-IO invariant.

The restore services that depend on diagnostics/window-read/window-write
ports and threads or waits (`RestoreService`, `ParallelRestoreService`, and
the IO orchestration under `restore/core`) stay in `slat-platform-api` for S3.
Moving them into `slat-core` would violate the zero-IO invariant; their
relocation belongs to S4+ / the platform-encapsulation phase. This split is
intentional S3 scope, not an omission.
