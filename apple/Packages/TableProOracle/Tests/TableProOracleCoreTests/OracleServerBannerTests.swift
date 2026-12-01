import Foundation
import TableProOracleCore
import Testing

struct OracleServerBannerTests {
    @Test("The banner stays whole past 60 characters", arguments: [
        "Oracle Database 21c Express Edition Release 21.0.0.0.0 - Production",
        "Oracle Database 23ai Free Release 23.0.0.0.0 - Develop, Learn, and Run for Free",
        "Oracle Database 19c Enterprise Edition Release 19.0.0.0.0 - Production",
        "Oracle Database 11g Express Edition Release 11.2.0.2.0 - 64bit Production"
    ])
    func bannerIsWhole(banner: String) {
        #expect(OracleServerBanner.text(from: banner) == banner)
    }

    @Test("Surrounding space and any line after the first are dropped")
    func firstLineOnly() {
        #expect(OracleServerBanner.text(from: "  Oracle Database 19c Enterprise Edition Release 19.0.0.0.0 - Production\nVersion 19.22.0.0.0")
            == "Oracle Database 19c Enterprise Edition Release 19.0.0.0.0 - Production")
    }

    @Test("An empty banner is no banner")
    func emptyBanner() {
        #expect(OracleServerBanner.text(from: "") == nil)
        #expect(OracleServerBanner.text(from: "  ") == nil)
    }
}
