import Foundation
import Testing
@testable import FlexKit

let vendorResources = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent("vendor/flexcolor48/FlexColor.app/Contents/Resources")

@Test(.enabled(if: FileManager.default.fileExists(atPath: vendorResources.path)))
func loadsEveryBundledSetting() throws {
    let root = vendorResources.appendingPathComponent("Settings")
    let files = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil)!
        .compactMap { $0 as? URL }.filter { $0.pathExtension == "xml" }
    #expect(files.count > 100)
    for f in files { _ = try ImageSetting.load(from: f) }
    let rgb = try ImageSetting.load(from: root.appendingPathComponent("Flextight/Standard/RGB standard.xml"))
    #expect(rgb.correction.highlight == [14400, 14400, 14400, 14400])
    #expect(rgb.correction.gradations?.count == 7)
    #expect(rgb.description?.resolution == 300)
}
