using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum SupportPage
{
    Pricing,
    Sponsors,
}

// Where a purchase or support link was clicked, which the site counts orders by; a gate names its feature code.
public sealed class SupportReferrer
{
    private SupportReferrer(Native.SupportReferrerArg value) => Value = value;

    public static SupportReferrer Ask { get; } = new(new Native.SupportReferrerArg.Ask());

    public static SupportReferrer Support { get; } = new(new Native.SupportReferrerArg.Support());

    public static SupportReferrer Settings { get; } = new(new Native.SupportReferrerArg.Settings());

    public static SupportReferrer Share { get; } = new(new Native.SupportReferrerArg.Share());

    internal Native.SupportReferrerArg Value { get; }

    public static SupportReferrer Gate(string feature)
    {
        ArgumentNullException.ThrowIfNull(feature);
        return new(new Native.SupportReferrerArg.Gate(feature));
    }

    public string Code => Native.CoreMethods.SupportReferrerCode(Value);
}

// The distinct local days the app was in use and the last of them; the count never leaves the computer.
public sealed record UsageDays(int Count, DateOnly? LastDay);

// Who the support ask goes to, when, and where its links lead: the core's rules, the same in every app (core 0083).
public static class Support
{
    // Someone who just launched the app came to do something; the ask waits this long.
    public static TimeSpan QuietPeriod => TimeSpan.FromSeconds(Native.CoreMethods.SupportAskQuietPeriodSeconds());

    public static Uri LicensingGuide => new(Native.CoreMethods.LicensingGuideUrl());

    public static UsageDays RecordUse(UsageDays usage, DateOnly today)
    {
        ArgumentNullException.ThrowIfNull(usage);
        var recorded = Native.CoreMethods.UsageDaysRecorded(
            new Native.UsageDaysInfo(Count(usage.Count), Day(usage.LastDay)),
            Day(today));
        return new UsageDays(Count(recorded.Count), Day(recorded.LastDay));
    }

    public static bool AskIsDue(int usageDays, DateOnly? lastAsked, bool hasPaid, DateOnly today) =>
        Native.CoreMethods.SupportAskIsDue(Count(usageDays), Day(lastAsked), hasPaid, Day(today));

    public static Uri Page(SupportPage page, SupportReferrer referrer)
    {
        ArgumentNullException.ThrowIfNull(referrer);
        var tag = page == SupportPage.Sponsors ? Native.SupportPageTag.Sponsors : Native.SupportPageTag.Pricing;
        return new Uri(Native.CoreMethods.SupportPageUrl(tag, referrer.Value));
    }

    // A count stored by hand could be negative, which no day count is.
    private static uint Count(int count) => (uint)Math.Max(0, count);

    private static int Count(uint count) => count > int.MaxValue ? int.MaxValue : (int)count;

    private static Native.CalendarDay Day(DateOnly day) => new(day.Year, (uint)day.Month, (uint)day.Day);

    private static Native.CalendarDay? Day(DateOnly? day) => day is { } value ? Day(value) : null;

    private static DateOnly? Day(Native.CalendarDay? day) =>
        day is { } value ? new DateOnly(value.Year, (int)value.Month, (int)value.Day) : null;
}
