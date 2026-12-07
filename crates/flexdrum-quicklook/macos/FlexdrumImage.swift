import CoreGraphics
import Foundation

/// Calls the Rust static library (flexdrum-quicklook) and wraps the result in a CGImage.
enum FlexdrumImage {
    static func load(url: URL, maxSide: Int) -> CGImage? {
        var out: UnsafeMutablePointer<UInt8>?
        var width: UInt32 = 0
        var height: UInt32 = 0
        let status = url.path.withCString {
            fdql_render($0, UInt32(clamping: maxSide), &out, &width, &height)
        }
        guard status == 0, let out else { return nil }
        let length = Int(width) * Int(height) * 4
        // CGDataProvider owns a copy so the Rust buffer can be freed right away.
        let data = Data(bytes: out, count: length)
        fdql_free(out, length)
        guard let provider = CGDataProvider(data: data as CFData),
              let space = CGColorSpace(name: CGColorSpace.sRGB)
        else { return nil }
        return CGImage(
            width: Int(width), height: Int(height), bitsPerComponent: 8, bitsPerPixel: 32,
            bytesPerRow: Int(width) * 4, space: space,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }
}

struct FlexdrumQuickLookError: Error {}
