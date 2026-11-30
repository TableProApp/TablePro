namespace TablePro.App.Model.Tests;

public sealed class AccountDevelopmentSetupTests
{
    private static readonly Dictionary<string, string?> Stack = new(StringComparer.Ordinal)
    {
        ["TABLEPRO_ACCOUNT_URL"] = "http://account.localhost:8080",
        ["TABLEPRO_API_URL"] = "http://localhost:8080",
        ["TABLEPRO_ENTITLEMENT_KEYS"] = "key-one, key-two",
        ["TABLEPRO_LICENSE_KEYS"] = "license-one",
    };

    [Fact]
    public void TheApiUrlIsTheOriginAsOnTheMacAndTheCoreGetsTheV2Base()
    {
        var stack = AccountDevelopmentSetup.Read(name => Stack.GetValueOrDefault(name));

        Assert.NotNull(stack);
        Assert.Equal("http://account.localhost:8080", stack.AccountUrl);
        Assert.Equal("http://localhost:8080/v2", stack.ApiBase);
        Assert.Equal(["key-one", "key-two"], stack.EntitlementKeys);
        Assert.Equal(["license-one"], stack.LicenseKeys);
    }

    [Fact]
    public void ATrailingSlashOnTheOriginGivesOneV2Base()
    {
        var environment = new Dictionary<string, string?>(Stack, StringComparer.Ordinal)
        {
            ["TABLEPRO_API_URL"] = "http://localhost:8080/ ",
        };

        Assert.Equal("http://localhost:8080/v2", AccountDevelopmentSetup.Read(name => environment.GetValueOrDefault(name))?.ApiBase);
    }

    [Fact]
    public void LicenseKeysAloneReachTheCoreWithNoServerSoACompanyServersLicenseChecksAgainstThem()
    {
        var environment = new Dictionary<string, string?>(StringComparer.Ordinal)
        {
            ["TABLEPRO_LICENSE_KEYS"] = "license-one",
            ["TABLEPRO_ENTITLEMENT_KEYS"] = "key-one",
            ["TABLEPRO_ACCOUNT_URL"] = "http://account.localhost:8080",
        };

        var stack = AccountDevelopmentSetup.Read(name => environment.GetValueOrDefault(name));

        Assert.NotNull(stack);
        Assert.Null(stack.AccountUrl);
        Assert.Null(stack.ApiBase);
        Assert.Empty(stack.EntitlementKeys);
        Assert.Equal(["license-one"], stack.LicenseKeys);
    }

    [Fact]
    public void NoAddressesAndNoLicenseKeysIsNoStack()
    {
        var environment = new Dictionary<string, string?>(StringComparer.Ordinal)
        {
            ["TABLEPRO_API_URL"] = "http://localhost:8080",
            ["TABLEPRO_ENTITLEMENT_KEYS"] = "key-one",
        };

        Assert.Null(AccountDevelopmentSetup.Read(name => environment.GetValueOrDefault(name)));
        Assert.Null(AccountDevelopmentSetup.Read(_ => null));
    }
}
