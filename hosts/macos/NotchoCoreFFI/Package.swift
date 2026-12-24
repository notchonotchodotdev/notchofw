// swift-tools-version: 6.0
import PackageDescription

// The core over UniFFI (ADR 0006). `build.sh` builds what this wraps first: the XCFramework and the
// generated bindings, both ignored by git. `NotchoHostPorts` implements the host ports over the
// system services `NotchoHostKit` defines (spec §15.1); its user-facing text is in
// `Resources/Localizable.xcstrings` (spec §15.6).
let package = Package(
    name: "NotchoCoreFFI",
    defaultLocalization: "en",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "NotchoCoreFFI", targets: ["NotchoCoreFFI"]),
        .library(name: "NotchoHostPorts", targets: ["NotchoHostPorts"]),
    ],
    dependencies: [.package(path: "../NotchoHostKit")],
    targets: [
        .binaryTarget(name: "NotchoCoreRust", path: "build/NotchoCoreRust.xcframework"),
        .target(name: "NotchoCoreFFI", dependencies: ["NotchoCoreRust"]),
        .target(name: "NotchoHostPorts", dependencies: ["NotchoCoreFFI", "NotchoHostKit"], resources: [.process("Resources")]),
        .testTarget(name: "NotchoCoreFFITests", dependencies: ["NotchoCoreFFI"]),
        .testTarget(name: "NotchoHostPortsTests", dependencies: ["NotchoHostPorts", "NotchoCoreFFI", "NotchoHostKit"]),
    ]
)
