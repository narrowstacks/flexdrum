// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "FlexColorModern",
    platforms: [.macOS(.v12)],
    products: [
        .library(name: "FlexKit", targets: ["FlexKit"]),
        .executable(name: "flexctl", targets: ["flexctl"]),
        .executable(name: "FlexColorApp", targets: ["FlexColorApp"]),
    ],
    targets: [
        .target(name: "CSCSITask", linkerSettings: [.linkedFramework("IOKit"), .linkedFramework("CoreFoundation")]),
        .target(name: "FlexKit", dependencies: ["CSCSITask"]),
        .executableTarget(name: "flexctl", dependencies: ["FlexKit"]),
        .executableTarget(name: "FlexColorApp", dependencies: ["FlexKit"]),
        .testTarget(name: "FlexKitTests", dependencies: ["FlexKit"]),
    ]
)
