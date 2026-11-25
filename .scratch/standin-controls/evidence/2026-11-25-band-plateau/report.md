# Band plateau α=1.0 真机复验（2026-11-25）

> 验证对象：`e983c08d fix: make the band veil fully opaque over the control cluster`
> 验证方式：真机截图 + 像素测量；同一 fixture 上用 `970aaf76`（0.85 平台期）构建旧 daemon 做同方法 A/B。
> 未改产品代码；未启动 SpoolApp。

## 1. 环境与 fixture

| 项 | 值 |
| --- | --- |
| 机器 / 系统 | Apple M4，macOS 27 |
| 显示器 | Mi Monitor 3840×2160，UI 1920×1080 @2x，单外接屏 |
| daemon | `.build/product/spool run` @ `e983c08d`（复验后保持运行） |
| 对比 daemon | `/tmp/spool-085-target/debug/spool`（`git archive 970aaf76` 构建；临时目录已清理） |
| 替身 | Telegram / FlClash / Activity Monitor，engine 重启后恢复同一 layout（同一容器尺寸、同一 `standin=true`） |

替身几何（点）：

| App | stand-in rect | 真实窗尺寸 | k = standin/窗口 |
| --- | --- | --- | --- |
| Telegram | 641.79×318.39 @ (862.14, 749.61) | 1177.18×584 | 0.5452 |
| FlClash | 392.06×186.24 @ (1515.94, 749.61) | 842.08×400 | 0.4656 |
| Activity Monitor | 392.06×120.16 @ (1515.94, 947.84) | 1252.96×384 | 0.3129 |

三个替身都保留了烘进截图的真实红绿灯：Telegram 聚焦 → 彩色灯；FlClash / Activity 未聚焦 → 灰灯。

## 2. 测量方法

- **idle**：指针移到 (60, 400)（远离三个替身），等待 ≥2.0 s（≥4 个 500 ms snapshot refresh），再 `screencapture -x -o -l <standin window id>` 抓 2x 原图。
- **灯位**：窗口原生灯心 `(16,16) (39,16) (62,16)` pt（直径 14 pt、中心间距 23 pt，research §5.1）。截图被拉伸到替身 bounds，灯心按 `k = standin 宽 / 真实窗宽` 缩放。
  - 标准窗口（Telegram、Activity）的 ScreenCaptureKit 图含约 9.75 pt 阴影边，灯心实际在 snapshot `(25.75, 25.74)` pt；
  - FlClash 无阴影边，灯心在 `(16, 16)` pt。位置用 0.85 截图校准（取残留最大的一组）。
- **ΔL**：`L = 0.2126R + 0.7152G + 0.0722B`（sRGB 8-bit）。背景 = 平台区内除灯盘外的中位数；灯盘 = 半径 0.9×7k 内的均值 / 峰值；`chroma` = 灯心均色到同亮度灰的距离（用于识别彩色残影）。
- **0.85 A/B**：`git archive 970aaf76` 解到 `/tmp/spool-085`，`cargo build --bin spool`，`spool quit` 当前 daemon 后启动旧 binary；同一 layout、同一截图/采样代码、同一指针位置；测完切回 `e983c08d`。

## 3. 结果 1 — idle 遮挡（主项）**PASS**

同方法 A/B，ΔL 均值 / 峰值：

| App / 灯 | 0.85 平台期（`970aaf76`，本次实测） | 上一轮 0.85 基线（任务给定） | **1.0 平台期（本次）** |
| --- | --- | --- | --- |
| Telegram close | +11.9 / +15.8（chroma 15.8） | +9.0~+14.2 / +16~+26（整体） | **0.000 / 0.000** |
| Telegram minimize | +21.2 / +26.2（chroma 21.0） | 同上 | **0.000 / 0.000** |
| Telegram fullscreen | +16.4 / +19.9（chroma 19.1） | 同上 | **0.000 / 0.000** |
| FlClash close | +4.21 / +6.72 | +4.3~+5.4 / +7~+11 | **0.000 / 0.000** |
| FlClash minimize | +4.24 / +7.00 | 同上 | **0.000 / 0.000** |
| FlClash fullscreen | +5.62 / +10.93 | 同上 | **0.000 / 0.000** |
| Activity close | +3.82 / +6.00 | +4.6~+6.2 / +6~+11 | **0.000 / 0.000** |
| Activity minimize | +4.67 / +10.00 | 同上 | **0.000 / 0.000** |
| Activity fullscreen | +3.50 / +6.00 | 同上 | **0.000 / 0.000** |

1.0 时三个替身的平台区背景逐像素等于 `rgb(28,28,30)`（`#1C1C1E`），中位绝对偏差 **0.000**；灯盘均色、峰值、p99 全部与背景相同（`delta_* = 0.000`）。灯盘 `chroma = 1.867` 是 veil 自身的微弱蓝色分量，与背景完全相同。

→ **灰灯与彩灯都完全不可见，ΔL 与 plateau 背景噪声同量级（噪声本身就是 0）。**

判定依据文件：`A-085-*.json`（0.85）、`B-100-*.json`（1.0）。

## 4. 结果 2 — 视觉观感

