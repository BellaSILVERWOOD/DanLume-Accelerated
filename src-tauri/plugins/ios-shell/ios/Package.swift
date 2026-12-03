// swift-tools-version:5.3
import PackageDescription

let package = Package(
    name: "tauri-plugin-ios-shell",
    platforms: [.iOS(.v13), .macOS(.v10_13)],
    products: [
        .library(name: "tauri-plugin-ios-shell", type: .static, targets: ["DanLumeShell"])
    ],
    dependencies: [.package(name: "Tauri", path: "../.tauri/tauri-api")],
    targets: [
        .target(name: "DanLumeShell", dependencies: [.byName(name: "Tauri")], path: "Sources")
    ]
)
