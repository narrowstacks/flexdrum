// Prints what macOS's ImageIO reads from image files: the EXIF, TIFF, GPS and IPTC dictionaries
// and every XMP property, as an independent check of Flexdrum's export metadata.
//
//   swift tools/imageio-metadata.swift FILE...
import Foundation
import ImageIO

for path in CommandLine.arguments.dropFirst() {
    print("== \(path)")
    let url = URL(fileURLWithPath: path) as CFURL
    guard let src = CGImageSourceCreateWithURL(url, nil) else {
        print("  cannot open")
        continue
    }
    if let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [String: Any] {
        for key in [kCGImagePropertyTIFFDictionary, kCGImagePropertyExifDictionary,
                    kCGImagePropertyGPSDictionary, kCGImagePropertyIPTCDictionary,
                    kCGImagePropertyDNGDictionary] {
            guard let d = props[key as String] as? [String: Any] else { continue }
            for (k, v) in d.sorted(by: { $0.key < $1.key }) {
                print("  \(key as String).\(k) = \(v)")
            }
        }
    }
    if let meta = CGImageSourceCopyMetadataAtIndex(src, 0, nil) {
        let tags = CGImageMetadataCopyTags(meta) as? [CGImageMetadataTag] ?? []
        for t in tags {
            let prefix = CGImageMetadataTagCopyPrefix(t).map { $0 as String } ?? "?"
            let name = CGImageMetadataTagCopyName(t).map { $0 as String } ?? "?"
            let value = CGImageMetadataTagCopyValue(t).map { "\($0)" } ?? ""
            print("  xmp \(prefix):\(name) = \(value.replacingOccurrences(of: "\n", with: " "))")
        }
    }
}
