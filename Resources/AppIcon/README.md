# Spool macOS 应用图标设计与制作交付说明

本目录包含 Spool（macOS 平铺窗口管理器）的正式 macOS 应用图标资产、候选设计方案、可复现生成脚本及接入说明。

---

## 1. 设计方案探索与评估

依据 Spool 的核心行为理念（**“把窗口排成一条无尽的横向条带，像胶片卷过片门”**、**“新窗口永远不改变已有窗口的尺寸”**、**“气泡式半透明包裹高亮 Focus Bubble Backdrop”**），我们设计并渲染了 3 个不同方向的 1024×1024 候选方案：

| 方案文件 | 设计方向 | 核心设计意图 | 16×16 下的退化表现 | 结论 |
| :--- | :--- | :--- | :--- | :--- |
| `candidate-1-spool.png` | **胶片卷轴 (Spool)** | 拟物机械质感胶片卷盘，带身侧向伸出，呼应项目名称与“film-spool motion”。 | 中心卷盘轴心、减重孔与同心纹理在极小尺寸下彻底坍缩为模糊暗圆，侧边胶片带过细失去辨识度。 | 备选保留 |
| `candidate-2-strip.png` | **横向条带 (Infinite Strip + Focus Bubble)** | 直观展示平铺条带，中间活动窗口被标志性**气泡高亮底板**包裹，两翼窗口横向延伸，上下带轨暗藏胶卷齿孔。 | **极佳**。中心高对比度聚焦气泡与窗口主体依旧突出，配合左右翼块，保持明确的“平铺窗口管理器”剪影。 | **选定为正式交付** |
| `candidate-3-tree.png` | **容器树 (Container Tree)** | 展示 i3wm N-ary 树状递归分割矩阵与 Gap 悬浮分割把手，表达容器几何独立性。 | 内部细分区块与把手完全丢失，多容器切分退化为模糊的田字棋盘噪点。 | 备选保留 |

### 为什么选择 Direction 2（横向条带 + 聚焦气泡）？
1. **直击核心心智**：Spool 区别于传统平铺管理器的最大特征就是“横向连续无尽条带”与“气泡包裹高亮（Focus Bubble Backdrop）”。Direction 2 第一眼就能让用户与开发者识别出这是一个平铺窗口管理应用，而不是媒体播放器或文件树工具。
2. **Apple HIG 规范与微尺寸可读性**：macOS 图标在 Dock、Spotlight、访达列表（16×16）频繁切换。Direction 2 在小尺寸下具备强烈的中心向心聚焦与两侧延展条带剪影，视觉焦点清晰不发虚。
3. **文化传承**：在条带轨道上下保留了低饱和度电影胶片齿孔（Film Perforation Track），在传递功能的同时暗扣了“Spool”胶卷转动的历史命名渊源。

---

## 2. 尺寸与多分辨率可读性检查

macOS 要求 `.iconset` 必须由 10 种分辨率组合构成。针对 10px 级细节在极小尺寸下的衰减，我们在 `generate.swift` 中实现了**多尺度自适应绘制（Size-Adaptive Rendering）**，绝非简单机械缩小大图：

| 文件名 | 画布尺寸 | 渲染策略与实际可视细节 |
| :--- | :--- | :--- |
| `icon_512x512@2x.png` | 1024×1024 | 完整高清视网膜渲染：磨砂玻璃渐变、气泡电光外发光、窗口顶栏红黄绿三色交通灯、侧边栏导航条、代码语法高亮彩条、底轨齿孔与 1px 微倒角。 |
| `icon_512x512.png` | 512×512 | 同上，完整的质感与景深阴影。 |
| `icon_256x256@2x.png` | 512×512 | 同上，用于 256pt Retina 显示。 |
| `icon_256x256.png` | 256×256 | 窗口层级、聚焦气泡双色边框、交通灯与代码块清晰锐利。 |
| `icon_128x128@2x.png` | 256×256 | 同上，用于 128pt Retina 显示。 |
| `icon_128x128.png` | 128×128 | 语法线条自然合并为整洁色块，微齿孔转为节奏引导线，外框高光依旧清晰。 |
| `icon_32x32@2x.png` | 64×64 | 省略微观齿孔与细线条，强化气泡霓虹外边框厚度（1.5pt），交通灯精炼为 3 点，突出左右条带。 |
| `icon_32x32.png` | 32×32 | 像素对齐调优：中心聚焦气泡与窗口外框加粗至 1.5px，保留高对比度状态点，左右两侧暗玻璃翼块清晰。 |
| `icon_16x16@2x.png` | 32×32 | 同上，用于 16pt Retina 显示（实为 32×32 物理像素）。 |
| `icon_16x16.png` | 16×16 | **极端可读性优化**：剔除所有亚像素噪点与文字模拟线；将中心窗口强化为 1px 霓虹气泡包裹的亮紫色框体与核心状态标志，左右两翼保留对齐的 2 像素暗色窗口翼。在 16×16 真实像素下依然清晰呈现“横向三段式平铺与中心高亮”。 |

