// swift-tools-version: 6.0
import PackageDescription

// `NotchoViews` holds the renderer's SwiftUI views apart from the app target, so the snapshot tests
// can draw them (spec §17); swift-snapshot-testing is pinned to an exact version. User-facing text is in
// `Resources/Localizable.xcstrings` (spec §15.6).
let package = Package(
    name: "NotchoHostKit",
    defaultLocalization: "en",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "NotchoHostKit", targets: ["NotchoHostKit"]),
        .library(name: "NotchoViews", targets: ["NotchoViews"]),
    ],
    dependencies: [.package(url: "https://github.com/pointfreeco/swift-snapshot-testing", exact: "1.19.7")],
    targets: [
        .target(name: "NotchoHostKit", resources: [.process("Resources")]),
        .target(name: "NotchoViews", dependencies: ["NotchoHostKit"]),
        .testTarget(
            name: "NotchoHostKitTests",
            dependencies: ["NotchoHostKit", "NotchoViews", .product(name: "SnapshotTesting", package: "swift-snapshot-testing")],
            exclude: ["__Snapshots__"]),
    ]
)
