using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

// The core's rules for the license ask (core 0098), over settings.json, whose older names the previous release reads.
public static class LicenseAsk
{
    // The distinct local days the app was in use; the count never leaves the computer.
    public static AppSettings RecordUse(AppSettings settings, DateOnly today) =>
        With(settings, Support.RecordedUse(State(settings), today));

    // A query that finished without an error.
    public static AppSettings RecordQuery(AppSettings settings) =>
        With(settings, Support.RecordedQuery(State(settings)));

    // Recorded as it shows, so quitting while it shows still counts as an ask.
    public static AppSettings Asked(AppSettings settings, DateOnly today) =>
        With(settings, Support.RecordedAsk(State(settings), today));

    public static bool IsDue(AppSettings settings, bool hasPaid, DateOnly today) =>
        Support.AskIsDue(State(settings), hasPaid, today);

    // The UI tests' shorter launch wait stands in for the core's; the core still weighs the input and the busy views.
    public static bool IsQuietMoment(TimeSpan sinceLaunch, TimeSpan launchWait, TimeSpan sinceInput, bool busy)
    {
        var launched = sinceLaunch < launchWait
            ? TimeSpan.Zero
            : TimeSpan.FromTicks(Math.Max(sinceLaunch.Ticks, Support.Timing.LaunchQuiet.Ticks));
        return Support.IsQuietMoment(launched, sinceInput, busy);
    }

    // Whole seconds, for the UI tests; anything else keeps the core's wait.
    public static TimeSpan LaunchWait(string? seconds) =>
        int.TryParse(seconds, NumberStyles.None, CultureInfo.InvariantCulture, out var value)
            ? TimeSpan.FromSeconds(value)
            : Support.Timing.LaunchQuiet;

    // The previous release kept only the last ask's day, which reads as the one ask so far.
    public static SupportAskState State(AppSettings settings)
    {
        ArgumentNullException.ThrowIfNull(settings);
        IReadOnlyList<DateOnly> asked = settings.LicenseAskDays;
        if (asked.Count == 0 && settings.LicenseAskDay is { } day)
        {
            asked = [day];
        }

        return new SupportAskState(
            settings.UsageDays,
            settings.LastUsageDay,
            settings.CompletedQueries,
            asked,
            settings.UsageDaysAtLastAsk);
    }

    // The same settings when nothing changed, so a look that records nothing writes no file.
    private static AppSettings With(AppSettings settings, SupportAskState state)
    {
        var before = State(settings);
        if (state.UsageDays == before.UsageDays
            && state.LastUsageDay == before.LastUsageDay
            && state.CompletedQueries == before.CompletedQueries
            && state.UsageDaysAtLastAsk == before.UsageDaysAtLastAsk
            && state.AskedDays.SequenceEqual(before.AskedDays))
        {
            return settings;
        }

        return settings with
        {
            UsageDays = state.UsageDays,
            LastUsageDay = state.LastUsageDay,
            CompletedQueries = state.CompletedQueries,
            LicenseAskDays = new LicenseAskDayList(state.AskedDays),
            LicenseAskDay = state.AskedDays.Count > 0 ? state.AskedDays[^1] : null,
            UsageDaysAtLastAsk = state.UsageDaysAtLastAsk,
        };
    }
}

// The days the ask showed, as settings.json keeps them: a list with value equality, so two AppSettings with the same
// asks compare equal, as a record expects, and System.Text.Json reads it as an array.
public sealed class LicenseAskDayList : List<DateOnly>, IEquatable<LicenseAskDayList>
{
    public LicenseAskDayList()
    {
    }

    public LicenseAskDayList(IEnumerable<DateOnly> days)
        : base(days)
    {
    }

    public bool Equals(LicenseAskDayList? other) => other is not null && this.SequenceEqual(other);

    public override bool Equals(object? obj) => Equals(obj as LicenseAskDayList);

    public override int GetHashCode()
    {
        var hash = default(HashCode);
        foreach (var day in this)
        {
            hash.Add(day);
        }

        return hash.ToHashCode();
    }
}
