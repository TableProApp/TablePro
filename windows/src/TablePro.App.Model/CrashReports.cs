using System.Globalization;

namespace TablePro.App.Model;

// One file per crash, named by the time so the newest is the last name, and the newest one the person was not told
// about is offered at the next launch, as the Linux app's crash_report.rs does.
public static class CrashReports
{
    public const string Prefix = "crash-";
    public const string Suffix = ".txt";
    public const string Announced = "announced";

    // A launch that crashes every time leaves one report each, so the oldest go once there are more than this.
    public const int Kept = 20;

    public static string Name(DateTimeOffset time, int processId) =>
        $"{Prefix}{time.UtcDateTime.ToString("yyyyMMdd'T'HHmmss'Z'", CultureInfo.InvariantCulture)}-{processId}{Suffix}";

    public static void Write(string folder, string name, string text)
    {
        Directory.CreateDirectory(folder);
        File.AppendAllText(Path.Combine(folder, name), text);
    }

    // The newest report, for a test's failure message, with nothing marked.
    public static string? Newest(string folder)
    {
        try
        {
            var names = Names(folder);
            return names.Count == 0 ? null : Path.Combine(folder, names[^1]);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    // The newest report the person has not been told about, marked as told. Runs at startup, before this run could
    // have written one, and drops the oldest reports past Kept.
    public static string? TakeUnannounced(string folder)
    {
        List<string> names;
        try
        {
            names = Names(folder);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return null;
        }

        var surplus = Math.Max(0, names.Count - Kept);
        for (var index = 0; index < surplus; index++)
        {
            try
            {
                File.Delete(Path.Combine(folder, names[index]));
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                // A report that cannot go stays; the next launch tries again.
            }
        }

        if (names.Count == surplus)
        {
            return null;
        }

        var newest = names[^1];
        var marker = Path.Combine(folder, Announced);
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
        if (!Directory.Exists(folder))
        {
            return [];
        }

        return [.. Directory.EnumerateFiles(folder)
            .Select(Path.GetFileName)
            .Where(name => name is not null
                && name.StartsWith(Prefix, StringComparison.Ordinal)
                && name.EndsWith(Suffix, StringComparison.Ordinal))
            .Select(name => name!)
            .Order(StringComparer.Ordinal)];
    }
}
