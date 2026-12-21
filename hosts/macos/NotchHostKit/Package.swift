// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "NotchHostKit",
    platforms: [.macOS(.v14)],
    products: [.library(name: "NotchHostKit", targets: ["NotchHostKit"])],
    targets: [
        .target(name: "NotchHostKit"),
        .testTarget(name: "NotchHostKitTests", dependencies: ["NotchHostKit"]),
    ]
)
