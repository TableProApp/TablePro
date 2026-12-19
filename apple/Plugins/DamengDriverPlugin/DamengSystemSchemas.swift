import Foundation

// `listed` is what the sidebar and pickers treat as system. SYSDBA is not on it: it is the administrator login's default
// schema. The drop guard is wider and ignores case: SYSDBA holds DM-supplied procedures and SYSDBO is the other preset
// administrator. SYSJOB and SYSGEO2 exist only once the job and DMGEO2 packages are initialized.
enum DamengSystemSchemas {
    static let listed: [String] = ["SYS", "SYSAUDITOR", "SYSSSO", "CTISYS", "SYSJOB", "SYSGEO2"]

    static let protectedFromDrop: Set<String> = [
        "SYS", "SYSDBA", "SYSDBO", "SYSAUDITOR", "SYSSSO", "CTISYS", "SYSJOB", "SYSGEO2"
    ]

    static func isProtectedFromDrop(_ name: String) -> Bool {
        protectedFromDrop.contains(name.uppercased())
    }
}
