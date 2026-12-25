import SwiftUI
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
struct ConnectionColorPickerTests {
    @Test("The checkmark is dark on light colors", arguments: [ConnectionColor.yellow, .orange, .green])
    func darkOnLightColors(color: ConnectionColor) {
        #expect(ConnectionColorPicker.needsDarkCheckmark(on: color, in: .light))
        #expect(ConnectionColorPicker.needsDarkCheckmark(on: color, in: .dark))
    }

    @Test("The checkmark is white on dark colors", arguments: [ConnectionColor.red, .blue, .purple, .pink])
    func whiteOnDarkColors(color: ConnectionColor) {
        #expect(!ConnectionColorPicker.needsDarkCheckmark(on: color, in: .light))
        #expect(!ConnectionColorPicker.needsDarkCheckmark(on: color, in: .dark))
    }

    @Test("Gray is light only in light mode")
    func grayFollowsTheAppearance() {
        #expect(ConnectionColorPicker.needsDarkCheckmark(on: .gray, in: .light))
        #expect(!ConnectionColorPicker.needsDarkCheckmark(on: .gray, in: .dark))
    }
}
