using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ApprovalRequestNoticeTests
{
    private static readonly DateTimeOffset Asked = new(2026, 11, 30, 9, 0, 0, TimeSpan.Zero);

    private readonly FakeKeyFlows _keys = new();
    private readonly RecordingSurfaces _surfaces = new();
    private DateTimeOffset _now = Asked;

    private static ApprovalRequest Request(string id) =>
        new(id, $"row-{id}", "Windows PC", "windows", Asked, Asked.AddMinutes(10));

    private Task<IKeyFlows> Flows() => Task.FromResult<IKeyFlows>(_keys);

    private ApprovalRequestNotices Notices() => new(Flows, _surfaces, () => _now);

    [Fact]
    public async Task ANewRequestOutOfSightNotifiesOnce()
    {
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();

        await notices.ReadAsync();
        await notices.ReadAsync();

        Assert.Equal(["REQ-1"], _surfaces.Notified);
        Assert.Empty(_surfaces.Prompted);
        Assert.Equal(Asked.AddMinutes(10), notices.NextExpiry);
    }

    [Fact]
    public async Task ARequestApprovedRefusedOrTakenElsewhereClearsItsNotice()
    {
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();
        await notices.ReadAsync();

        _keys.Requests = [];
        await notices.ReadAsync();

        Assert.Equal(["REQ-1"], _surfaces.Withdrawn);
        Assert.Empty(notices.Open);
        Assert.Null(notices.NextExpiry);
    }

    [Fact]
    public async Task ARequestPastItsExpiryClearsThoughTheCoreStillListsIt()
    {
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();
        await notices.ReadAsync();

        _now = Asked.AddMinutes(10);
        await notices.ReadAsync();

        Assert.Equal(["REQ-1"], _surfaces.Withdrawn);
        Assert.Single(_surfaces.Notified);
    }

    [Fact]
    public async Task ARequestPastItsExpiryClearsAtItsExpiryWithNoRead()
    {
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();
        await notices.ReadAsync();

        _now = Asked.AddMinutes(10);
        notices.ExpireDue();

        Assert.Equal(["REQ-1"], _surfaces.Withdrawn);
        Assert.Null(notices.NextExpiry);
    }

    [Fact]
    public async Task TwoRequestsInFrontShowTheBarOneAtATime()
    {
        _surfaces.IsInFront = true;
        _keys.Requests = [Request("REQ-OLD") with { RequestedAt = Asked.AddMinutes(-1) }, Request("REQ-NEW")];
        var notices = Notices();
        await notices.ReadAsync();
        var first = _surfaces.Prompted.ToList();

        _surfaces.Showing = null;
        await notices.ReadAsync();

        Assert.Equal(["REQ-NEW"], first);
        Assert.Equal(["REQ-NEW", "REQ-OLD"], _surfaces.Prompted);
    }

    [Fact]
    public async Task ANotificationAnEarlierRunLeftFollowsTheListAndIsNeverPostedTwice()
    {
        _surfaces.LeftByEarlierRun = ["REQ-1", "REQ-GONE"];
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();

        await notices.ReadAsync();

        Assert.Empty(_surfaces.Notified);
        Assert.Equal(["REQ-GONE"], _surfaces.Withdrawn);
    }

    [Fact]
    public async Task AComputerWaitingForItsOwnApprovalTellsNothingAndReadsNoRequests()
    {
        _keys.State = new KeyState.NeedsApproval("REQ-OWN");
        _keys.Requests = [Request("REQ-OWN")];
        var notices = Notices();

        await notices.ReadAsync();

        Assert.Empty(_surfaces.Notified);
        Assert.Empty(_surfaces.Prompted);
        Assert.DoesNotContain("requests", _keys.Calls);
    }

    [Fact]
    public async Task InFrontARequestShowsTheBarOnceInsteadOfNotifying()
    {
        _surfaces.IsInFront = true;
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();

        await notices.ReadAsync();
        await notices.ReadAsync();

        Assert.Equal(["REQ-1"], _surfaces.Prompted);
        Assert.Empty(_surfaces.Notified);
    }

    [Fact]
    public async Task WithNotificationsOffARequestWaitsForTheBarUntilTheAppComesToTheFront()
    {
        _surfaces.NotificationsOn = false;
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();
        await notices.ReadAsync();
        var away = _surfaces.Prompted.Count;

        _surfaces.IsInFront = true;
        await notices.ReadAsync();
        await notices.ReadAsync();

        Assert.Equal(0, away);
        Assert.Empty(_surfaces.Notified);
        Assert.Equal(["REQ-1"], _surfaces.Prompted);
    }

    [Fact]
    public async Task ARequestTheKeysPageShowsIsSeenThereAndToldNowhereElse()
    {
        _surfaces.IsInFront = true;
        _surfaces.ShowsRequests = true;
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();
        await notices.ReadAsync();

        _surfaces.ShowsRequests = false;
        _surfaces.IsInFront = false;
        await notices.ReadAsync();

        Assert.Empty(_surfaces.Prompted);
        Assert.Empty(_surfaces.Notified);
    }

    [Fact]
    public async Task ANotificationWindowsDidNotShowIsToldByTheBarOnceTheAppIsInFront()
    {
        _surfaces.Shows = false;
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();
        await notices.ReadAsync();

        _surfaces.IsInFront = true;
        await notices.ReadAsync();

        Assert.Equal(["REQ-1"], _surfaces.Prompted);
    }

    [Fact]
    public async Task ASignInChangeWithdrawsTheRequestsOfTheAccountBefore()
    {
        _keys.Requests = [Request("REQ-1")];
        var notices = Notices();
        await notices.ReadAsync();

        notices.ForgetAccount();

        Assert.Equal(["REQ-1"], _surfaces.Withdrawn);
        Assert.Empty(notices.Open);
    }

    [Fact]
    public async Task ANoticesApproveOpensThatRequestOnceTheKeysPageListsIt()
    {
        _keys.Requests = [Request("REQ-1")];
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        page.Review("REQ-1");
        await page.ReloadAsync();
        var listed = page.TakeReview();
        var again = page.TakeReview();

        Assert.Equal(Request("REQ-1"), listed);
        Assert.Null(again);
    }

    [Fact]
    public async Task ANoticesApproveForARequestThatEndedOpensNothing()
    {
        _keys.Requests = [Request("REQ-1")];
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        await page.ReloadAsync();

        page.Review("REQ-GONE");
        var taken = page.TakeReview();

        Assert.Null(taken);
        Assert.Null(page.PendingReview);
    }

    private sealed class RecordingSurfaces : IApprovalRequestSurfaces
    {
        public bool IsInFront { get; set; }

        public bool ShowsRequests { get; set; }

        public bool NotificationsOn { get; set; } = true;

        // False when Windows shows nothing, as with its notifications off for the app.
        public bool Shows { get; set; } = true;

        public List<string> Notified { get; } = [];

        public List<string> Prompted { get; } = [];

        public List<string> Withdrawn { get; } = [];

        // The request the bar shows, as it shows one at a time.
        public string? Showing { get; set; }

        public IReadOnlyList<string> LeftByEarlierRun { get; set; } = [];

        public bool Notify(ApprovalRequest request)
        {
            if (Shows)
            {
                Notified.Add(request.Request);
            }

            return Shows;
        }

        public bool Prompt(ApprovalRequest request)
        {
            if (Showing is not null)
            {
                return false;
            }

            Showing = request.Request;
            Prompted.Add(request.Request);
            return true;
        }

        public void Withdraw(string request)
        {
            Withdrawn.Add(request);
            if (Showing == request)
            {
                Showing = null;
            }
        }

        public Task<IReadOnlyList<string>> GetShownAsync() => Task.FromResult(LeftByEarlierRun);
    }
}
