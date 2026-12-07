// Asks Quick Look for a thumbnail the way Finder does and writes it as a PNG.
// Usage: thumbnail-probe <file> <out.png>; exits non-zero if the result is missing or blank.
import AppKit
import QuickLookThumbnailing

let url = URL(fileURLWithPath: CommandLine.arguments[1])
let out = URL(fileURLWithPath: CommandLine.arguments[2])
let request = QLThumbnailGenerator.Request(
    fileAt: url, size: CGSize(width: 256, height: 256), scale: 2, representationTypes: .thumbnail)
QLThumbnailGenerator.shared.generateBestRepresentation(for: request) { rep, error in
    guard let rep else {
        print("no thumbnail: \(String(describing: error))")
        exit(1)
    }
    let bitmap = NSBitmapImageRep(cgImage: rep.cgImage)
    try! bitmap.representation(using: .png, properties: [:])!.write(to: out)
    // A real thumbnail has colour variation; a generic icon or blank image does not.
    var lo = 255, hi = 0
    for (x, y) in [(10, 10), (bitmap.pixelsWide - 10, 10), (bitmap.pixelsWide / 2, bitmap.pixelsHigh / 2)] {
        let c = bitmap.colorAt(x: x, y: y)!.usingColorSpace(.sRGB)!
        let v = Int(c.redComponent * 255)
        lo = min(lo, v)
        hi = max(hi, v)
    }
    print("thumbnail \(bitmap.pixelsWide)x\(bitmap.pixelsHigh), red range \(lo)...\(hi)")
    exit(hi - lo > 40 ? 0 : 2)
}
RunLoop.main.run(until: .now + 60)
print("timed out")
exit(3)
