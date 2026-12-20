//
//  ConnectionSettingOfferTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct RefusedByASetting: PluginDriverError {
    let pluginErrorMessage = "This connection keeps SQL from reaching files outside the database."
    let enablingConnectionFieldId: String? = "duckdbAllowFileAccess"
}

private struct OtherFailure: PluginDriverError {
    let pluginErrorMessage = "Catalog Error: Table with name t does not exist!"
}

struct ConnectionSettingOfferTests {
    @Test("A failure a connection toggle would have let through offers that toggle, and no other does")
    func offerComesFromTheDriver() {
        #expect(ConnectionSettingOffer(RefusedByASetting()) == ConnectionSettingOffer(fieldId: "duckdbAllowFileAccess"))
        #expect(ConnectionSettingOffer(OtherFailure()) == nil)
        #expect(ConnectionSettingOffer(CancellationError()) == nil)
    }
}
