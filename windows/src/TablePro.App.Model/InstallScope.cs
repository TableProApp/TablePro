namespace TablePro.App.Model;

// What the core keeps this install's device row and Credential Manager names apart by (core ADR 0166).
public static class InstallScope
{
    // Null for the Store's app: its names came first, and a scope would sign everyone out of them. A package goes by its
    // family, which stays if Windows moves its data to another drive; a folder given for a test names itself.
    public static string? Of(bool fromStore, string? packageFamily, string? givenFolder, string dataFolder) =>
        fromStore ? null
        : string.IsNullOrWhiteSpace(givenFolder) && packageFamily is not null ? packageFamily
        : dataFolder;
}
