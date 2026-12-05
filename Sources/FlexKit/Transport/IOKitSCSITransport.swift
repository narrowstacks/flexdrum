import Foundation
import CSCSITask

public struct SCSIDeviceInfo: Hashable, Sendable {
    public var registryID: UInt64
    public var peripheralType: UInt8
    public var vendor: String
    public var product: String
    public var revision: String
}

/// SCSI transport over IOKit's SCSITaskDeviceInterface.
public final class IOKitSCSITransport: SCSITransport, @unchecked Sendable {
    private var handle: OpaquePointer?
    private let lock = NSLock()
    public let info: SCSIDeviceInfo

    public static func devices() -> [SCSIDeviceInfo] {
        var buf = [fc_scsi_device_info](repeating: fc_scsi_device_info(), count: 32)
        let n = Int(fc_scsi_enumerate(&buf, Int32(buf.count)))
        return buf.prefix(n).map { d in
            var d = d
            func str<T>(_ t: inout T) -> String {
                withUnsafeBytes(of: &t) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
                    .trimmingCharacters(in: .whitespaces)
            }
            return SCSIDeviceInfo(registryID: d.registry_id, peripheralType: d.peripheral_type,
                                  vendor: str(&d.vendor), product: str(&d.product), revision: str(&d.revision))
        }
    }

    public init(device: SCSIDeviceInfo) throws {
        var err: Int32 = 0
        guard let h = fc_scsi_open(device.registryID, &err) else { throw SCSIError.transport(err) }
        handle = h
        info = device
    }

    deinit { if let handle { fc_scsi_close(handle) } }

    public func execute(cdb: [UInt8], direction: DataDirection, data: Data?, length: Int, timeout: TimeInterval) throws -> Data {
        lock.lock(); defer { lock.unlock() }
        guard let handle else { throw SCSIError.notOpen }
        var buffer = data ?? Data(count: length)
        if buffer.count < length { buffer.append(Data(count: length - buffer.count)) }
        var result = fc_scsi_result()
        let dir: fc_scsi_direction = switch direction {
        case .none: FC_DIR_NONE
        case .toHost: FC_DIR_IN
        case .toDevice: FC_DIR_OUT
        }
        let ms = UInt32(clamping: Int(timeout * 1000))
        _ = buffer.withUnsafeMutableBytes { raw in
            cdb.withUnsafeBufferPointer { c in
                fc_scsi_execute(handle, c.baseAddress, UInt8(cdb.count), raw.baseAddress, UInt64(length), dir, ms, &result)
            }
        }
        if result.io_return != 0 { throw SCSIError.transport(result.io_return) }
        switch result.task_status {
        case 0: break
        case 2:
            let sense = withUnsafeBytes(of: result.sense) { Array($0) }
            throw SCSIError.checkCondition(SenseData(raw: sense))
        case 8: throw SCSIError.busy
        default: throw SCSIError.status(result.task_status)
        }
        return direction == .toHost ? buffer.prefix(Int(result.transferred)) : Data()
    }
}
