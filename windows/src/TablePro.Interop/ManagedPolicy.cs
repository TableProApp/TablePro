using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// The values Group Policy or an MDM wrote for TablePro, as the host read them (core ADR 0055, Keys). Null is absent,
// which leaves the person's own setting; the core applies every rule over them.
public sealed record ManagedPolicy(
    string? AccountServerUrl = null,
    bool? AllowOtherAccountServers = null,
    IReadOnlyList<string>? PersonalSyncProvider = null,
    bool? UsageDataAllowed = null,
    bool? UpdateChecksAllowed = null)
{
    private static readonly SyncProvider[] Offered = [SyncProvider.Off, SyncProvider.TableProSync];

    public static ManagedPolicy None { get; } = new();

    // A source the host could not read may hold the organization's policy, so the core withholds what a key can.
    public static ManagedPolicy Refused { get; } = new() { IsRefused = true };

    public bool IsRefused { get; private init; }

    // A boolean that is true or absent leaves the person's own setting.
    public bool AllowsUpdateChecks => !IsRefused && UpdateChecksAllowed != false;

    public bool AllowsUsageData => !IsRefused && UsageDataAllowed != false;

    // The providers this app offers that the values leave it, by the core's one rule for every app.
    public PersonalSyncChoices SyncChoices()
    {
        var choices = Native.CoreMethods.PersonalSyncChoices(Mapping.Policy(this), [.. Offered.Select(Mapping.Provider)]);
        return new PersonalSyncChoices(
            [.. choices.Providers.Select(Mapping.Provider)],
            choices.Forced is { } forced ? Mapping.Provider(forced) : null,
            choices.Locked);
    }

    // The provider a computer on `current` uses under the values; a server that takes no personal data never moves it.
    public SyncProvider SettledProvider(SyncProvider current, bool tableProSyncAvailable) =>
        Mapping.Provider(Native.CoreMethods.SettledSyncProvider(
            Mapping.Policy(this),
            [.. Offered.Select(Mapping.Provider)],
            Mapping.Provider(current),
            tableProSyncAvailable));

    public bool Equals(ManagedPolicy? other) =>
        other is not null
        && IsRefused == other.IsRefused
        && string.Equals(AccountServerUrl, other.AccountServerUrl, StringComparison.Ordinal)
        && AllowOtherAccountServers == other.AllowOtherAccountServers
        && (PersonalSyncProvider is null
            ? other.PersonalSyncProvider is null
            : other.PersonalSyncProvider is not null
                && PersonalSyncProvider.SequenceEqual(other.PersonalSyncProvider, StringComparer.Ordinal))
        && UsageDataAllowed == other.UsageDataAllowed
        && UpdateChecksAllowed == other.UpdateChecksAllowed;

    public override int GetHashCode() => HashCode.Combine(
        IsRefused, AccountServerUrl, AllowOtherAccountServers, PersonalSyncProvider?.Count, UsageDataAllowed, UpdateChecksAllowed);
}

// One choice or none locks the picker: the provider is then the organization's.
public sealed record PersonalSyncChoices(IReadOnlyList<SyncProvider> Providers, SyncProvider? Forced, bool Locked)
{
    public static PersonalSyncChoices Unrestricted { get; } = new([SyncProvider.Off, SyncProvider.TableProSync], null, false);
}
