import Foundation
import Testing

@testable import TableProMSSQLCore

struct MSSQLServerProductTests {
    @Test("The engine edition names Azure's services apart from SQL Server", arguments: [
        ("2", "SQL Server"),
        ("3", "SQL Server"),
        ("4", "SQL Server"),
        ("5", "Azure SQL Database"),
        ("6", "Azure Synapse Analytics"),
        ("8", "Azure SQL Managed Instance"),
        ("9", "Azure SQL Edge"),
        ("12", "SQL database in Microsoft Fabric")
    ])
    func editionName(edition: String, expected: String) {
        #expect(MSSQLServerProduct.name(engineEdition: edition) == expected)
    }

    @Test("An unread or unknown edition is SQL Server")
    func unknownEdition() {
        #expect(MSSQLServerProduct.name(engineEdition: nil) == "SQL Server")
        #expect(MSSQLServerProduct.name(engineEdition: "11") == "SQL Server")
    }

    @Test("ProductVersion is the version, never the banner's year")
    func productVersion() {
        #expect(MSSQLServerProduct.version(
            productVersion: "16.0.4275.2", banner: MSSQLServerBannerTests.sqlServer2022
        ) == "16.0.4275.2")
    }

    @Test("Without ProductVersion, the banner's four numbers are the version")
    func bannerFallback() {
        #expect(MSSQLServerProduct.version(productVersion: nil, banner: MSSQLServerBannerTests.sqlServer2022) == "16.0.4275.2")
        #expect(MSSQLServerProduct.version(productVersion: " ", banner: "Microsoft SQL Azure (RTM) - 12.0.2000.8") == "12.0.2000.8")
        #expect(MSSQLServerProduct.version(productVersion: nil, banner: "Microsoft SQL Server") == nil)
        #expect(MSSQLServerProduct.version(productVersion: nil, banner: nil) == nil)
    }

    @Test("The connect reads the banner first, then the product's own properties, then the schema")
    func queryShape() {
        #expect(MSSQLServerProduct.query.hasPrefix("SELECT @@VERSION,"))
        #expect(MSSQLServerProduct.query.contains("SERVERPROPERTY('ProductVersion')"))
        #expect(MSSQLServerProduct.query.contains("SERVERPROPERTY('EngineEdition')"))
        #expect(MSSQLServerProduct.query.hasSuffix("SCHEMA_NAME()"))
    }
}
