import ImageIO
import QuickLookUI
import UniformTypeIdentifiers

@objc(FlexdrumPreviewProvider)
final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        guard let image = FlexdrumImage.load(url: request.fileURL, maxSide: 1600) else {
            throw FlexdrumQuickLookError()
        }
        let size = CGSize(width: image.width, height: image.height)
        return QLPreviewReply(dataOfContentType: .png, contentSize: size) { _ in
            let data = NSMutableData()
            guard let dest = CGImageDestinationCreateWithData(
                data, UTType.png.identifier as CFString, 1, nil)
            else { throw FlexdrumQuickLookError() }
            CGImageDestinationAddImage(dest, image, nil)
            guard CGImageDestinationFinalize(dest) else { throw FlexdrumQuickLookError() }
            return data as Data
        }
    }
}
