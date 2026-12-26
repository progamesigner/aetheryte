// swift-tools-version: 5.10
import PackageDescription

// `cargo xtask macos` stages only libaetheryte_ffi.a here, so the linker never picks a dylib.
let ffiLibDir = Context.packageDirectory + "/.ffi/lib"

let package = Package(
    name: "Aetheryte",
    platforms: [.macOS("15.0")],
    products: [.executable(name: "Aetheryte", targets: ["Aetheryte"])],
    targets: [
        .systemLibrary(name: "CAetheryte", path: "Sources/CAetheryte"),
        .target(
            name: "AetheryteKit",
            dependencies: ["CAetheryte"],
            linkerSettings: [.unsafeFlags(["-L", ffiLibDir])]
        ),
        .executableTarget(name: "Aetheryte", dependencies: ["AetheryteKit"]),
        .testTarget(name: "AetheryteKitTests", dependencies: ["AetheryteKit", "Aetheryte"]),
    ]
)
