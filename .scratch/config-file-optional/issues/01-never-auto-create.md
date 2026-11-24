# 01 — load_startup 不在缺失时创建配置文件

Status: resolved
Blocked by: none
Requires: none

Type: task

## 目标

配置路径不存在时直接使用内置默认，绝不写盘；只有 `spool config reset` 写默认文件。

## 修复

- `load_startup`：删除 `write_bundled_default` 分支，缺失时打印一条信息级提示并返回
  `parse_bundled_or_default(Some(bundled_default()))`。
- 删除不再使用的 `write_bundled_default` 辅助函数（`reset` 走 `atomic_write`）。
- README 配置一节写明文件可选、缺失时用内置默认、不会被自动创建。
- `files.rs` 测试：缺失文件不产生文件或父目录；已有文件不被重写；非法文件整份回退；
  reset 仍写出默认文件。

## 测试

```shell
cargo test -p spool-config
cargo test -p spool --test config_cli
```

## Answer

已实现。`load_startup` 缺失文件时只打一条 stderr 提示并返回 bundled default，不再创建
文件或父目录；`spool config reset` 的写文件路径保持不变。`cargo test -p spool-config`
29 passed，`cargo test -p spool --test config_cli` 3 passed。
