using System.Reflection;
using System.Runtime.InteropServices;
using TablePro.App.Model;
using TablePro.Interop;
using Windows.ApplicationModel;

namespace TablePro.App.Services;

// Windows removes a packaged app's LocalState with it; TABLEPRO_DATA_DIR gives each UI test an empty folder.
internal static partial class AppStorage
{
    private const int AppModelErrorNoPackage = 15700;

    public static bool IsPackaged { get; } = DetectPackage();

    // The Store signs what it installs again, so a bundle built for it and installed by hand is not from the Store.
    public static bool IsFromStore { get; } = IsPackaged && Package.Current.SignatureKind == PackageSignatureKind.Store;

    private static string? GivenFolder { get; } = Environment.GetEnvironmentVariable("TABLEPRO_DATA_DIR");

    public static string DataFolder { get; } = Resolve();

    public static WindowsInstall Install { get; } = InstallScope.Of(
        IsFromStore,
        IsPackaged ? Package.Current.Id.FamilyName : null,
        GivenFolder,
        DataFolder);

    public static string Version { get; } =
        typeof(AppStorage).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion
            .Split('+')[0]
        ?? "0.0.0";

    private static string Resolve()
    {
        if (!string.IsNullOrWhiteSpace(GivenFolder))
        {
            return Path.GetFullPath(GivenFolder);
        }

        if (IsPackaged)
        {
            return Windows.Storage.ApplicationData.Current.LocalFolder.Path;
        }

        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "TablePro");
    }

    private static bool DetectPackage()
    {
        uint length = 0;
        return GetCurrentPackageFullName(ref length, IntPtr.Zero) != AppModelErrorNoPackage;
    }

    [LibraryImport("kernel32.dll")]
    private static partial int GetCurrentPackageFullName(ref uint packageFullNameLength, IntPtr packageFullName);
}
