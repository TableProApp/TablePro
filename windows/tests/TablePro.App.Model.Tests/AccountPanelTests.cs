using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class AccountPanelTests
{
    private static readonly DateTimeOffset Now = new(2026, 11, 13, 12, 0, 0, TimeSpan.Zero);

    private static readonly AccountServer Production = new(
        new Uri("https://api.tablepro.app"),
        new Uri("https://account.tablepro.app"),
        "api.tablepro.app",
        IsProduction: true,
        IsManaged: false,
        OthersAllowed: true);

    private static readonly AccountServer Company = new(
        new Uri("https://tablepro.example.com"),
        null,
        "tablepro.example.com",
        IsProduction: false,
        IsManaged: false,
        OthersAllowed: true);

    private static readonly ServerLicense License = new(
        "lic_01",
        "paid",
        25,
        ["team_library"],
        Now.AddYears(1),
        null,
        ServerLicenseState.Active);

    [Fact]
    public void ANewMachineIsSignedOutAndSaysNothingAboutAnAccount()
    {
        var panel = AccountPanel.For(AccountStatus.SignedOut, signingIn: false);

        Assert.Equal(AccountStage.SignedOut, panel.Stage);
        Assert.Null(panel.Title);
        Assert.Null(panel.Notice);
        Assert.Empty(panel.LimitDevices);
    }

    [Fact]
    public void WaitingForTheBrowserIsItsOwnStage()
    {
        Assert.Equal(AccountStage.SigningIn, AccountPanel.For(AccountStatus.SignedOut, signingIn: true).Stage);
    }

    [Fact]
    public void ASignedInAccountIsNamedByItsNameAndElseItsEmail()
    {
        var named = AccountPanel.For(SignedIn(name: "Ada"), signingIn: false);
        var unnamed = AccountPanel.For(SignedIn(name: " "), signingIn: false);

        Assert.Equal(AccountStage.SignedIn, named.Stage);
        Assert.Equal("Ada", named.Title);
        Assert.Equal("ada@example.com", named.Email);
        Assert.Equal("ada@example.com", unnamed.Title);
        Assert.Null(named.Notice);
    }

    [Fact]
    public void ThePlanIsEachLicensesAndFreeOnlyOnTableProWithNone()
    {
        var licensed = SignedIn(features: ["shared_links", "team_library"]) with
        {
            Licenses = [PlanLicense("starter"), PlanLicense("team"), PlanLicense("team")],
        };
        var none = SignedIn(features: ["shared_links"]);

        var onTablePro = AccountPlan.Of(licensed, onTablePro: true);
        var free = AccountPlan.Of(none, onTablePro: true);

        Assert.Equal(["starter", "team"], onTablePro.Plans);
        Assert.False(onTablePro.IsFree);
        Assert.Empty(free.Plans);
        Assert.True(free.IsFree);
        Assert.Equal(["starter", "team"], AccountPlan.Of(licensed, onTablePro: false).Plans);
    }

    [Fact]
    public void ADevelopmentStackOrCompanyServerWithNoLicenseNamesNoFreePlan()
    {
        // A self-hosted entitlement: the server's features with no license of tablepro.app's.
        var selfHosted = SignedIn(features: ["service_sync", "team_library"]);

        var plan = AccountPlan.Of(selfHosted, onTablePro: false);

        Assert.Empty(plan.Plans);
        Assert.False(plan.IsFree);
    }

    [Fact]
    public void PastTheDeviceLimitOrWithNoEntitlementTheCardNamesNoPlan()
    {
        var limited = SignedIn(problem: new EntitlementProblem.DeviceLimitReached([])) with { Licenses = [PlanLicense("starter")] };
        var unverified = SignedIn() with { EntitlementExpiresAt = null };
        var paid = SignedIn() with { HasPaid = true };
        Assert.False(AccountPlan.Of(paid, onTablePro: true).IsFree);

        foreach (var plan in new[] { AccountPlan.Of(limited, onTablePro: true), AccountPlan.Of(unverified, onTablePro: true) })
        {
            Assert.Empty(plan.Plans);
            Assert.False(plan.IsFree);
        }
    }

    // Signed in, Buy a license is for an account the core says has not paid, once its plan is read.
    [Fact]
    public void OnlyASignedInAccountThatHasNotPaidIsFree()
    {
        Assert.True(AccountPanel.For(SignedIn(), signingIn: false).IsFree);
        Assert.False(AccountPanel.For(SignedIn() with { HasPaid = true }, signingIn: false).IsFree);
        Assert.False(AccountPanel.For(SignedIn() with { EntitlementExpiresAt = null }, signingIn: false).IsFree);
        Assert.False(AccountPanel.For(AccountStatus.SignedOut, signingIn: false).IsFree);
    }

    [Fact]
    public void EachProblemOfASignedInAccountIsANotice()
    {
        var expired = AccountPanel.For(SignedIn(problem: EntitlementProblem.Expired.Instance), signingIn: false);
        var failed = AccountPanel.For(
            SignedIn(problem: new EntitlementProblem.RefreshFailed("account.unreachable")),
            signingIn: false);
        var forgotten = AccountPanel.For(SignedIn(remembered: false), signingIn: false);

        Assert.Equal(new AccountNotice(AccountNoticeKind.Expired), expired.Notice);
        Assert.Equal(new AccountNotice(AccountNoticeKind.RefreshFailed, "account.unreachable"), failed.Notice);
        Assert.Equal(new AccountNotice(AccountNoticeKind.NotRemembered), forgotten.Notice);
    }

    [Fact]
    public void ASignInThatEndedElsewhereSaysWhyUntilTheNextSignIn()
    {
        var removed = AccountPanel.For(AccountStatus.SignedOut with { SignedOutBy = SignOutCause.DeviceRevoked }, false);
        var refused = AccountPanel.For(AccountStatus.SignedOut with { SignedOutBy = SignOutCause.Refused }, false);
        var otherCopy = AccountPanel.For(AccountStatus.SignedOut with { SignedOutBy = SignOutCause.OtherCopy }, false);
        var asked = AccountPanel.For(AccountStatus.SignedOut with { SignedOutBy = SignOutCause.Requested }, false);
        var signingIn = AccountPanel.For(AccountStatus.SignedOut with { SignedOutBy = SignOutCause.DeviceRevoked }, true);

        Assert.Equal(new AccountNotice(AccountNoticeKind.RemovedFromAccount), removed.Notice);
        Assert.Equal(new AccountNotice(AccountNoticeKind.SignInRefused), refused.Notice);
        Assert.Equal(new AccountNotice(AccountNoticeKind.SignedOutElsewhere), otherCopy.Notice);
        Assert.Null(asked.Notice);
        Assert.Null(signingIn.Notice);
    }

    [Fact]
    public void TheDeviceLimitListsThisMachineFirstThenTheMostRecentlySeen()
    {
        var old = Device("old", Now.AddDays(-9));
        var recent = Device("recent", Now.AddDays(-1));
        var here = Device("here", Now.AddDays(-30), thisMachine: true);

        var panel = AccountPanel.For(
            SignedIn(problem: new EntitlementProblem.DeviceLimitReached([old, recent, here])),
            signingIn: false);

        Assert.Equal(new AccountNotice(AccountNoticeKind.DeviceLimitReached), panel.Notice);
        Assert.Equal(["here", "recent", "old"], panel.LimitDevices.Select(device => device.Id));
    }

    [Fact]
    public void ADeviceWithAGoodOfflineFileOrThisMachineCannotBeRemoved()
    {
        Assert.True(AccountDevices.CanRemove(Device("a", Now), Now));
        Assert.False(AccountDevices.CanRemove(Device("b", Now, thisMachine: true), Now));
        Assert.False(AccountDevices.CanRemove(Device("c", Now) with { OfflineUntil = Now.AddDays(3) }, Now));
        Assert.True(AccountDevices.CanRemove(Device("d", Now) with { OfflineUntil = Now.AddDays(-1) }, Now));
    }

    [Fact]
    public void ARemovalThatThrewCountsAsDoneWhenTheDeviceIsNoLongerListed()
    {
        var other = Device("other", Now);

        Assert.Equal(DeviceRemoval.Removed, AccountDevices.Removal(true, null, "gone"));
        Assert.Equal(DeviceRemoval.RemovedNotRefreshed, AccountDevices.Removal(false, [other], "gone"));
        Assert.Equal(DeviceRemoval.NotRemoved, AccountDevices.Removal(false, [other, Device("gone", Now)], "gone"));
        Assert.Equal(DeviceRemoval.NotRemoved, AccountDevices.Removal(false, null, "gone"));
    }

    [Fact]
    public void TheDeviceLimitDialogStaysOnlyWhileTheLicenseIsPastItsLimit()
    {
        Assert.True(AccountDevices.PastLimit(SignedIn(problem: new EntitlementProblem.DeviceLimitReached([]))));
        Assert.False(AccountDevices.PastLimit(SignedIn()));
        Assert.False(AccountDevices.PastLimit(SignedIn(problem: EntitlementProblem.Expired.Instance)));
    }

    [Fact]
    public void AnOfflineFileIsNotASignIn()
    {
        var panel = AccountPanel.For(
            SignedIn(problem: EntitlementProblem.Expired.Instance) with { State = AccountState.Offline },
            signingIn: false);

        Assert.Equal(AccountStage.Offline, panel.Stage);
        Assert.Null(panel.Notice);
    }

    [Fact]
    public void SignedOutOnTableProTheCompanyServerIsOfferedAndNoServerIsNamed()
    {
        var panel = AccountServerPanel.For(Production, AccountStage.SignedOut, developmentStack: false, license: null);

        Assert.True(panel.OffersCompanyServer);
        Assert.False(panel.OffersTableProServer);
        Assert.False(panel.IsCompany);
        Assert.False(panel.ShowsServer);
        Assert.True(panel.ShowsPlan);
    }

    [Fact]
    public void ACompanyServerIsNamedByItsHostWithItsLicenseAndNoPlan()
    {
        var panel = AccountServerPanel.For(Company, AccountStage.SignedIn, developmentStack: false, license: License);

        Assert.True(panel.IsCompany);
        Assert.True(panel.ShowsServer);
        Assert.False(panel.ShowsPlan);
        Assert.Equal("tablepro.example.com", panel.Host);
        Assert.Equal(License, panel.License);
        Assert.False(panel.OffersCompanyServer);
        Assert.False(panel.OffersTableProServer);
    }

    [Fact]
    public void SignedOutOfACompanyServerTableProIsOfferedInstead()
    {
        var panel = AccountServerPanel.For(Company, AccountStage.SignedOut, developmentStack: false, license: null);

        Assert.True(panel.OffersTableProServer);
        Assert.False(panel.OffersCompanyServer);
    }

    [Theory]
    [InlineData(AccountStage.SigningIn)]
    [InlineData(AccountStage.SignedIn)]
    [InlineData(AccountStage.Offline)]
    [InlineData(AccountStage.Unavailable)]
    public void AnotherServerIsPickedOnlyWhileSignedOut(AccountStage stage)
    {
        var production = AccountServerPanel.For(Production, stage, developmentStack: false, license: null);
        var company = AccountServerPanel.For(Company, stage, developmentStack: false, license: null);

        Assert.False(production.OffersCompanyServer);
        Assert.False(company.OffersTableProServer);
    }

    [Fact]
    public void AServerTheOrganizationHoldsTheAppToOffersNoOther()
    {
        var held = Company with { IsManaged = true, OthersAllowed = false };

        var panel = AccountServerPanel.For(held, AccountStage.SignedOut, developmentStack: false, license: null);
        var production = AccountServerPanel.For(
            Production with { OthersAllowed = false },
            AccountStage.SignedOut,
            developmentStack: false,
            license: null);

        Assert.True(panel.IsManaged);
        Assert.True(panel.ShowsServer);
        Assert.False(panel.OffersTableProServer);
        Assert.False(production.OffersCompanyServer);
    }

    [Fact]
    public void ADevelopmentStackReadsAsTableProsOwnServer()
    {
        var stack = new AccountServer(
            new Uri("http://localhost:8080"),
            new Uri("http://account.localhost:8080"),
            "localhost",
            IsProduction: false,
            IsManaged: false,
            OthersAllowed: false);

        var panel = AccountServerPanel.For(stack, AccountStage.SignedIn, developmentStack: true, license: License);

        Assert.False(panel.IsCompany);
        Assert.False(panel.ShowsServer);
        Assert.True(panel.ShowsPlan);
        Assert.False(panel.OnTablePro);
        Assert.True(AccountServerPanel.For(Production, AccountStage.SignedIn, developmentStack: false, license: null).OnTablePro);
        Assert.Null(panel.License);
        Assert.False(AccountServerPanel.For(stack, AccountStage.SignedOut, developmentStack: true, license: null).OffersCompanyServer);
    }

    [Fact]
    public void AnAccountThatDidNotOpenNamesNoServer()
    {
        var panel = AccountServerPanel.For(null, AccountStage.Unavailable, developmentStack: false, license: null);

        Assert.Equal(AccountServerPanel.None, panel);
        Assert.False(panel.ShowsServer);
        Assert.True(panel.ShowsPlan);
    }

    private static AccountStatus SignedIn(
        string? name = "Ada",
        IReadOnlyList<string>? features = null,
        EntitlementProblem? problem = null,
        bool remembered = true) =>
        new(
            AccountState.SignedIn,
            "acc_01",
            "ada@example.com",
            name,
            features ?? [],
            [],
            Now.AddDays(14),
            problem,
            remembered);

    private static AccountLicense PlanLicense(string plan) =>
        new("lic_" + plan, plan, "yearly", "subscription", "active", null, null, null);

    private static AccountDevice Device(string id, DateTimeOffset seen, bool thisMachine = false) =>
        new(id, "windows", id, "1.0.0", "Windows 11", seen, null, null, thisMachine);
}
