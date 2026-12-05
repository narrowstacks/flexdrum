import Foundation
import FlexKit

// flexctl: command-line diagnostics for Flextight scanners.

func usage() -> Never {
    print("""
    usage: flexctl <command>
      list                 list SCSI devices reachable through SCSITaskUserClient (Flextights marked *)
      inquiry <registry-id> open a device and print its INQUIRY data
      settings <file.xml>  parse a FlexColor setting file and dump it
    """)
    exit(2)
}

let args = Array(CommandLine.arguments.dropFirst())
guard let cmd = args.first else { usage() }

do {
    switch cmd {
    case "list":
        let devices = IOKitSCSITransport.devices()
        if devices.isEmpty {
            print("No SCSITaskUserClient devices found.")
            print("FireWire Flextights need ASFireWire on macOS 26+ (https://www.asfw.net/install/).")
        }
        for d in devices {
            let mark = FlextightIdentity.isFlextightVendor(d.vendor) ? "*" : " "
            print("\(mark) 0x\(String(d.registryID, radix: 16))  type \(d.peripheralType)  \(d.vendor) \(d.product) \(d.revision)")
        }
    case "inquiry":
        guard args.count > 1, let id = UInt64(args[1].replacingOccurrences(of: "0x", with: ""), radix: 16),
              let info = IOKitSCSITransport.devices().first(where: { $0.registryID == id }) else { usage() }
        let transport = try IOKitSCSITransport(device: info)
        let inquiry = try StandardCommands.inquiry(transport)
        print(inquiry)
    case "settings":
        guard args.count > 1 else { usage() }
        let s = try ImageSetting.load(from: URL(fileURLWithPath: args[1]))
        let enc = JSONEncoder(); enc.outputFormatting = [.prettyPrinted, .sortedKeys]
        print(String(decoding: try enc.encode(s), as: UTF8.self))
    default:
        usage()
    }
} catch {
    FileHandle.standardError.write(Data("error: \(error)\n".utf8))
    exit(1)
}
