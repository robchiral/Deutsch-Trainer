// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "DeutschTrainer",
    defaultLocalization: "de",
    platforms: [.macOS(.v15)],
    products: [
        .executable(name: "DeutschTrainer", targets: ["DeutschTrainer"])
    ],
    targets: [
        .executableTarget(
            name: "DeutschTrainer",
            path: "Sources/DeutschTrainer",
            swiftSettings: [
                .swiftLanguageMode(.v5)
            ]
        ),
        .testTarget(name: "DeutschTrainerTests", dependencies: ["DeutschTrainer"])
    ]
)
