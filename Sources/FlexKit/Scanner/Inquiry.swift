import Foundation

/// Standard INQUIRY response (SPC), the fields FlexColor reads.
public struct InquiryData: Equatable, Sendable, CustomStringConvertible {
    public var peripheralType: UInt8
    public var vendor: String
    public var product: String
    public var revision: String
    public var raw: Data

    public init(_ raw: Data) {
        let b = [UInt8](raw)
        func field(_ r: Range<Int>) -> String {
            guard b.count >= r.upperBound else { return "" }
            return String(decoding: b[r], as: UTF8.self).trimmingCharacters(in: .whitespaces.union(.controlCharacters))
        }
        self.raw = raw
        peripheralType = b.first.map { $0 & 0x1F } ?? 0x1F
        vendor = field(8..<16)
        product = field(16..<32)
        revision = field(32..<36)
    }

    public var description: String {
        "type \(peripheralType) vendor '\(vendor)' product '\(product)' rev '\(revision)' (\(raw.count) bytes)"
    }
}

public enum StandardCommands {
    public static func inquiry(_ t: SCSITransport, length: UInt8 = 96) throws -> InquiryData {
        InquiryData(try t.read([0x12, 0, 0, 0, length, 0], length: Int(length)))
    }

    public static func testUnitReady(_ t: SCSITransport) throws {
        try t.command([0x00, 0, 0, 0, 0, 0])
    }

    public static func requestSense(_ t: SCSITransport) throws -> SenseData {
        SenseData(raw: [UInt8](try t.read([0x03, 0, 0, 0, 18, 0], length: 18)))
    }
}

/// Flextight model identification, from CScannerSCSI::CalcModel (0x391726).
/// FlexColor's newer Flextights report a revision string starting with 'R' and are told apart
/// by exact product string; the numbers are FlexColor's internal model codes.
public enum FlextightModel: Int, Sendable, CaseIterable {
    case flextight848 = 5
    case flextight2848 = 9
    case flextight646 = 10
    case flextight343or346 = 11
    case flextight949 = 12
    case flextightRF = 13
    case flextightX1 = 14
    case flextightX5 = 15

    public var displayName: String {
        switch self {
        case .flextight848: "Flextight 848"
        case .flextight2848: "Flextight 2848"
        case .flextight646: "Flextight 646"
        case .flextight343or346: "Flextight 343/346"
        case .flextight949: "Flextight 949"
        case .flextightRF: "Flextight RF"
        case .flextightX1: "Flextight X1"
        case .flextightX5: "Flextight X5"
        }
    }
}

public enum FlextightIdentity {
    /// Vendor IDs FlexColor matches in CHWInterfaceSCSITaskMac::Initialize (0x446ba).
    public static let vendors = ["Imacon", "Hasselbl", "ColrCrsp", "LEICA"]

    public static func isFlextightVendor(_ v: String) -> Bool {
        vendors.contains { v.hasPrefix($0) }
    }

    public static func model(for inq: InquiryData) -> FlextightModel? {
        guard inq.revision.first == "R" else { return nil }
        let table: [(String, FlextightModel)] = [
            ("Flextight X5", .flextightX5), ("Flextight X1", .flextightX1), ("Flextight RF", .flextightRF),
            ("Flextight 949", .flextight949), ("Flextight 848", .flextight848), ("Flextight 646", .flextight646),
            ("Flextight 2848", .flextight2848), ("Flextight 346", .flextight343or346), ("Flextight 343", .flextight343or346),
        ]
        return table.first { inq.product.hasPrefix($0.0) }?.1
    }
}
