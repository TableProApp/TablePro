using TablePro.Interop;

namespace TablePro.App.Model;

public enum AccountStage
{
    // The account could not start, as when the machine has no ID; Settings says why.
    Unavailable,
    SignedOut,

    // Waiting for the browser; Cancel ends the wait.
    SigningIn,
    SignedIn,

    // An imported offline file on a machine that is not signed in.
    Offline,
}

public enum AccountNoticeKind
{
    Expired,
    RefreshFailed,
    DeviceLimitReached,

    // No secret store took the sign-in, so the next launch starts signed out.
    NotRemembered,

    // Another device removed this one from the account, which ended its sign-in.
    RemovedFromAccount,

    // The server refused the sign-in's refresh, which ended it.
    SignInRefused,

    // Another copy of the app signed out.
    SignedOutElsewhere,
}

// Code is the error the last refresh met, for RefreshFailed.
public sealed record AccountNotice(AccountNoticeKind Kind, string? Code = null);

// What Settings shows for the TablePro account.
public sealed record AccountPanel(
    AccountStage Stage,
    string? Title,
    string? Email,
    AccountNotice? Notice,
    IReadOnlyList<AccountDevice> LimitDevices)
{
    public static AccountPanel Unavailable { get; } = new(AccountStage.Unavailable, null, null, null, []);

    // Signed in with a plan read and nothing paid, as the macOS app's "You're on Free": Settings offers Buy a license.
    public bool IsFree { get; init; }

    public static AccountPanel For(AccountStatus status, bool signingIn)
    {
        ArgumentNullException.ThrowIfNull(status);
        var stage = status.State switch
        {
            _ when signingIn => AccountStage.SigningIn,
            AccountState.SignedIn => AccountStage.SignedIn,
            AccountState.Offline => AccountStage.Offline,
            _ => AccountStage.SignedOut,
        };
        var title = string.IsNullOrWhiteSpace(status.Name) ? status.Email : status.Name;
        var devices = status.Problem is EntitlementProblem.DeviceLimitReached limit
            ? AccountDevices.Ordered(limit.Devices)
            : [];
        return new AccountPanel(
            stage,
            title,
            status.Email,
            NoticeOf(status, signingIn),
            devices)
        {
            IsFree = stage == AccountStage.SignedIn && status.EntitlementExpiresAt is not null && !status.HasPaid,
        };
    }

    private static AccountNotice? NoticeOf(AccountStatus status, bool signingIn) => status switch
    {
        { State: AccountState.SignedOut, SignedOutBy: SignOutCause.DeviceRevoked } when !signingIn =>
            new AccountNotice(AccountNoticeKind.RemovedFromAccount),
        { State: AccountState.SignedOut, SignedOutBy: SignOutCause.Refused } when !signingIn =>
            new AccountNotice(AccountNoticeKind.SignInRefused),
        { State: AccountState.SignedOut, SignedOutBy: SignOutCause.OtherCopy } when !signingIn =>
            new AccountNotice(AccountNoticeKind.SignedOutElsewhere),
        { State: not AccountState.SignedIn } => null,
        { Problem: EntitlementProblem.Expired } => new AccountNotice(AccountNoticeKind.Expired),
        { Problem: EntitlementProblem.RefreshFailed failed } => new AccountNotice(AccountNoticeKind.RefreshFailed, failed.Code),
        { Problem: EntitlementProblem.DeviceLimitReached } => new AccountNotice(AccountNoticeKind.DeviceLimitReached),
        { Remembered: false } => new AccountNotice(AccountNoticeKind.NotRemembered),
        _ => null,
    };
}

// Which server Settings names and what it offers there (docs/decisions/0036-signing-in-to-a-company-server.md). The
// core's AccountServer decides, from the managed values and the person's choice, so a policy that reaches the core
// reaches the page with it. A development stack reads as TablePro's own server, as on the Mac.
public sealed record AccountServerPanel(
    string? Host,
    bool IsCompany,
    bool IsManaged,
    bool OffersCompanyServer,
    bool OffersTableProServer,
    ServerLicense? License)
{
    public static AccountServerPanel None { get; } = new(null, false, false, false, false, null);

    // The Server card: a company server, or one the organization named.
    public bool ShowsServer => Host is not null && (IsCompany || IsManaged);

    // A plan is tablepro.app's; a company server's features come from its own license.
    public bool ShowsPlan => !IsCompany;

    // tablepro.app itself, the one server with a Free plan; a development stack is not.
    public bool OnTablePro { get; init; }

    public static AccountServerPanel For(
        AccountServer? server,
        AccountStage stage,
        bool developmentStack,
        ServerLicense? license)
    {
        if (server is null)
        {
            return None;
        }

        var company = !server.IsProduction && !developmentStack;
        // Another server is picked only while signed out: leaving the one signed in to would sign out of it.
        var choosing = stage == AccountStage.SignedOut && server.OthersAllowed;
        return new AccountServerPanel(
            server.Host,
            company,
            server.IsManaged,
            choosing && !company,
            choosing && company,
            company ? license : null)
        {
            OnTablePro = server.IsProduction,
        };
    }
}

// What the account card says of the plan, as the macOS app's AccountSettingsContent names it: each license's plan code,
// or Free on tablepro.app for an entitlement that holds none and someone who never paid. A development stack's or a company server's account gets
// its features from that server, so it names no Free plan.
public sealed record AccountPlan(IReadOnlyList<string> Plans, bool IsFree)
{
    public static AccountPlan Of(AccountStatus status, bool onTablePro)
    {
        ArgumentNullException.ThrowIfNull(status);
        if (status.Problem is EntitlementProblem.DeviceLimitReached || status.EntitlementExpiresAt is null)
        {
            return new AccountPlan([], false);
        }

        List<string> plans = [.. status.Licenses.Select(license => license.Plan).Distinct(StringComparer.Ordinal)];
        return new AccountPlan(plans, plans.Count == 0 && onTablePro && !status.HasPaid);
    }
}

public enum DeviceRemoval
{
    Removed,

    // The device went, but the refresh the core runs after a removal failed, which the error says.
    RemovedNotRefreshed,
    NotRemoved,
}

public static class AccountDevices
{
    // A removal that threw may still have removed the device, so the list read after it decides.
    public static DeviceRemoval Removal(bool succeeded, IReadOnlyList<AccountDevice>? listedAfter, string deviceId)
    {
        ArgumentNullException.ThrowIfNull(deviceId);
        if (succeeded)
        {
            return DeviceRemoval.Removed;
        }

        return listedAfter is not null && listedAfter.All(device => device.Id != deviceId)
            ? DeviceRemoval.RemovedNotRefreshed
            : DeviceRemoval.NotRemoved;
    }

    // The device-limit dialog stays open while the license is still past its limit.
    public static bool PastLimit(AccountStatus status)
    {
        ArgumentNullException.ThrowIfNull(status);
        return status.Problem is EntitlementProblem.DeviceLimitReached;
    }

    // This machine first, then the most recently seen.
    public static IReadOnlyList<AccountDevice> Ordered(IEnumerable<AccountDevice> devices)
    {
        ArgumentNullException.ThrowIfNull(devices);
        return [.. devices.OrderByDescending(device => device.IsThisMachine).ThenByDescending(device => device.LastSeenAt)];
    }

    // The server refuses to remove a device while its offline file is good, and this machine signs out instead.
    public static bool CanRemove(AccountDevice device, DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(device);
        return !device.IsThisMachine && (device.OfflineUntil is not { } until || until <= now);
    }
}
