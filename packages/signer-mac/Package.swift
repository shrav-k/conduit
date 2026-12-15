// swift-tools-version: 6.4
import PackageDescription

let package = Package(
    name: "SignerMac",
    platforms: [.macOS(.v26)],
    products: [
        .library(name: "SignerCore", targets: ["SignerCore"]),
        .library(name: "SignerNative", targets: ["SignerNative"]),
        .executable(name: "signer-mac", targets: ["Signer"]),
    ],
    targets: [
        .target(name: "SignerCore"),
        .target(name: "SignerNative", dependencies: ["SignerCore"]),
        .executableTarget(name: "Signer", dependencies: ["SignerCore", "SignerNative"]),
        .testTarget(name: "SignerTests", dependencies: ["SignerCore"]),
    ],
    swiftLanguageModes: [.v6]
)
