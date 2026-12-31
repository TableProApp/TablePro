using TablePro.Interop;

namespace TablePro.App.Model;

// What the core keeps this install's device row and Credential Manager names apart by (core ADR 0166).
public static class InstallScope
{
    // A package goes by its family, which stays if Windows moves its data to another drive; a folder given for a test
    // names itself.
    public static WindowsInstall Of(bool fromStore, string? packageFamily, string? givenFolder, string dataFolder) =>
        fromStore ? new WindowsInstall.Store()
        : string.IsNullOrWhiteSpace(givenFolder) && packageFamily is not null ? new WindowsInstall.Other(packageFamily)
        : new WindowsInstall.Other(dataFolder);
}
