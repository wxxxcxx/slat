// swift-tools-version: 6.4
import PackageDescription

let package = Package(
    name: "Slat",
    platforms: [
        .macOS(.v27)
    ],
    products: [
        .library(
            name: "SlatIPCClient",
            targets: ["SlatIPCClient"]
        ),
        .executable(
            name: "SlatApp",
            targets: ["SlatApp"]
        ),
    ],
    targets: [
        // The minimum Rust daemon IPC client: generated wire DTOs, JSON values,
        // socket helpers, and the UDS client. It has no server or engine code.
        .target(
            name: "SlatIPCClient"
        ),
        // Menu behavior and daemon lifecycle, testable without starting AppKit's
        // application loop or a real daemon.
        .target(
            name: "SlatAppCore",
            dependencies: ["SlatIPCClient"]
        ),
        // The macOS menu-bar App entry point. All window management lives in
        // the Rust `slat run` daemon and is reached only through Local IPC.
        .executableTarget(
            name: "SlatApp",
            dependencies: ["SlatAppCore"],
            path: "Sources/SlatApp"
        ),
        .testTarget(
            name: "SlatAppCoreTests",
            dependencies: ["SlatAppCore", "SlatIPCClient"]
        ),
    ]
)
