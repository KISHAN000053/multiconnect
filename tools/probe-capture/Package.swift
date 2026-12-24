// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "probe-capture",
    platforms: [
        .macOS(.v15)
    ],
    targets: [
        .executableTarget(
            name: "probe-capture",
            path: "Sources",
            linkerSettings: [
                .linkedFramework("CoreAudio"),
                .linkedFramework("AudioToolbox"),
                .linkedFramework("Foundation"),
            ]
        )
    ]
)
