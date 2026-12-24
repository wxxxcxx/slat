// PROTOTYPE ONLY: a copy of the Swift App boundary with an isolated socket path.
// swift-tools-version: 6.4
import PackageDescription

let package = Package(
    name: "SlatLifecycleAppPrototype",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "SlatApp", targets: ["SlatApp"])
    ],
    targets: [
        .target(name: "SlatIPC"),
        .target(name: "SlatAppCore", dependencies: ["SlatIPC"]),
        .executableTarget(name: "SlatApp", dependencies: ["SlatAppCore"]),
    ]
)
