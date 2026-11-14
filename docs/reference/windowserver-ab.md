# WindowServer 私有读 A/B 验收

这是维护者流程，不改变用户配置。

## 强制公开路径

```sh
SPOOL_WINDOWSERVER_PRIVATE_READS=off spool run
```

默认或 `auto` 使用新的 WindowServer frame 快路径。`off` 是控制组：跳过新的 frame/readback 与 window→display 快路径，继续使用原来的 AX/CG frame fallback。Space membership、display topology 与尺寸约束读取在两组中保持同一套既有实现，避免控制组本身因 Space 信息缺失而失真。

## 指标导出

```sh
SPOOL_WINDOWSERVER_METRICS_PATH=/tmp/spool-auto.json spool run
# quit
SPOOL_WINDOWSERVER_PRIVATE_READS=off \
SPOOL_WINDOWSERVER_METRICS_PATH=/tmp/spool-public.json spool run
# quit
```

同一构建、同一工作负载分别运行两条命令。JSON 包含：

- AX position/size 读取次数
- WindowServer snapshot 次数
- private hit/fallback 数与比例
- `place` readback p50/p95
- desktop batch read p50/p95
- layout pass p50/p95、target/write/skip 数
- 进程 CPU user/system 时间与最大 RSS
- 当前 A/B mode

空闲唤醒次数目前没有稳定、无额外权限的采集方式，因此不写入自动指标。

## 只读 read benchmark

```sh
swift run spool-windowserver-lab \
  --benchmark-reads <CGWindowID,CGWindowID,...> \
  --iterations 50
```

该命令不移动、不缩放窗口；它只对同一组窗口比较 auto 与 forced-public 批量读取。

## macOS 27.0.1 / build 26A434 记录

测试对象：Chrome 157.0.8103.51 与 TextEdit 1.21，共 2 个普通窗口。连续两次、每次 50 轮：

| run | mode | AX pos/size reads | WS snapshots | batch p50 / p95 |
| --- | --- | --- | --- | --- |
| 1 | auto | 0 / 0 | 50 | 11.10 / 16.36 ms |
| 1 | forced public | 100 / 100 | 0 | 9.78 / 14.81 ms |
| 2 | auto | 0 / 0 | 50 | 8.50 / 12.36 ms |
| 2 | forced public | 100 / 100 | 0 | 10.38 / 13.04 ms |

结论：

- **可重复改善：** 自动路径稳定消除了 100 次 position + 100 次 size 的 AX frame readback。
- **延迟尚无稳定胜出：** 两次 p50 方向相反，不能声称 batch wall-clock 一定更快。
- macOS 14 未验证。
- Electron、异步 resize、固定尺寸窗口、多显示器、非当前 Space、最小化/隐藏窗口仍需在具备这些对象的机器上补测。
- 本轮只做只读 benchmark，没有执行真实布局，因此不能把“无新增动画/闪烁”写成已观察事实。
