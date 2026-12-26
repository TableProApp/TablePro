import Foundation

// What the server is and which release it runs, from SERVERPROPERTY instead of the banner, as Microsoft advises.
// `@@VERSION` still comes first: the version gates read it.
public enum MSSQLServerProduct {
    // The session's default schema rides along, so a connect asks the server once.
    public static let query = """
        SELECT @@VERSION,
            CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)),
            CAST(SERVERPROPERTY('EngineEdition') AS nvarchar(16)),
            SCHEMA_NAME()
        """

    // SERVERPROPERTY('EngineEdition'). 1 to 4 are SQL Server's own editions, and 11 is either a Synapse serverless
    // pool or Fabric, which the number alone does not tell apart.
    public static func name(engineEdition: String?) -> String {
        switch engineEdition.flatMap({ Int($0.trimmingCharacters(in: .whitespaces)) }) {
        case 5?: "Azure SQL Database"
        case 6?: "Azure Synapse Analytics"
        case 8?: "Azure SQL Managed Instance"
        case 9?: "Azure SQL Edge"
        case 12?: "SQL database in Microsoft Fabric"
        default: "SQL Server"
        }
    }

    // ProductVersion is major.minor.build.revision. Without it, the same four numbers from the banner's first line:
    // "Microsoft SQL Server 2022 (RTM-CU26-GDR) (KB5122768) - 16.0.4275.2 (X64)".
    public static func version(productVersion: String?, banner: String?) -> String? {
        if let productVersion = productVersion?.trimmingCharacters(in: .whitespaces), !productVersion.isEmpty {
            return productVersion
        }
        guard let banner else { return nil }
        let line = MSSQLServerBanner.displayText(from: banner)
        guard let range = line.range(of: #"\d+\.\d+\.\d+\.\d+"#, options: .regularExpression) else { return nil }
        return String(line[range])
    }
}
