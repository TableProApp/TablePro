using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

// When the app may ask someone who has not paid to buy a license: the core's rules (core 0083), over the counts that
// settings.json keeps under the names and shapes the previous release still reads.
public static class LicenseAsk
{
    // The distinct local days the app was in use; the count never leaves the computer.
    public static AppSettings RecordUse(AppSettings settings, DateOnly today)
    {
        ArgumentNullException.ThrowIfNull(settings);
        var usage = Support.RecordUse(new UsageDays(settings.UsageDays, settings.LastUsageDay), today);
        return usage.Count == settings.UsageDays && usage.LastDay == settings.LastUsageDay
            ? settings
            : settings with { UsageDays = usage.Count, LastUsageDay = usage.LastDay };
    }

    public static bool IsDue(AppSettings settings, bool hasPaid, DateOnly today)
    {
        ArgumentNullException.ThrowIfNull(settings);
        return Support.AskIsDue(settings.UsageDays, settings.LicenseAskDay, hasPaid, today);
    }

    // Recorded as it shows, so quitting while it shows still counts as an ask.
    public static AppSettings Asked(AppSettings settings, DateOnly today)
    {
        ArgumentNullException.ThrowIfNull(settings);
        return settings with { LicenseAskDay = today };
    }

    // Never over a run someone is waiting for, and not before the wait QuietPeriod gives: the core's, or the UI tests'.
    public static bool IsQuietMoment(TimeSpan sinceLaunch, TimeSpan quietPeriod, bool busy) =>
        !busy && sinceLaunch >= quietPeriod;

    // Whole seconds, for the UI tests; anything else keeps the core's wait.
    public static TimeSpan QuietPeriod(string? seconds) =>
        int.TryParse(seconds, NumberStyles.None, CultureInfo.InvariantCulture, out var value)
            ? TimeSpan.FromSeconds(value)
            : Support.QuietPeriod;
}
