// PROTOTYPE ONLY: a copy of the Swift App boundary with an isolated socket path.
// swift-tools-version: 6.4
import PackageDescription

let package = Package(
    name: "SpoolLifecycleAppPrototype",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "SpoolApp", targets: ["SpoolApp"])
    ],
    targets: [
        .target(name: "SpoolIPC"),
        .target(name: "SpoolAppCore", dependencies: ["SpoolIPC"]),
        .executableTarget(name: "SpoolApp", dependencies: ["SpoolAppCore"]),
    ]
)
