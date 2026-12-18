// Renders background.svg to background.png and background@2x.png with WebKit, so the text uses the
// system font. Run on a Mac from the repository root: swift macos/dmg/render.swift
import AppKit
import WebKit

let dir = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "macos/dmg")
let size = NSSize(width: 660, height: 400)

final class Renderer: NSObject, WKNavigationDelegate {
    let view = WKWebView(frame: NSRect(origin: .zero, size: size))

    func start() {
        view.navigationDelegate = self
        let svg = dir.appendingPathComponent("background.svg")
        view.loadFileURL(svg, allowingReadAccessTo: dir)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        let config = WKSnapshotConfiguration()
        config.rect = NSRect(origin: .zero, size: size)
        // Twice the points, so the @2x file is downscaled from a sharp snapshot on any display.
        config.snapshotWidth = NSNumber(value: Double(size.width) * 2)
        webView.takeSnapshot(with: config) { image, error in
            guard let image else { fatalError("snapshot failed: \(String(describing: error))") }
            for (scale, name) in [(1, "background.png"), (2, "background@2x.png")] {
                write(image, scale: scale, to: dir.appendingPathComponent(name))
            }
            exit(0)
        }
    }
}

func write(_ image: NSImage, scale: Int, to url: URL) {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(size.width) * scale, pixelsHigh: Int(size.height) * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    image.draw(in: NSRect(origin: .zero, size: size))
    NSGraphicsContext.restoreGraphicsState()
    try! rep.representation(using: .png, properties: [:])!.write(to: url)
    print(url.path)
}

let app = NSApplication.shared
let renderer = Renderer()
renderer.start()
app.run()
