namespace TablePro.App.Model;

public enum TeamLibraryAccess
{
    Hidden,

    // The plan ended or couldn't be checked: what this computer holds can be read, and nothing changed.
    ReadOnly,
    Full,
}

public static class TeamLibraryGate
{
    // Gate is what the plan's team_library shows instead, null while the plan has it. An account that never had the
    // library holds no team, so it sees nothing either way.
    public static TeamLibraryAccess Of(string? session, LicenseNotice? gate) => (session, gate) switch
    {
        (null, _) or (_, { Kind: LicenseNoticeKind.DeviceLimit }) => TeamLibraryAccess.Hidden,
        (_, null) => TeamLibraryAccess.Full,
        _ => TeamLibraryAccess.ReadOnly,
    };
}