---

## 3. 产物目录结构

```
Resources/AppIcon/
├── AppIcon.iconset/
│   ├── icon_16x16.png        # 16×16
│   ├── icon_16x16@2x.png     # 32×32
│   ├── icon_32x32.png        # 32×32
│   ├── icon_32x32@2x.png     # 64×64
│   ├── icon_128x128.png      # 128×128
│   ├── icon_128x128@2x.png   # 256×256
│   ├── icon_256x256.png      # 256×256
│   ├── icon_256x256@2x.png   # 512×512
│   ├── icon_512x512.png      # 512×512
│   └── icon_512x512@2x.png   # 1024×1024
├── AppIcon.icns              # iconutil 编译生成的 macOS 原生图标包
├── candidate-1-spool.png     # 方案 1：胶片卷盘 (1024×1024)
├── candidate-2-strip.png     # 方案 2：横向条带 (1024×1024，终选)
├── candidate-3-tree.png      # 方案 3：容器树 (1024×1024)
├── generate.swift            # 纯 Swift + CoreGraphics 自动化生成脚本
└── README.md                 # 本设计说明文档
```

---

## 4. 如何重新生成图标

本套图标使用系统原生 `CoreGraphics` 与 `iconutil` 构建，无需外部设计软件依赖：

```bash
# 在项目根目录下执行：
swift Resources/AppIcon/generate.swift

# 或直接进入目录赋予执行权限运行：
cd Resources/AppIcon
chmod +x generate.swift
./generate.swift
```

执行后将自动完成：
1. 重新生成 3 份高清方案图。
2. 重新编译生成 `AppIcon.iconset/` 下的 10 个规格 PNG。
3. 调用 `iconutil -c icns AppIcon.iconset -o AppIcon.icns` 打包为 `.icns`。
4. 导出 `/tmp/preview-16x16-upscaled.png` 供 16×16 像素栅格检查。

---

## 5. 项目工程接入指南（后续操作建议）

当前任务严格遵守不修改 `Package.swift` 及 Swift 源代码的约束。后续若需将 `AppIcon.icns` 接入 Spool 应用程序构建，可按如下步骤操作：

### 5.1 在 `Package.swift` 中声明资源
若 Spool 主体是一个 SwiftPM Executable Target：
```swift
.executableTarget(
    name: "Spool",
    dependencies: ["SpoolKit"],
    resources: [
        .copy("../../Resources/AppIcon/AppIcon.icns")
    ]
)
```

### 5.2 在 App Bundle 的 `Info.plist` 中绑定
在应用的 `Info.plist` 中声明 `CFBundleIconFile`：
```xml
<key>CFBundleIconFile</key>
<string>AppIcon</string>
<key>CFBundleIconName</key>
<string>AppIcon</string>
```

### 5.3 运行时通过 AppKit 动态设置图标（针对无 Bundle 命令行启动形态）
若 Spool 处于守护进程或纯 CLI 启动状态（`NSApplication` 运行时），可在 `AppDelegate` 或 `main.swift` 中通过代码指定 Dock 图标：
```swift
if let iconURL = Bundle.module.url(forResource: "AppIcon", withExtension: "icns"),
   let iconImage = NSImage(contentsOf: iconURL) {
    NSApplication.shared.applicationIconImage = iconImage
}
```
