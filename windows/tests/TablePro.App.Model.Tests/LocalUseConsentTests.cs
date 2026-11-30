using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class LocalUseConsentTests : IDisposable
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";
    private const string ShopId = "0191a1b2-0000-7000-8000-0000000000aa";

    private static readonly LocalUse Agent = new LocalUse.SshAgent("bastion", 22);
    private static readonly LocalUse Keys = new LocalUse.SshDefaultKeys("bastion", 22);

    private readonly string _folder = Path.Combine(Path.GetTempPath(), "tablepro-local-use-" + Guid.NewGuid().ToString("N"));
    private readonly List<LocalUseQuestion> _asked = [];

    private string File => Path.Combine(_folder, "local-use-approvals.json");

    public void Dispose()
    {
        if (Directory.Exists(_folder))
        {
            Directory.Delete(_folder, recursive: true);
        }
    }

    private static TeamConnectionRow Row(string host = "db.internal") =>
        new(Team, ShopId.ToUpperInvariant(), TeamCopies.Copy(ShopId, "Shop", host), true, null, null);

    private Func<LocalUseQuestion, Task<LocalUseAnswer>> Answer(LocalUseAnswer answer) => question =>
    {
        _asked.Add(question);
        return Task.FromResult(answer);
    };

    private LocalUseConsent Consent() => new(new LocalUseApprovals(File));

    [Fact]
    public async Task ARowThatUsesNothingHereConnectsWithNoQuestion()
    {
        var refusal = await Consent().CheckAsync(Row(), () => [], byPerson: false, Answer(LocalUseAnswer.Cancel));

        Assert.Null(refusal);
        Assert.Empty(_asked);
    }

    [Fact]
    public async Task ConnectApprovesTheUsesAtThatDestinationOnceForTheNextConnect()
    {
        var first = await Consent().CheckAsync(Row(), () => [Agent, Keys], byPerson: true, Answer(LocalUseAnswer.Connect));
        var again = await Consent().CheckAsync(Row(), () => [Keys, Agent], byPerson: false, Answer(LocalUseAnswer.Cancel));

        Assert.Null(first);
        Assert.Null(again);
        var question = Assert.Single(_asked);
        Assert.Equal("Shop", question.Connection.Name);
        Assert.Equal([Agent, Keys], question.Uses);
    }

    [Fact]
    public async Task CancelApprovesNothing()
    {
        var consent = Consent();

        var refusal = await consent.CheckAsync(Row(), () => [Agent], byPerson: true, Answer(LocalUseAnswer.Cancel));
        var restored = await consent.CheckAsync(Row(), () => [Agent], byPerson: false, Answer(LocalUseAnswer.Connect));

        Assert.Same(LocalUseConsent.Declined, refusal);
        Assert.Same(LocalUseConsent.NeedsPerson, restored);
        Assert.False(System.IO.File.Exists(File));
    }

    // A restore, a reconnect or another caller never asks: the person connects again to review the sign-in.
    [Fact]
    public async Task AConnectThePersonDidNotStartRefusesAnUnapprovedRowWithoutAsking()
    {
        var refusal = await Consent().CheckAsync(Row(), () => [Agent], byPerson: false, Answer(LocalUseAnswer.Connect));

        Assert.Same(LocalUseConsent.NeedsPerson, refusal);
        Assert.Empty(_asked);
    }

    [Fact]
    public async Task ANewUseOrAnotherServerAsksAgain()
    {
        await Consent().CheckAsync(Row(), () => [Agent], byPerson: true, Answer(LocalUseAnswer.Connect));

        var more = await Consent().CheckAsync(Row(), () => [Agent, Keys], byPerson: false, Answer(LocalUseAnswer.Connect));
        var moved = await Consent().CheckAsync(Row("elsewhere.example"), () => [Agent], byPerson: false, Answer(LocalUseAnswer.Connect));

        Assert.Same(LocalUseConsent.NeedsPerson, more);
        Assert.Same(LocalUseConsent.NeedsPerson, moved);
    }

    // What the person approves is what they read: a use that changed while the question was open is asked about.
    [Fact]
    public async Task UsesThatChangedWhileTheQuestionWasOpenAreAskedAgain()
    {
        var reads = new Queue<IReadOnlyList<LocalUse>>([[Agent], [Agent, Keys], [Agent, Keys], [Agent, Keys]]);

        var refusal = await Consent().CheckAsync(Row(), reads.Dequeue, byPerson: true, Answer(LocalUseAnswer.Connect));

        Assert.Null(refusal);
        Assert.Equal<IReadOnlyList<LocalUse>>([[Agent], [Agent, Keys]], [.. _asked.Select(question => question.Uses)]);
    }

    [Fact]
    public async Task ARowTheTeamNoLongerListsLosesItsApprovals()
    {
        var approvals = new LocalUseApprovals(File);
        await new LocalUseConsent(approvals).CheckAsync(Row(), () => [Agent], byPerson: true, Answer(LocalUseAnswer.Connect));

        approvals.Retain(["0191a1b2-0000-7000-8000-0000000000bb"]);

        Assert.False(new LocalUseApprovals(File).IsApproved(ShopId, TeamConnections.Destination(Row()), [Agent]));
    }

    [Fact]
    public async Task ADamagedFileApprovesNothingAndTheNextApprovalReplacesIt()
    {
        Directory.CreateDirectory(_folder);
        await System.IO.File.WriteAllTextAsync(File, "{ not json", TestContext.Current.CancellationToken);

        var restored = await Consent().CheckAsync(Row(), () => [Agent], byPerson: false, Answer(LocalUseAnswer.Connect));
        var approved = await Consent().CheckAsync(Row(), () => [Agent], byPerson: true, Answer(LocalUseAnswer.Connect));

        Assert.Same(LocalUseConsent.NeedsPerson, restored);
        Assert.Null(approved);
        Assert.True(new LocalUseApprovals(File).IsApproved(ShopId, TeamConnections.Destination(Row()), [Agent]));
    }
}
