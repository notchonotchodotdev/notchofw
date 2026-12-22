// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "NotchoHostKit",
    platforms: [.macOS(.v14)],
    products: [.library(name: "NotchoHostKit", targets: ["NotchoHostKit"])],
    targets: [
        .target(name: "NotchoHostKit"),
        .testTarget(name: "NotchoHostKitTests", dependencies: ["NotchoHostKit"]),
    ]
)
