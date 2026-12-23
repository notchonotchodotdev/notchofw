// swift-tools-version: 6.0
import PackageDescription

// The core over UniFFI (ADR 0006). `build.sh` builds what this wraps first: the XCFramework and the
// generated bindings, both ignored by git.
let package = Package(
    name: "NotchoCoreFFI",
    platforms: [.macOS(.v14)],
    products: [.library(name: "NotchoCoreFFI", targets: ["NotchoCoreFFI"])],
    targets: [
        .binaryTarget(name: "NotchoCoreRust", path: "build/NotchoCoreRust.xcframework"),
        .target(name: "NotchoCoreFFI", dependencies: ["NotchoCoreRust"]),
        .testTarget(name: "NotchoCoreFFITests", dependencies: ["NotchoCoreFFI"]),
    ]
)
