// swift-tools-version: 6.4
import PackageDescription

let package = Package(
    name: "Spool",
    platforms: [
        .macOS(.v27)
    ],
    products: [
        .library(
            name: "SpoolIPCClient",
            targets: ["SpoolIPCClient"]
        ),
        .executable(
            name: "SpoolApp",
            targets: ["SpoolApp"]
        ),
    ],
    targets: [
        // The minimum Rust daemon IPC client: generated wire DTOs, JSON values,
        // socket helpers, and the UDS client. It has no server or engine code.
        .target(
            name: "SpoolIPCClient"
        ),
        // Menu behavior and daemon lifecycle, testable without starting AppKit's
        // application loop or a real daemon.
        .target(
            name: "SpoolAppCore",
            dependencies: ["SpoolIPCClient"]
        ),
        // The macOS menu-bar App entry point. All window management lives in
        // the Rust `spool run` daemon and is reached only through Local IPC.
        .executableTarget(
            name: "SpoolApp",
            dependencies: ["SpoolAppCore"],
            path: "Sources/SpoolApp"
        ),
        .testTarget(
            name: "SpoolAppCoreTests",
            dependencies: ["SpoolAppCore", "SpoolIPCClient"]
        ),
    ]
)