- 1×：`final-idle-telegram-1x.png`（260×100 px 原生 2x 裁切，对应 130×50 pt，即屏幕实际像素），全窗参考 `final-idle-telegram.png`。
- 4×：`final-idle-telegram-4x.png`（idle）、`final-hover-telegram-4x.png`（hover 控件）。
- 0.85 对照 4×：`alpha085-tg-band-4x.png` —— 能清楚看到红/黄/绿三颗糊掉的彩灯；1.0 同位置完全平色。
- 其它两个 app：`final-idle-flclash-4x.png`、`final-idle-activity-4x.png`。

观感结论：**可接受**。平台区现在是一块平色深灰（#1C1C1E），从平台边界经 12% 宽的 smoothstep 接回原 fade；在 4× 下看不到台阶或硬边，fade 侧与旧曲线衔接自然。Telegram / FlClash 的深色侧栏上平台区几乎不显眼；Activity Monitor 的工具栏略浅，平台区能看出是一块“略深的软矩形”，但没有整块实色板的感觉，也没有边线。注意：α=1.0 是规格本身，换成浅色大背景时平台区会呈现为一块不透明深色块，这属于设计取舍，本次 fixture 未覆盖浅色 app。

## 5. 结果 3 — 回归

| 项 | 结果 | 证据 |
| --- | --- | --- |
| hover 淡入 < 200 ms | **PASS**：指针进入后 0–94 ms 内抓到的首帧为 85.5% 不透明度（`rgb(222,85,78)`），94–200 ms 帧已 100%（`rgb(255,94,87)`）；规格 0.12 s | `fade2-00.png`、`fade2-01.png`、`hover-fade-timing.txt` |
| hover 控件位置无偏移 | **PASS**：红 `(15.75,16.38)`、黄 `(38.75,16.42)`、绿 `(61.77,16.36)` pt，期望 `(16,16)/(39,16)/(62,16)`，偏差 ≤0.42 pt；直径 14.0 pt | `green-hover.png`、`blobs` 输出（报告内） |
| 三色控件可点 / 按下态 | **PASS**：红/黄/绿 hover 均出现 glyph；按下时颜色乘 0.85（红 R 198→170、黄 R 148→125、绿 G 173→149）；移出后取消，窗口与树不变 | `a-red-1.png`、`red-pressed.png`、`yellow-hover.png`、`yellow-pressed.png`、`green-hover.png`、`green-pressed.png`、`green-hover-band-4x.png` |
| 未误关窗口 | **PASS**：红/黄/绿按下后移出取消；Telegram real window #74 仍在 (1919,1014)，layout tree 不变 | `spool tree` / WindowServer 列表 |
| 小尺寸 band 平台不缩水 | **PASS**：`layout profile set 2 0.05` → 替身 40.89×318.39，band 被裁到 41×44；顶部 27 pt 内（y=5/20/26 pt，x=10/20/30/35 pt）全部 `rgb(28,28,30)`（若平台按 73/120 缩放，25 pt 后就会开始变亮）；y 方向剖面在 ≈28 pt 才开始 fade。整块宽度均不透明 = 73 pt 平台被裁切而非缩放 | `small-band-telegram.png`、`C-small-band-telegram.json`（该 JSON 的 close 灯位落在窗口 10 pt 圆角外，非平台泄漏） |
| 移动窗口后 band 跟随 | **PASS**：`swap right` 后 Telegram 替身变为 392.06×186.24 @ (1515.94, 749.61)；band 仍在其新左上角，平台区 ΔL 全 0；`swap left` 已还原原树 | `moved-telegram.png`、`D-moved-telegram.json` |
| 平台边界无台阶 | **PASS**：y=13.5 pt 水平线，平台区 28.1 恒定到 x≈73 pt，之后平滑上升；相邻像素最大跳变 1.29（来自模糊截图纹理，不是 veil 台阶） | `boundary-horizontal.txt` |

## 6. 结论（一句话）

**idle 时灰灯与彩灯都完全看不见（ΔL 精确为 0.000，与平台背景同色），视觉上平台区是一块无台阶的平色深灰、衔接自然、可接受；三项回归全部 PASS。**

## 7. 备注 / 限制

- 历史 0.85 基线与本次同方法实测总体吻合：FlClash 均值/峰值基本落在给定区间；Activity 峰值吻合，均值略低于给定下限（+3.5~+4.7 vs +4.6~+6.2）。Telegram minimize 的同方法均值为 +21.2，高于历史区间上限 +14.2，属于采样半径/截图帧差异；不影响 1.0 的结论（精确 0）。
- **采样陷阱**：标准窗口的 SCK 截图带约 9.75 pt 阴影边，FlClash 没有。若三个 app 都用 16 pt 灯位采样，FlClash 在 0.85 下也会读到 ~0，从而误判“没有残影”。本次按 app 分别校准灯位。
- 本任务只做真机验证、不改代码；运行了 `swift test --package-path .`（15 tests，PASS）。未运行 `cargo test --workspace` / `scripts/test-*` / 真机 regression suite，因为无代码改动且不属于本次验收项。
- 复验后已还原：layout ratios 与树、窗口尺寸、焦点（Telegram）、指针移回 (60,400)；WeChat 与 Orca 未触碰；daemon 保持 `e983c08d` 运行。
