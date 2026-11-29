using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

public enum PolicyValueKind
{
    // REG_SZ only: an expandable or multi-string value is another type.
    Text,
    DWord,
    Other,
}

public sealed record PolicyValue(PolicyValueKind Kind, string? Text = null, int Number = 0);

// One registry hive's TablePro policy key, which the app reads through Microsoft.Win32 and a test fakes.
public interface IPolicyHive
{
    // The key exists but this app may not read it, so it may hold the organization's policy.
    bool Unreadable { get; }

    // Null when the key holds no value of that name.
    PolicyValue? Value(string name);

    // The values of the subkey of that name, as an ADMX list writes them; null when there is no such subkey.
    IReadOnlyList<PolicyValue>? List(string name);
}

// Reads the keys core ADR 0055 gives Windows from HKLM, then HKCU (docs/decisions/0035-managed-policy.md).
public static class ManagedPolicyReader
{
    public const string KeyPath = @"SOFTWARE\Policies\TablePro\TablePro";

    public const string AccountServerUrl = "AccountServerURL";
    public const string AllowOtherAccountServers = "AllowOtherAccountServers";
    public const string PersonalSyncProvider = "PersonalSyncProvider";
    public const string UsageDataAllowed = "UsageDataAllowed";
    public const string UpdateChecksAllowed = "UpdateChecksAllowed";

    // `report` gets the key and why its value was set aside; the key's name is all it says.
    public static ManagedPolicy Read(IReadOnlyList<IPolicyHive> hives, Action<string, string> report)
    {
        ArgumentNullException.ThrowIfNull(hives);
        ArgumentNullException.ThrowIfNull(report);
        if (hives.Any(hive => hive.Unreadable))
        {
            report(KeyPath, "unreadable");
            return ManagedPolicy.Refused;
        }

        return new ManagedPolicy(
            Text(hives, AccountServerUrl, report),
            Flag(hives, AllowOtherAccountServers, report),
            Entries(hives, report),
            Flag(hives, UsageDataAllowed, report),
            Flag(hives, UpdateChecksAllowed, report));
    }

    // The first hive that has the value decides, so a wrong type in HKLM is not covered by HKCU.
    private static PolicyValue? First(IReadOnlyList<IPolicyHive> hives, string name) =>
        hives.Select(hive => hive.Value(name)).FirstOrDefault(value => value is not null);

    private static string? Text(IReadOnlyList<IPolicyHive> hives, string name, Action<string, string> report)
    {
        switch (First(hives, name))
        {
            case null:
                return null;
            case { Kind: PolicyValueKind.Text, Text: { } text }:
                return text;
            default:
                report(name, "not_a_string");
                return null;
        }
    }

    // REG_DWORD 1 or 0, as an ADMX boolean policy writes it; any other number is no answer.
    private static bool? Flag(IReadOnlyList<IPolicyHive> hives, string name, Action<string, string> report)
    {
        switch (First(hives, name))
        {
            case null:
                return null;
            case { Kind: PolicyValueKind.DWord, Number: 0 or 1 } value:
                return value.Number == 1;
            default:
                report(name, "not_a_boolean");
                return null;
        }
    }

    // A subkey Group Policy emptied, as it does when the policy is disabled, is no list: `off` alone forbids every
    // provider. A list is never merged across the two hives.
    private static List<string>? Entries(IReadOnlyList<IPolicyHive> hives, Action<string, string> report)
    {
        var list = hives.Select(hive => hive.List(PersonalSyncProvider)).FirstOrDefault(values => values is { Count: > 0 });
        if (list is null)
        {
            return null;
        }

        var texts = list.Where(value => value is { Kind: PolicyValueKind.Text, Text: not null })
            .Select(value => value.Text!)
            .ToList();
        if (texts.Count != list.Count)
        {
            report(PersonalSyncProvider, string.Create(CultureInfo.InvariantCulture, $"entries_not_strings:{list.Count - texts.Count}"));
        }

        return texts;
    }
}
