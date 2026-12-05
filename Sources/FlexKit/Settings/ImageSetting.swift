import Foundation

/// A FlexColor "setting" file: the XML plists under Resources/Settings and the user's
/// saved settings. Full settings wrap everything in an `ImageSetting` dict; per-tool presets
/// (Sharpness, Gradation Curves, ...) are a flat dict holding only that tool's keys.
/// Values follow FlexColor's `streamableVersion` 11 layout.
public struct ImageSetting: Codable, Equatable, Sendable {
    public var name: String?
    public var info: String?
    public var flags: Int?
    public var correction: ImageCorrection
    public var description: ImageDescription?

    enum CodingKeys: String, CodingKey {
        case name = "Name", info = "Info", flags = "Flags"
        case correction = "ImageCorrection", description = "ImageDescription"
    }

    public static func load(from url: URL) throws -> ImageSetting {
        let data = try Data(contentsOf: url)
        let decoder = PropertyListDecoder()
        if let wrapped = try? decoder.decode([String: ImageSetting].self, from: data),
           let setting = wrapped["ImageSetting"] {
            return setting
        }
        // Partial tool preset: decode its keys straight into an ImageCorrection.
        let correction = try decoder.decode(ImageCorrection.self, from: data)
        return ImageSetting(name: url.deletingPathExtension().lastPathComponent,
                            info: nil, flags: nil, correction: correction, description: nil)
    }

    public init(name: String?, info: String?, flags: Int?, correction: ImageCorrection, description: ImageDescription?) {
        self.name = name; self.info = info; self.flags = flags
        self.correction = correction; self.description = description
    }
}

public struct CurvePoint: Codable, Equatable, Sendable {
    public var x: Int, y: Int, dy: Int
    enum CodingKeys: String, CodingKey { case x = "X", y = "Y", dy = "DY" }
    public init(x: Int, y: Int, dy: Int = 1) { self.x = x; self.y = y; self.dy = dy }
}

public struct Gradation: Codable, Equatable, Sendable {
    public var points: [CurvePoint]
    enum CodingKeys: String, CodingKey { case points = "Points" }
}

/// Image correction parameters. Highlight/Shadow are on FlexColor's 0...16383 internal scale
/// (14400 = default highlight, 960 = default shadow). Arrays of 4 are [master, R, G, B].
public struct ImageCorrection: Codable, Equatable, Sendable {
    public var applyCC: Bool?
    public var applyCurves: Bool?
    public var applyDust: Bool?
    public var applyHistogram: Bool?
    public var applySliders: Bool?
    public var applyUSM: Bool?
    public var autoHighlight: Int?
    public var autoShadow: Int?
    public var brightness: Int?
    public var contrast: Int?
    public var lightness: Int?
    public var saturation: Int?
    public var colorCorr: [Int]?
    public var convert: Bool?
    public var dotColor: [Int]?
    public var dustLevel: Int?
    public var embedProfile: Bool?
    public var endPoints: [Int]?
    public var enhancedShadow: Bool?
    public var filmType: Int?
    public var gamma: Double?
    public var gradations: [Gradation]?
    public var gray: [Int]?
    public var highlight: [Int]?
    public var shadow: [Int]?
    public var mode: Int?
    public var removeCastHighlight: Bool?
    public var removeCastShadow: Bool?
    public var softProof: Bool?
    public var threshold: Int?
    public var usmAmount: Int?
    public var usmColFactor: [Int]?
    public var usmDarkLimit: Int?
    public var usmNoiseLimit: Int?
    public var usmRadius: Int?
    public var colorNoiseRadius: Int?

    enum CodingKeys: String, CodingKey {
        case applyCC = "ApplyCC", applyCurves = "ApplyCurves", applyDust = "ApplyDust"
        case applyHistogram = "ApplyHistogram", applySliders = "ApplySliders", applyUSM = "ApplyUSM"
        case autoHighlight = "AutoHighlight", autoShadow = "AutoShadow"
        case brightness = "Brightness", contrast = "Contrast", lightness = "Lightness", saturation = "Saturation"
        case colorCorr = "ColorCorr", convert = "Convert", dotColor = "DotColor", dustLevel = "DustLevel"
        case embedProfile = "EmbedProfile", endPoints = "EndPoints", enhancedShadow = "EnhancedShadow"
        case filmType = "FilmType", gamma = "Gamma", gradations = "Gradations", gray = "Gray"
        case highlight = "Highlight", shadow = "Shadow", mode = "Mode"
        case removeCastHighlight = "RemoveCastHighlight", removeCastShadow = "RemoveCastShadow"
        case softProof = "SoftProof", threshold = "Threshold"
        case usmAmount = "USMAmount", usmColFactor = "USMColFactor", usmDarkLimit = "USMDarkLimit"
        case usmNoiseLimit = "USMNoiseLimit", usmRadius = "USMRadius", colorNoiseRadius = "ColorNoiseRadius"
    }

    public static let `default` = ImageCorrection()
}

public struct ImageDescription: Codable, Equatable, Sendable {
    public var resolution: Int?
    public var zoom: Double?
    public var rotation: Int?
    public var mirror: Bool?
    public var cropTop: Double?, cropLeft: Double?, cropBottom: Double?, cropRight: Double?
    public var autoFocus: Bool?
    public var aperture: Int?
    public var exposure: Int?
    public var frame: Int?
    public var feederPosition: Int?
    public var descreen: Int?
    public var resizeLevel: Int?

    enum CodingKeys: String, CodingKey {
        case resolution = "Resolution", zoom = "Zoom", rotation = "Rotation", mirror = "Mirror"
        case cropTop = "CropTop", cropLeft = "CropLeft", cropBottom = "CropBottom", cropRight = "CropRight"
        case autoFocus = "AutoFocus", aperture = "Aperture", exposure = "Exposure", frame = "Frame"
        case feederPosition = "FeederPosition", descreen = "Descreen", resizeLevel = "ResizeLevel"
    }
}
