using System.Globalization;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;

namespace TablePro.App.Model;

// One file per crash, named by UTC time so the newest is the last name, as the Linux app's crash_report.rs does.
public static partial class CrashReports
{
    public const string Marker = "announced";

    // A launch that crashes every time leaves one report each.
    public const int Kept = 20;

    public static string Name(DateTimeOffset time, int processId) =>
        string.Create(CultureInfo.InvariantCulture, $"crash-{time.UtcDateTime:yyyyMMdd'T'HHmmss'Z'}-{processId}.txt");

    public static string Text(string version, string build, DateTimeOffset time, int processId, Exception exception) =>
        string.Create(
            CultureInfo.InvariantCulture,
            $"""
            TablePro {version}
            Build: {build}
            OS: {Environment.OSVersion.VersionString}
            Architecture: {RuntimeInformation.ProcessArchitecture}
            Time: {time.UtcDateTime:yyyy-MM-dd'T'HH:mm:ss'Z'}
            Process: {processId}

            {exception}


            """);

    public static void Append(string folder, string name, string text)
    {
        Directory.CreateDirectory(folder);
        File.AppendAllText(Path.Combine(folder, name), text);
    }

    // Runs first at launch, so a launch that crashes every time still leaves at most Kept reports.
    public static void Prune(string folder)
    {
        var names = Names(folder);
        foreach (var name in names.Take(names.Count - Kept))
        {
            try
            {
                File.Delete(Path.Combine(folder, name));
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                // Left for the next launch to try again.
            }
        }
    }

    // The newest report not offered yet, marked as offered.
    public static string? TakeUnannounced(string folder)
    {
        var names = Names(folder);
        if (names.Count == 0)
        {
            return null;
        }

        var newest = names[^1];
        var marker = Path.Combine(folder, Marker);
        try
        {
            var announced = File.Exists(marker) ? File.ReadAllText(marker).Trim() : string.Empty;
            if (string.CompareOrdinal(announced, newest) >= 0)
            {
                return null;
            }

            File.WriteAllText(marker, newest);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return null;
        }

        return Path.Combine(folder, newest);
    }

    private static List<string> Names(string folder)
    {
        try
        {
            return Directory.Exists(folder)
                ? [.. Directory.EnumerateFiles(folder, "crash-*.txt")
                    .Select(Path.GetFileName)
                    .OfType<string>()
                    .Where(IsReportName)
                    .Order(StringComparer.Ordinal)]
                : [];
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return [];
        }
    }

    // Only a name Name could write, so another file in the folder is never offered, marked or deleted.
    private static bool IsReportName(string name) =>
        ReportName().Match(name) is { Success: true } match
        && DateTime.TryParseExact(
            match.Groups["time"].Value,
            "yyyyMMdd'T'HHmmss",
            CultureInfo.InvariantCulture,
            DateTimeStyles.None,
            out _);

    [GeneratedRegex("^crash-(?<time>[0-9]{8}T[0-9]{6})Z-(0|[1-9][0-9]*)\\.txt$", RegexOptions.CultureInvariant)]
    private static partial Regex ReportName();
}
