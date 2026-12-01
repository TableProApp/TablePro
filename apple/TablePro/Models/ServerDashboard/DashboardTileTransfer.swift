import CoreTransferable
import Foundation
import UniformTypeIdentifiers

internal extension UTType {
    static let tableProDashboardTile = UTType(exportedAs: "com.tablepro.dashboard-tile")
}

// A private type, so text dragged in from another app is not taken for a tile, and a tile dropped elsewhere is not text.
internal struct DashboardTileTransfer: Codable, Transferable {
    let tileId: UUID

    static var transferRepresentation: some TransferRepresentation {
        CodableRepresentation(contentType: .tableProDashboardTile)
    }
}
