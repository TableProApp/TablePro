using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum SupportPage
{
    Pricing,
    Sponsors,
}

public enum PurchasePage
{
    // The account portal's checkout, which buys for the account signed in there.
    Checkout,
    Pricing,
}

// Where Buy a license opens, and which page that is for the hint beside it (core 0124).
public sealed record SupportPurchase(PurchasePage Page, Uri Url);

// Where a purchase or support link was clicked, which the site counts orders by; a gate names its feature code.
public sealed class SupportReferrer
{
    private SupportReferrer(Native.SupportReferrerArg value) => Value = value;

    public static SupportReferrer Ask { get; } = new(new Native.SupportReferrerArg.Ask());

    public static SupportReferrer Support { get; } = new(new Native.SupportReferrerArg.Support());

    public static SupportReferrer Welcome { get; } = new(new Native.SupportReferrerArg.Welcome());

    public static SupportReferrer Sidebar { get; } = new(new Native.SupportReferrerArg.Sidebar());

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

// How the ask was answered; closing it is Not now.
public enum SupportAskAnswer
{
    Buy,
    NotNow,
    SignIn,
}

// The ask's counts the app keeps in its own settings, AskedDays oldest first; none of it leaves the computer.
public sealed record SupportAskState(
    int UsageDays,
    DateOnly? LastUsageDay,
    int CompletedQueries,
    IReadOnlyList<DateOnly> AskedDays,
    int UsageDaysAtLastAsk);

// How long the ask waits after launch, and after the last input once a query has finished.
public sealed record SupportAskTiming(TimeSpan LaunchQuiet, TimeSpan InputIdle);

// Who the support ask goes to, when, and where its links lead: the core's rules, the same in every app (core 0099).
public static class Support
{
    public static SupportAskTiming Timing
    {
        get
        {
            var timing = Native.CoreMethods.SupportAskTiming();
            return new SupportAskTiming(Seconds(timing.LaunchQuietSeconds), Seconds(timing.InputIdleSeconds));
        }
    }

    public static Uri LicensingGuide => new(Native.CoreMethods.LicensingGuideUrl());

    // A day the app was in use, counted once however often it comes to the front.
    public static SupportAskState RecordedUse(SupportAskState state, DateOnly today) =>
        FromCore(Native.CoreMethods.SupportAskRecordedUse(ToCore(state), ToCore(today)));

    // A query that finished without an error.
    public static SupportAskState RecordedQuery(SupportAskState state) =>
        FromCore(Native.CoreMethods.SupportAskRecordedQuery(ToCore(state)));

    // Recorded as the ask shows, so quitting while it shows still counts.
    public static SupportAskState RecordedAsk(SupportAskState state, DateOnly today) =>
        FromCore(Native.CoreMethods.SupportAskRecordedAsk(ToCore(state), ToCore(today)));

    public static bool AskIsDue(SupportAskState state, bool hasPaid, DateOnly today) =>
        Native.CoreMethods.SupportAskIsDue(ToCore(state), hasPaid, ToCore(today));

    public static bool IsQuietMoment(TimeSpan sinceLaunch, TimeSpan sinceInput, bool busy) =>
        Native.CoreMethods.SupportAskIsQuiet(sinceLaunch.TotalSeconds, sinceInput.TotalSeconds, busy);

    // As usage data names the answer in every app.
    public static string AnswerCode(SupportAskAnswer answer) => Native.CoreMethods.SupportAskAnswerCode(answer switch
    {
        SupportAskAnswer.Buy => Native.SupportAskAnswerTag.Buy,
        SupportAskAnswer.SignIn => Native.SupportAskAnswerTag.SignIn,
        _ => Native.SupportAskAnswerTag.NotNow,
    });

    public static Uri Page(SupportPage page, SupportReferrer referrer)
    {
        ArgumentNullException.ThrowIfNull(referrer);
        var tag = page == SupportPage.Sponsors ? Native.SupportPageTag.Sponsors : Native.SupportPageTag.Pricing;
        return new Uri(Native.CoreMethods.SupportPageUrl(tag, referrer.Value));
    }

    // Before the account has opened, or where it could not; TableProAccount.Purchase once it has.
    public static SupportPurchase SignedOutPurchase(SupportReferrer referrer)
    {
        ArgumentNullException.ThrowIfNull(referrer);
        return FromCore(Native.CoreMethods.SupportPurchaseSignedOut(referrer.Value));
    }

    internal static SupportPurchase FromCore(Native.PurchaseInfo purchase) => new(
        purchase.Page == Native.PurchasePageTag.Checkout ? PurchasePage.Checkout : PurchasePage.Pricing,
        new Uri(purchase.Url));

    private static TimeSpan Seconds(ulong seconds) => TimeSpan.FromSeconds(seconds);

    private static Native.SupportAskStateInfo ToCore(SupportAskState state)
    {
        ArgumentNullException.ThrowIfNull(state);
        return new Native.SupportAskStateInfo(
            ToCore(state.UsageDays),
            state.LastUsageDay is { } last ? ToCore(last) : null,
            ToCore(state.CompletedQueries),
            [.. state.AskedDays.Select(day => ToCore(day))],
            ToCore(state.UsageDaysAtLastAsk));
    }

    private static SupportAskState FromCore(Native.SupportAskStateInfo state) => new(
        FromCore(state.UsageDays),
        state.LastUsageDay is { } last ? FromCore(last) : null,
        FromCore(state.CompletedQueries),
        [.. state.AskedDays.Select(day => FromCore(day))],
        FromCore(state.UsageDaysAtLastAsk));

    // A count stored by hand could be negative, which no count is.
    private static uint ToCore(int count) => (uint)Math.Max(0, count);

    private static int FromCore(uint count) => count > int.MaxValue ? int.MaxValue : (int)count;

    private static Native.CalendarDay ToCore(DateOnly day) => new(day.Year, (uint)day.Month, (uint)day.Day);

    private static DateOnly FromCore(Native.CalendarDay day) => new(day.Year, (int)day.Month, (int)day.Day);
}
