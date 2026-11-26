# 替身控件原型（一次性研究代码）

本目录不是产品代码，只用于回答 `.scratch/standin-controls/research.md` 里的两个平台问题：

1. 对**已 park 到屏幕外**的标准窗口，`kAXPressAction` 是否仍能驱动红绿灯按钮？
2. `NSVisualEffectView(.withinWindow)` + `maskImage`、以及截图自身的模糊副本 + 渐变遮罩，能否把截图里原有的红绿灯遮掉？

## 文件

| 文件 | 用途 |
| --- | --- |
| `standin_controls_probe.swift` | AppKit 原型：标准窗口 + 假截图 + 两种 band + AX 动作序列 |
| `run_visual.sh` | 启动 `--visual` 模式，轮询窗口号，用 `screencapture -l` 抓 window-server 合成结果 |
| `window.png` | 最后一次 visual 运行的截图（2x） |
| `visual-final.log` | visual 运行的 AX 事实与窗口号 |
| `ax.log` | `--ax` 运行的完整日志（park → minimize → fullscreen → exit → close） |

## 运行

```shell
# 截图（窗口显示约 8s，脚本自动抓图并退出）
./scripts/desktop-test-lock bash .scratch/standin-controls/prototype/run_visual.sh

# AX 动作（窗口会 park、最小化、全屏、退出、关闭）
./scripts/desktop-test-lock swift .scratch/standin-controls/prototype/standin_controls_probe.swift --ax
```

所有会动桌面的运行都必须经过 `./scripts/desktop-test-lock`。

## 原型里两块 band 的含义

- **左（Band A）**：`NSVisualEffectView(.withinWindow, .underWindowBackground)` + 2D alpha `maskImage` + 黑色渐变 veil（最大 α=0.85）。用来验证「材质 + veil 能否遮住原灯」。
- **右（Band B）**：截图左上区域的 16× downsample 副本 + `CAGradientLayer` 对角遮罩 + 较轻的 veil（α=0.45）。用来验证「截图模糊副本 + 渐变」的观感。

截图里假截图故意在左上画了红/黄/绿圆点与高频文字，方便人眼判断「是否还能看到原灯」。

## 结论（详见 research §1.4、§4.2）

- AX：使用覆写 `constrainFrameRect` 的窗口把真实位置设到 `(1469, -371)`（1470×956 屏，只有窗口左上角 1pt 在屏内，红绿灯完全在屏外）。在这个位置 minimize / fullscreen / close 的 `AXPress` 都返回 0 并产生真实状态变化。**边界**：这是 Spool 自己的 AppKit 进程，应用保持 active；第三方 app 与 inactive app 未由本原型证明。
- 模糊：`.withinWindow` 确实模糊的是替身自己的截图（不是桌面）；但材质单独 + 中等 veil 仍能看出原色（红点采样仍偏红）。veil 需要接近 0.8–0.85，且必须是 2D 渐变（一维渐变会在另一侧留硬边）。截图模糊副本与截图逐像素对齐、过渡最自然，但在轻 veil 下原色仍以柔斑形式可见，仍需较强的 veil。
- 尺寸：2x 截图上量得原生按钮直径 28px=14pt、中心间距 46px=23pt、距窗口左上边缘 9pt。

## 证据边界

原型只证明机制与方向，不证明第三方 app 的 AX 实现、inactive app 行为、真实截图上的最终观感。这些必须在 `issues/04-real-machine-verification.md` 的真机项里验收，未运行前不得写成 PASS。
