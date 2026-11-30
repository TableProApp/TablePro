namespace TablePro.App.Model;

// A Debug build's local tablepro-cloud, read from the environment as the macOS app's AccountDevelopmentStack reads it.
// TABLEPRO_API_URL is the API's origin, as for tablepro.app, and the core takes the /v2 base; the core takes the two
// addresses only together, and license keys alone, so a company server's license checks against a local stack's keys.
public sealed record AccountDevelopmentSetup(
    string? AccountUrl,
    string? ApiOrigin,
    IReadOnlyList<string> EntitlementKeys,
    IReadOnlyList<string> LicenseKeys)
{
    public string? ApiBase => ApiOrigin is { } origin ? origin.TrimEnd('/') + "/v2" : null;

    public static AccountDevelopmentSetup? Read(Func<string, string?> environment)
    {
        ArgumentNullException.ThrowIfNull(environment);
        var licenseKeys = List(environment("TABLEPRO_LICENSE_KEYS"));
        var account = environment("TABLEPRO_ACCOUNT_URL")?.Trim();
        var api = environment("TABLEPRO_API_URL")?.Trim();
        if (string.IsNullOrEmpty(account) || string.IsNullOrEmpty(api))
        {
            return licenseKeys.Count == 0 ? null : new AccountDevelopmentSetup(null, null, [], licenseKeys);
        }

        return new AccountDevelopmentSetup(account, api, List(environment("TABLEPRO_ENTITLEMENT_KEYS")), licenseKeys);
    }

    private static List<string> List(string? value) =>
        [.. (value ?? string.Empty).Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)];
}
