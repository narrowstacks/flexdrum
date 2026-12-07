import QuickLookThumbnailing

@objc(FlexdrumThumbnailProvider)
final class ThumbnailProvider: QLThumbnailProvider {
    override func provideThumbnail(
        for request: QLFileThumbnailRequest,
        _ handler: @escaping (QLThumbnailReply?, Error?) -> Void
    ) {
        let side = Int((max(request.maximumSize.width, request.maximumSize.height) * request.scale).rounded())
        guard let image = FlexdrumImage.load(url: request.fileURL, maxSide: side) else {
            handler(nil, FlexdrumQuickLookError())
            return
        }
        // Fit the image inside the requested box, keeping its aspect ratio.
        let aspect = CGFloat(image.width) / CGFloat(image.height)
        var size = request.maximumSize
        if size.width / size.height > aspect {
            size.width = size.height * aspect
        } else {
            size.height = size.width / aspect
        }
        handler(
            QLThumbnailReply(contextSize: size) { context in
                // The context is in pixels (size * scale) with no transform; fill all of it.
                context.draw(image, in: context.boundingBoxOfClipPath)
                return true
            }, nil)
    }
}
