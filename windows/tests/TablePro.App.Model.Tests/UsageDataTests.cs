using System.Net;
using System.Text.Json.Nodes;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class UsageDataTests : IDisposable
{
    private const string Account = "acct_01k8d6wk00f8xsr79e7x052rkk";

    private readonly string _folder = Directory.CreateTempSubdirectory("tablepro-usage").FullName;
    private readonly PostHog _postHog = new();
    private readonly Clock _clock = new();

    public void Dispose()
    {
        _postHog.Dispose();
        Directory.Delete(_folder, recursive: true);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("  ")]
    public void ABuildWithoutAKeyHasNoUsageDataAndWritesNoFile(string? key)
    {
        Assert.Null(UsageData.Create(Setup(key), _postHog, _clock));
        Assert.Empty(Directory.GetFiles(_folder));
    }

    [Fact]
    public async Task AnAnonymousEventMakesNoPersonAndNamesTheAppAndTheSystem()
    {
        var usage = Start();

        usage.UpgradeClicked("app-settings");

        var sent = Assert.Single(await SentAsync(usage));
        Assert.Equal("upgrade_clicked", sent.Name);
        Assert.Equal(AnonymousId(), sent.DistinctId);
        Assert.Equal("phc_test", (string?)sent.Body["api_key"]);
        Assert.Equal("2026-12-25T03:00:00.0000000Z", (string?)sent.Body["timestamp"]);
        Assert.Equal(
            new JsonObject
            {
                ["source"] = "app-settings",
                ["$process_person_profile"] = false,
                ["$lib"] = "tablepro-windows",
                ["$lib_version"] = "0.2.0",
                ["$app_version"] = "0.2.0",
                ["$os"] = "Windows",
                ["$os_version"] = "Windows 10.0.26100",
            }.ToJsonString(),
            sent.Properties.ToJsonString());
        Assert.Equal("https://eu.i.posthog.com/i/v0/e/", _postHog.Address);
    }

    [Fact]
    public async Task AppOpenedGoesOnceALocalDayWithTheTypesOfTheOpenConnections()
    {
        var usage = Start();
        usage.AppOpened(["postgres", "mssql", "postgres"]);
        usage.AppOpened(["postgres"]);
        _clock.Now = _clock.Now.AddDays(1);
        usage.AppOpened([]);

        var sent = await SentAsync(usage);

        Assert.Equal(["app_opened", "app_opened"], sent.Select(each => each.Name));
        Assert.Equal("""["PostgreSQL","SQL Server"]""", sent[0].Properties["database_types"]!.ToJsonString());
        Assert.Equal(3, (int?)sent[0].Properties["connection_count"]);
        Assert.Equal("[]", sent[1].Properties["database_types"]!.ToJsonString());

        var again = Start();
        again.AppOpened(["postgres"]);
        Assert.Equal(2, (await SentAsync(again)).Count);
    }

    [Fact]
    public async Task TheFirstConnectionAndQueryGoOncePerInstall()
    {
        var usage = Start();
        usage.ConnectionAttempted("mysql");
        usage.ConnectionSucceeded("mysql");
        usage.QueryExecuted("hana");
        usage.QueryExecuted("sqlite");
        await usage.DisposeAsync();
        var again = Start();
        again.ConnectionAttempted("redis");

        var sent = await SentAsync(again);

        Assert.Equal(
            [
                ("connection_attempted", "MySQL"),
                ("connection_succeeded", "MySQL"),
                ("first_query_executed", "SAP HANA"),
            ],
            sent.Select(each => (each.Name, (string?)each.Properties["database_type"])));
    }

    // As on macOS: a first connection made while sharing is off is not told about later.
    [Fact]
    public async Task AFirstMadeWhileSharingIsOffIsNeverSent()
    {
        var usage = Start(sharing: false);
        usage.ConnectionAttempted("mysql");
        usage.AppOpened(["mysql"]);
        usage.SetSharing(true);
        usage.ConnectionAttempted("mysql");
        usage.AppOpened(["mysql"]);

        Assert.Equal(["app_opened"], (await SentAsync(usage)).Select(each => each.Name));
    }

    [Fact]
    public async Task ASignInIsIdentifiedOnceARunAndItsEventsGoAsTheAccount()
    {
        var usage = Start();
        var anonymous = AnonymousId();
        usage.FollowAccount(AccountStatus.SignedOut, isProduction: true);
        usage.FollowAccount(SignedIn(Account), isProduction: true);
        usage.SignedIn();
        usage.FollowAccount(SignedIn(Account), isProduction: true);

        var sent = await SentAsync(usage);

        Assert.Equal(["$identify", "signed_in"], sent.Select(each => each.Name));
        Assert.All(sent, each => Assert.Equal(Account, each.DistinctId));
        Assert.Equal(anonymous, (string?)sent[0].Properties["$anon_distinct_id"]);
        Assert.Equal(
            """{"app_version":"0.2.0","os_version":"Windows 10.0.26100","architecture":"x86_64","locale":"vi-VN"}""",
            sent[0].Properties["$set"]!.ToJsonString());
        Assert.Equal("interactive", (string?)sent[1].Properties["method"]);
        Assert.False(sent[1].Properties.ContainsKey("$process_person_profile"));
    }

    [Fact]
    public async Task TheNextLaunchKeepsTheAccountUntilItHasRestored()
    {
        var first = Start();
        first.FollowAccount(SignedIn(Account), isProduction: true);
        await first.DisposeAsync();
        var second = Start();
        second.UpgradeClicked("app-ask");
        second.FollowAccount(AccountStatus.SignedOut, isProduction: true);
        second.UpgradeClicked("app-ask");

        var sent = await SentAsync(second);

        Assert.Equal(["$identify", "upgrade_clicked", "upgrade_clicked"], sent.Select(each => each.Name));
        Assert.Equal(Account, sent[1].DistinctId);
        Assert.Equal(AnonymousId(), sent[2].DistinctId);
        Assert.NotEqual((string?)sent[0].Properties["$anon_distinct_id"], sent[2].DistinctId);
    }

    [Theory]
    [InlineData(SignOutCause.Requested, true)]
    [InlineData(SignOutCause.Refused, false)]
    [InlineData(SignOutCause.DeviceRevoked, false)]
    [InlineData(SignOutCause.ServerChanged, false)]
    [InlineData(SignOutCause.OtherCopy, false)]
    public async Task OnlyThePersonsOwnSignOutIsSentAsTheAccountAndEverySignOutResets(SignOutCause cause, bool told)
    {
        var usage = Start();
        var anonymous = AnonymousId();
        usage.FollowAccount(SignedIn(Account), isProduction: true);
        var ended = AccountStatus.SignedOut with { SignedOutBy = cause };
        usage.FollowAccount(ended, isProduction: true);
        usage.FollowAccount(ended, isProduction: true);
        usage.UpgradeClicked("app-ask");

        var sent = await SentAsync(usage);

        string[] expected = told ? ["$identify", "signed_out", "upgrade_clicked"] : ["$identify", "upgrade_clicked"];
        Assert.Equal(expected, sent.Select(each => each.Name));
        Assert.All(sent.SkipLast(1), each => Assert.Equal(Account, each.DistinctId));
        Assert.NotEqual(Account, sent[^1].DistinctId);
        Assert.NotEqual(anonymous, sent[^1].DistinctId);
    }

    [Fact]
    public async Task AnAccountOnACompanyServerIsNeverAPerson()
    {
        var usage = Start();
        usage.FollowAccount(SignedIn(Account), isProduction: false);
        usage.SignedIn();
        usage.FollowAccount(AccountStatus.SignedOut with { SignedOutBy = SignOutCause.Requested }, isProduction: false);

        var sent = await SentAsync(usage);

        Assert.Equal(["signed_in", "signed_out"], sent.Select(each => each.Name));
        Assert.All(sent, each => Assert.Equal(AnonymousId(), each.DistinctId));
        Assert.All(sent, each => Assert.DoesNotContain(Account, each.Body.ToJsonString(), StringComparison.Ordinal));
    }

    // Over the device limit the server names no account until a device is removed.
    [Fact]
    public async Task ASignInTheServerHasNotNamedKeepsTheIdentity()
    {
        var first = Start();
        first.FollowAccount(SignedIn(Account), isProduction: true);
        await first.DisposeAsync();
        var second = Start();
        second.FollowAccount(SignedIn(null), isProduction: true);
        second.UpgradeClicked("app-ask");

        Assert.Equal(Account, (await SentAsync(second))[^1].DistinctId);
    }

    [Fact]
    public async Task TurningSharingOffDropsWhatWaitsEvenOnceItIsOnAgain()
    {
        var usage = Start();
        _postHog.Hold();
        usage.UpgradeClicked("on-the-wire");
        await _postHog.Reached;
        usage.FollowAccount(SignedIn(Account), isProduction: true);
        usage.UpgradeClicked("waiting");
        usage.SetSharing(false);
        usage.UpgradeClicked("off");
        usage.SetSharing(true);
        usage.UpgradeClicked("on-again");
        _postHog.Release();

        var sent = await SentAsync(usage);

        Assert.Equal(["upgrade_clicked", "$identify", "upgrade_clicked"], sent.Select(each => each.Name));
        Assert.Equal("on-again", (string?)sent[^1].Properties["source"]);
    }

    // The reset waits for sharing to be on, since nothing may be sent or changed at PostHog before.
    [Fact]
    public async Task ASignOutWhileSharingIsOffResetsOnceItIsOn()
    {
        var usage = Start();
        usage.FollowAccount(SignedIn(Account), isProduction: true);
        usage.SignedIn();
        await _postHog.CountAsync(2);
        usage.SetSharing(false);
        usage.FollowAccount(AccountStatus.SignedOut with { SignedOutBy = SignOutCause.Requested }, isProduction: true);
        usage.SetSharing(true);
        usage.UpgradeClicked("app-ask");

        var sent = await SentAsync(usage);

        Assert.Equal(["$identify", "signed_in", "upgrade_clicked"], sent.Select(each => each.Name));
        Assert.Equal(AnonymousId(), sent[^1].DistinctId);
    }

    [Fact]
    public async Task AGateIsToldOncePerFeatureAndRun()
    {
        var usage = Start();
        usage.FeatureGateShown("service_sync", FeatureAccess.SignedOut);
        usage.FeatureGateShown("service_sync", FeatureAccess.Expired);
        usage.FeatureGateShown("team_library", FeatureAccess.NotIncluded);

        Assert.Equal(
            [("service_sync", "signed_out"), ("team_library", "not_included")],
            (await SentAsync(usage)).Select(each =>
                ((string?)each.Properties["feature"], (string?)each.Properties["reason"])));
    }

    [Fact]
    public async Task AnEventPostHogCannotTakeIsLostAndTheNextOneStillGoes()
    {
        var usage = Start();
        _postHog.FailNext = true;
        usage.SupportAskShown();
        usage.SupportAskAnswered("not_now");

        var sent = await SentAsync(usage);

        Assert.Equal("not_now", (string?)Assert.Single(sent).Properties["answer"]);
    }

    [Fact]
    public async Task QuittingDoesNotWaitForARequestThatHangs()
    {
        var usage = Start();
        _postHog.Hold();
        usage.SupportAskShown();
        await _postHog.Reached;

        await usage.DisposeAsync().AsTask().WaitAsync(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken);

        _postHog.Release();
    }

    [Theory]
    [InlineData("")]
    [InlineData("{")]
    [InlineData("""{"anonymousId":null,"sentOnce":null}""")]
    public async Task AStateFileThatDoesNotReadStartsANewOne(string text)
    {
        await File.WriteAllTextAsync(StateFile, text, TestContext.Current.CancellationToken);
        var usage = Start();
        usage.ConnectionAttempted("sqlite");

        Assert.True(Guid.TryParse(Assert.Single(await SentAsync(usage)).DistinctId, out _));
    }

    private string StateFile => Path.Combine(_folder, "telemetry.json");

    private UsageDataSetup Setup(string? key) =>
        new(key, StateFile, new UsagePerson("0.2.0", "Windows 10.0.26100", "x86_64", "vi-VN"));

    private UsageData Start(bool sharing = true)
    {
        var usage = UsageData.Create(Setup(" phc_test\n"), _postHog, _clock)!;
        usage.SetSharing(sharing);
        return usage;
    }

    private string AnonymousId() => (string)JsonNode.Parse(File.ReadAllText(StateFile))!["anonymousId"]!;

    private static AccountStatus SignedIn(string? account) =>
        AccountStatus.SignedOut with { State = AccountState.SignedIn, AccountId = account };

    private async Task<IReadOnlyList<Sent>> SentAsync(UsageData usage)
    {
        await usage.DisposeAsync();
        return _postHog.Sent;
    }

    private sealed record Sent(JsonObject Body)
    {
        public string Name => (string)Body["event"]!;

        public string DistinctId => (string)Body["distinct_id"]!;

        public JsonObject Properties => Body["properties"]!.AsObject();
    }

    private sealed class Clock : TimeProvider
    {
        public DateTimeOffset Now { get; set; } = new(2026, 12, 25, 3, 0, 0, TimeSpan.Zero);

        public override TimeZoneInfo LocalTimeZone => TimeZoneInfo.Utc;

        public override DateTimeOffset GetUtcNow() => Now;
    }

    private sealed class PostHog : HttpMessageHandler
    {
        private readonly Lock _lock = new();
        private readonly List<Sent> _sent = [];
        private readonly TaskCompletionSource _reached = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly SemaphoreSlim _received = new(0);
        private TaskCompletionSource? _held;

        public string? Address { get; private set; }

        public bool FailNext { get; set; }

        public Task Reached => _reached.Task;

        public IReadOnlyList<Sent> Sent
        {
            get
            {
                lock (_lock)
                {
                    return [.. _sent];
                }
            }
        }

        public void Hold() => _held = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        public void Release() => _held?.TrySetResult();

        public async Task CountAsync(int count)
        {
            for (var each = 0; each < count; each++)
            {
                await _received.WaitAsync(TestContext.Current.CancellationToken);
            }
        }

        protected override async Task<HttpResponseMessage> SendAsync(
            HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Address = request.RequestUri?.ToString();
            var body = JsonNode.Parse(await request.Content!.ReadAsStringAsync(cancellationToken))!.AsObject();
            _reached.TrySetResult();
            if (_held is { } held)
            {
                await held.Task.WaitAsync(cancellationToken);
            }

            if (FailNext)
            {
                FailNext = false;
                throw new HttpRequestException("offline");
            }

            lock (_lock)
            {
                _sent.Add(new Sent(body));
            }

            _received.Release();
            return new HttpResponseMessage(HttpStatusCode.OK);
        }

        protected override void Dispose(bool disposing)
        {
            _received.Dispose();
            base.Dispose(disposing);
        }
    }
}
