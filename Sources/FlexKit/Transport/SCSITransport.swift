import Foundation

public enum DataDirection: Sendable { case none, toHost, toDevice }

/// Fixed-format SCSI sense data (SPC: response code 0x70/0x71).
public struct SenseData: Equatable, Sendable, CustomStringConvertible {
    public var key: UInt8
    public var asc: UInt8
    public var ascq: UInt8
    public var raw: [UInt8]

    public init(raw: [UInt8]) {
        self.raw = raw
        key = raw.count > 2 ? raw[2] & 0x0F : 0
        asc = raw.count > 12 ? raw[12] : 0
        ascq = raw.count > 13 ? raw[13] : 0
    }

    public var description: String {
        String(format: "sense key %X ASC %02X ASCQ %02X", key, asc, ascq)
    }
}

public enum SCSIError: Error, Equatable, CustomStringConvertible {
    case transport(Int32)
    case checkCondition(SenseData)
    case busy
    case status(UInt8)
    case notOpen

    public var description: String {
        switch self {
        case .transport(let r): String(format: "transport error 0x%08X", UInt32(bitPattern: r))
        case .checkCondition(let s): "CHECK CONDITION (\(s))"
        case .busy: "device busy"
        case .status(let s): String(format: "SCSI status 0x%02X", s)
        case .notOpen: "device not open"
        }
    }
}

/// Anything that can carry SCSI CDBs to a Flextight: IOKit SCSITask (local SCSI/FireWire via
/// ASFireWire), a simulator for tests, or a network bridge.
public protocol SCSITransport: AnyObject, Sendable {
    /// Executes one command. For `.toHost`, returns the bytes read (may be shorter than `length`).
    func execute(cdb: [UInt8], direction: DataDirection, data: Data?, length: Int, timeout: TimeInterval) throws -> Data
}

public extension SCSITransport {
    func read(_ cdb: [UInt8], length: Int, timeout: TimeInterval = 30) throws -> Data {
        try execute(cdb: cdb, direction: .toHost, data: nil, length: length, timeout: timeout)
    }
    func write(_ cdb: [UInt8], data: Data, timeout: TimeInterval = 30) throws {
        _ = try execute(cdb: cdb, direction: .toDevice, data: data, length: data.count, timeout: timeout)
    }
    func command(_ cdb: [UInt8], timeout: TimeInterval = 30) throws {
        _ = try execute(cdb: cdb, direction: .none, data: nil, length: 0, timeout: timeout)
    }
}
