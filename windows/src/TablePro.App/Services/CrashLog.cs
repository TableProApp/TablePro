using System.Globalization;
using System.Runtime.InteropServices;
using TablePro.App.Model;

namespace TablePro.App.Services;

// For a bug report, and for the UI tests to print when the app ends under them.
internal static class CrashLog
{
    private static readonly object ReportLock = new();
    private static string? _report;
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

    // A failure the app caught and carried on from.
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

    // A crash: one report of its own, named for this process, which the next launch offers (docs/decisions/0057).
    public static void WriteCrash(Exception? exception)
    {
        if (exception is null)
        {
            return;
        }

        try
        {
            lock (ReportLock)
            {
                // WinUI's handler and the AppDomain's can both see one crash.
                if (ReferenceEquals(_lastCrash, exception))
                {
                    return;
                }

                _lastCrash = exception;
                _report ??= CrashReports.Name(DateTimeOffset.Now, Environment.ProcessId);
                CrashReports.Write(ReportsFolder, _report, ReportText(exception));
            }
        }
        catch (Exception logged) when (logged is IOException or UnauthorizedAccessException)
        {
            // Nothing is left to tell when the report itself cannot be written.
        }
    }

    private static string ReportText(Exception exception)
    {
        var build = BuildName();
        var time = DateTimeOffset.Now.ToString("O", CultureInfo.InvariantCulture);
        return $"""
            TablePro {AppStorage.Version}
            Build: {build}
            OS: {Environment.OSVersion.VersionString}
            Architecture: {RuntimeInformation.ProcessArchitecture}
            Time: {time}
            Process: {Environment.ProcessId}

            {exception}

            """;
    }

    private static string BuildName()
    {
#if DEBUG
        return "debug";
#else
        return "release";
#endif
    }
}
