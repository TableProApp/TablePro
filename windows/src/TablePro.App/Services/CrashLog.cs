using System.Globalization;
using TablePro.App.Model;

namespace TablePro.App.Services;

// For a bug report, and for the UI tests to print when the app ends under them.
internal static class CrashLog
{
#if DEBUG
    private const string Build = "debug";
#else
    private const string Build = "release";
#endif

    private static readonly Lock CrashGate = new();
    private static string? _crashReport;
    private static Exception? _lastCrash;

    public static string Path => System.IO.Path.Combine(AppStorage.DataFolder, "crash.log");

    public static string ReportsFolder => System.IO.Path.Combine(AppStorage.DataFolder, "crashes");

    // A failure no one saw, by its code alone, since its detail can name what the user holds.
    public static void Note(string what, string code)
    {
        try
        {
            Directory.CreateDirectory(AppStorage.DataFolder);
            var stamp = DateTimeOffset.Now.ToString("O", CultureInfo.InvariantCulture);
            File.AppendAllText(Path, $"{stamp} {AppStorage.Version} {what}: {code}{Environment.NewLine}");
        }
        catch (Exception logged) when (logged is IOException or UnauthorizedAccessException)
        {
            // Nothing is left to tell when the log itself cannot be written.
        }
    }

    public static void Write(Exception? exception)
    {
        if (exception is null)
        {
            return;
        }

        try
        {
            Directory.CreateDirectory(AppStorage.DataFolder);
            var stamp = DateTimeOffset.Now.ToString("O", CultureInfo.InvariantCulture);
            File.AppendAllText(Path, $"{stamp} {AppStorage.Version}{Environment.NewLine}{exception}{Environment.NewLine}");
        }
        catch (Exception logged) when (logged is IOException or UnauthorizedAccessException)
        {
            // Nothing is left to tell when the log itself cannot be written.
        }
    }

    // A crash the app ends on: a report of its own, offered at the next launch (docs/decisions/0057).
    public static void WriteCrash(Exception? exception)
    {
        if (exception is null)
        {
            return;
        }

        lock (CrashGate)
        {
            // WinUI's handler and the AppDomain's can both see one crash.
            if (ReferenceEquals(_lastCrash, exception))
            {
                return;
            }

            _lastCrash = exception;
            var now = DateTimeOffset.UtcNow;
            _crashReport ??= CrashReports.Name(now, Environment.ProcessId);
            try
            {
                CrashReports.Append(
                    ReportsFolder,
                    _crashReport,
                    CrashReports.Text(AppStorage.Version, Build, now, Environment.ProcessId, exception));
            }
            catch (Exception logged) when (logged is IOException or UnauthorizedAccessException)
            {
                // Nothing is left to tell when the report itself cannot be written.
            }
        }
    }
}
