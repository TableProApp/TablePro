import AppKit
@testable import TablePro
import Testing

struct NSColorFillTests {
    // The fallback for macOS 13, tested here because the suite runs on newer systems.
    @Test("One label fill is dark in light mode and light in dark mode")
    func labelFillFollowsTheAppearance() throws {
        let fill = NSColor.labelFill(alpha: 0.05)
        let light = try resolved(fill, in: .aqua)
        let dark = try resolved(fill, in: .darkAqua)
        #expect(light.brightnessComponent < 0.5)
        #expect(dark.brightnessComponent > 0.5)
        #expect(abs(light.alphaComponent - 0.05) < 0.01)
        #expect(abs(dark.alphaComponent - 0.05) < 0.01)
    }

    private func resolved(_ color: NSColor, in name: NSAppearance.Name) throws -> NSColor {
        let appearance = try #require(NSAppearance(named: name))
        var shown: NSColor?
        appearance.performAsCurrentDrawingAppearance {
            shown = color.usingColorSpace(.sRGB)
        }
        return try #require(shown)
    }
}
