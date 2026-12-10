@testable import TableProMobile
import TableProModels
import Testing

struct DefaultSafeModeTests {
    @Test("No default set means Off")
    func unsetIsOff() {
        #expect(AppPreferences.defaultSafeMode(stored: nil, exact: nil) == .off)
        #expect(AppPreferences.defaultSafeMode(stored: nil, exact: "safeModeFull") == .off)
    }

    @Test("Every level survives as the default", arguments: SafeModeLevel.allCases)
    func everyLevelRoundTrips(_ level: SafeModeLevel) {
        #expect(AppPreferences.defaultSafeMode(stored: level.previousStableValue, exact: level.rawValue) == level)
    }

    @Test("A previous stable's own default reads as it wrote it", arguments: ["off", "confirmWrites", "readOnly"])
    func previousStableDefaultReads(_ stored: String) {
        #expect(AppPreferences.defaultSafeMode(stored: stored, exact: nil).rawValue == stored)
    }

    @Test("A default the previous stable changed since wins over the exact level")
    func previousStableChangeWins() {
        #expect(AppPreferences.defaultSafeMode(stored: "off", exact: "safeModeFull") == .off)
        #expect(AppPreferences.defaultSafeMode(stored: "readOnly", exact: "alertFull") == .readOnly)
    }
}
