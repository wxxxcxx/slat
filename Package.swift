// swift-tools-version: 6.4
import PackageDescription

let package = Package(
    name: "Spool",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        // 1. SpoolKit: 基础 macOS 窗口操作与无感约束读取
        .library(
            name: "SpoolKit",
            targets: ["SpoolKit"]
        ),
        // 2. SpoolCore: 核心平铺引擎、容器树、四态评估、UI浮层与IPC服务端
        .library(
            name: "SpoolCore",
            targets: ["SpoolCore"]
        ),
        // 3. spool: 核心守护进程与命令行交互二进制工具 (CLI)
        .executable(
            name: "spool",
            targets: ["spool"]
        ),
        // 4. SpoolApp: 独立的 macOS 菜单栏状态栏应用程序
        .executable(
            name: "SpoolApp",
            targets: ["SpoolApp"]
        ),
        // 5. 示例程序
        .executable(
            name: "OrcaLimitsExample",
            targets: ["OrcaLimitsExample"]
        ),
    ],
    targets: [
        // SpoolSettings: 用户配置值类型（布局、按键）。零模块依赖，只依赖 Foundation 与系统框架。
        .target(
            name: "SpoolSettings"
        ),
        // SpoolIPC: 本地通信协议、载荷、客户端与服务端。零模块依赖。
        .target(
            name: "SpoolIPC"
        ),
        // CLua: vendored Lua 5.4.7 C 源码 (MIT, 见 docs/third-party/LUA-LICENSE.txt)
        .target(
            name: "CLua",
            path: "Sources/CLua",
            sources: ["src"],
            publicHeadersPath: "include",
            cSettings: [
                .define("LUA_USE_MACOSX"),
                .headerSearchPath("internal"),
            ]
        ),
        // SpoolKit: 基础库 (窗口操作、枚举、截图、零闪烁约束探测、模型)
        .target(
            name: "SpoolKit",
            dependencies: ["SpoolSettings", "SpoolIPC"],
            linkerSettings: [
                .linkedFramework("ApplicationServices"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("AppKit"),
            ]
        ),
        // SpoolLuaConfig: 用户配置的 Lua 求值与配置文件操作 (init.lua -> LayoutConfig)
        .target(
            name: "SpoolLuaConfig",
            dependencies: ["CLua", "SpoolKit", "SpoolSettings"],
            resources: [.copy("Resources/default.lua")]
        ),
        // SpoolCore: 核心业务引擎库 (ContainerTree, TilingEvaluator, Overlays, Worker)
        .target(
            name: "SpoolCore",
            dependencies: ["SpoolKit", "SpoolSettings"],
            linkerSettings: [
                .linkedFramework("ApplicationServices"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("AppKit"),
            ]
        ),
        // spool: 核心可执行二进制 (CLI + Daemon Server)
        .executableTarget(
            name: "spool",
            dependencies: [
                "SpoolKit",
                "SpoolCore",
                "SpoolLuaConfig",
                "SpoolSettings",
                "SpoolIPC",
            ],
            path: "Sources/spool"
        ),
        // SpoolApp: macOS 应用程序包装
        .executableTarget(
            name: "SpoolApp",
            dependencies: [
                "SpoolKit",
                "SpoolCore",
                "SpoolLuaConfig",
                "SpoolSettings",
                "SpoolIPC",
            ],
            path: "Sources/SpoolApp"
        ),
        // 示例程序
        .executableTarget(
            name: "OrcaLimitsExample",
            dependencies: ["SpoolKit"],
            path: "Examples/OrcaLimitsExample"
        ),
        // 单元测试
        .testTarget(
            name: "SpoolKitTests",
            dependencies: [
                "SpoolKit",
                "SpoolCore",
                "SpoolLuaConfig",
                "SpoolSettings",
                "SpoolIPC",
            ]
        ),
    ]
)
