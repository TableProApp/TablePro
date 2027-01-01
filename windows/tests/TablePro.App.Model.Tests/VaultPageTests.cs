using TablePro.Interop;
using static TablePro.App.Model.Tests.VaultFixture;

namespace TablePro.App.Model.Tests;

// One vault's page, over the scripted calls.
public sealed class VaultPageTests
{
    private readonly FakeTeamCalls _calls = new()
    {
        Keys = new TeamKeys(Shop, "Shop", 1, TeamKeyState.Ok, null, false, true, [], []) { RosterKnown = true, HoldersKnown = true },
        VaultKey = new VaultKey.Held(null),
    };

    private int _unsent;

    private async Task<VaultPageModel> OpenAsync(TeamVault vault, bool paused = false, StepUpRetry? stepUp = null)
    {
        _calls.Vaults = List(vault);
        Task<ITeamCalls> Calls() => Task.FromResult<ITeamCalls>(_calls);
        var vaults = new TeamVaultsModel(Calls);
        vaults.Follow([Scope(Team, paused: paused), Scope(Shop, Team, paused)]);
        var page = new VaultPageModel(
            new VaultTeam(Team, "Acme"),
            vault.Id,
            vaults,
            Calls,
            stepUp ?? new StepUpRetry(_ => Task.CompletedTask),
            () => _unsent);
        await page.LoadAsync();
        return page;
    }

    private string[] Changes => [.. _calls.Calls.Where(call => call.Split(' ')[0]
        is "put-person" or "remove-person" or "rename-vault" or "delete-vault" or "request-key" or "removal-risk")];

    [Theory]
    [InlineData(TeamRole.Owner, true, true, false)]
    [InlineData(TeamRole.Admin, true, true, true)]
    [InlineData(TeamRole.Editor, false, false, true)]
    [InlineData(TeamRole.Member, false, false, true)]
    public async Task ARoleDecidesWhatThePageOffers(TeamRole role, bool changes, bool removes, bool leaves)
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(role, more: ben));

        Assert.Equal(changes, page.TakesChanges);
        Assert.Equal(changes, page.CanChangeRole(ben));
        Assert.Equal(removes, page.CanRemove(ben));
        Assert.Equal(leaves, page.CanLeave);
        Assert.False(page.CanRemove(Member(Me, role)));
        Assert.False(page.CanChangeRole(Member(Me, role)));
        Assert.False(page.CanRemove(Member(Ana, TeamRole.Owner)));
    }

    [Fact]
    public async Task AnAdminOfTheTeamWhoIsNotInTheVaultOnlyLooks()
    {
        var ben = Member(Ben, TeamRole.Admin);
        var page = await OpenAsync(Vault(null, more: ben));

        Assert.Equal(2, page.Vault?.People.Count);
        Assert.Null(page.Keys);
        Assert.Null(page.Note);
        Assert.False(page.TakesChanges || page.CanRemove(ben) || page.CanLeave);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("vault-key", StringComparison.Ordinal));
    }

    [Fact]
    public async Task AnEndedPlanLetsPeopleLeaveAndTakesNoOtherChange()
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(more: ben), paused: true);

        Assert.True(page.IsPaused);
        Assert.False(page.TakesChanges || page.CanChangeRole(ben) || page.CanRename("Other"));
        Assert.True(page.CanRemove(ben) && page.CanLeave);
    }

    [Fact]
    public async Task ASeatlessPersonSeesNoNoteAboutTheKeyAndChangesNothing()
    {
        _calls.VaultKey = new VaultKey.NoKey(Me);
        var vault = Vault();
        var page = await OpenAsync(vault with { People = [Member(Me, TeamRole.Admin, seat: false)] });

        Assert.False(page.HasSeat || page.TakesChanges);
        Assert.Null(page.Note);
    }

    [Fact]
    public async Task AFirstVaultsRolesChangeInTheTeamAndPeopleComeInWithThem()
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(id: Team, name: "Everyone", more: ben));
        Assert.False(page.CanChangeRole(ben));

        var draft = new VaultDraft(usesTeamRoles: true);
        draft.Add(draft.Choices(page.Candidates));

        Assert.Equal([new VaultDraftEntry(Cleo, TeamRole.Member)], draft.Entries);
    }

    [Fact]
    public async Task ARoleChangeGoesOutOnceAndTheListIsReadAgain()
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(more: ben));

        Assert.False(await page.SetRoleAsync(ben, TeamRole.Editor));
        _calls.VaultChanges = () => _calls.Vaults = List(Vault(more: Member(Ben, TeamRole.Admin)));
        Assert.True(await page.SetRoleAsync(ben, TeamRole.Admin));

        Assert.Equal([$"put-person {Shop} ben Admin"], Changes);
        Assert.Equal(TeamRole.Admin, page.Vault?.People[^1].Role);
    }

    [Fact]
    public async Task ARefusedChangeSaysWhoItWasAbout()
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(more: ben));
        _calls.Refuses["ben"] = SyncErrors.Of("sync.person_needs_seat");

        Assert.False(await page.SetRoleAsync(ben, TeamRole.Admin));

        Assert.Equal(VaultWork.ChangingRole, page.Failure?.Work);
        Assert.Equal(Ben, page.Failure?.Person);
        Assert.Null(page.Work);
    }

    [Fact]
    public async Task NewsThatComesDuringAFlowIsReadOnceItEnds()
    {
        _calls.VaultKey = new VaultKey.KeysChanged(Ben);
        var page = await OpenAsync(Vault(more: Member(Ben, TeamRole.Editor)));
        Assert.True(page.MustCompare("ben"));
        var words = new TaskCompletionSource();

        var flow = page.RunFlowAsync(() => words.Task);
        _calls.VaultKey = new VaultKey.Held(null);
        var before = _calls.Calls.Count;
        await page.FollowChangeAsync();
        await page.FollowChangeAsync();
        Assert.True(page.InFlow);
        Assert.Equal(before, _calls.Calls.Count);

        words.SetResult();
        await flow;

        Assert.False(page.InFlow || page.MustCompare("ben"));
        Assert.Single(_calls.Calls.Skip(before), call => call == $"vault-key {Shop}");
    }

    [Fact]
    public async Task AFlowThatReadTheVaultAfterTheNewsReadsItNoSecondTime()
    {
        var page = await OpenAsync(Vault());
        var before = _calls.Calls.Count;

        await page.RunFlowAsync(async () =>
        {
            await page.FollowChangeAsync();
            await page.LoadAsync();
        });
        Assert.Single(_calls.Calls.Skip(before), call => call == $"vault-key {Shop}");

        before = _calls.Calls.Count;
        await page.RunFlowAsync(() => Task.CompletedTask);
        Assert.Equal(before, _calls.Calls.Count);
    }

    [Fact]
    public async Task ANameIsTrimmedAndHasItsLimit()
    {
        var page = await OpenAsync(Vault());
        Assert.False(page.CanRename(" Shop "));
        Assert.False(page.CanRename("  "));
        Assert.False(page.CanRename(new string('a', 101)));
        // Counted as the server counts, by Unicode scalars.
        Assert.True(page.CanRename(string.Concat(Enumerable.Repeat("😀", 100))));

        Assert.True(await page.RenameAsync(" Store "));

        Assert.Equal([$"rename-vault {Shop} Store"], Changes);
    }

    [Fact]
    public async Task RemovingAsksWhatMayBeLostFirst()
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(more: ben));
        _calls.RemovalRisk = new VaultRemovalRisk([Ben]);

        var removal = await page.AskToRemoveAsync(ben);
        Assert.Equal([Ben], removal?.Risk?.Confirmers);
        Assert.False(await page.RemoveAsync(removal!));

        Assert.Equal([$"removal-risk {Shop} ben", $"remove-person {Shop} ben True"], Changes);
    }

    [Fact]
    public async Task ADangerThatCameUpAfterTheQuestionAsksAgain()
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(more: ben));
        var removal = await page.AskToRemoveAsync(ben);
        _calls.Fails["remove-person"] = SyncErrors.Of(VaultPageModel.KeyAtRisk);

        Assert.True(await page.RemoveAsync(removal!));

        Assert.Null(page.Failure);
        Assert.False(page.IsGone);
        Assert.Contains($"remove-person {Shop} ben False", _calls.Calls);
    }

    [Fact]
    public async Task NoQuestionShowsWhileItsDangerIsUnread()
    {
        var ben = Member(Ben, TeamRole.Editor);
        var page = await OpenAsync(Vault(more: ben));
        _calls.Fails["removal-risk"] = SyncErrors.Of("sync.network");

        Assert.Null(await page.AskToRemoveAsync(ben));

        Assert.Equal(VaultWork.Removing, page.Failure?.Work);
    }

    [Fact]
    public async Task LeavingCountsWhatWouldStayAndClosesThePage()
    {
        _unsent = 2;
        _calls.OnlyHolder = true;
        var page = await OpenAsync(Vault(TeamRole.Editor));

        var leaving = await page.AskToLeaveAsync();
        Assert.Equal(new VaultLeaving(2, true), leaving);
        Assert.False(await page.LeaveAsync(leaving!));

        Assert.True(page.IsGone);
        Assert.Equal([$"remove-person {Shop} me True"], Changes);
    }

    [Fact]
    public async Task TheTitleTellsTwoVaultsOfOneNameApart()
    {
        var page = await OpenAsync(Vault(TeamRole.Owner, canDelete: true));
        Assert.Equal("Shop", page.Title);

        _calls.Vaults = List(Vault(id: "team_a"), Vault(TeamRole.Owner, canDelete: true));
        await page.LoadAsync();
        Assert.Equal("Shop (2)", page.Title);

        _calls.Vaults = List(Vault(TeamRole.Owner, canDelete: true));
        await page.LoadAsync();
        Assert.Equal("Shop", page.Title);
    }

    [Fact]
    public async Task DeletingStepsUpOnceAndARefusalKeepsThePage()
    {
        var steps = 0;
        var page = await OpenAsync(Vault(TeamRole.Owner, canDelete: true), stepUp: new StepUpRetry(_ =>
        {
            steps++;
            return Task.CompletedTask;
        }));
        _calls.Fails["delete-vault"] = SyncErrors.Of("sync.network");
        await page.DeleteAsync();
        Assert.False(page.IsGone);
        Assert.Equal(VaultWork.Deleting, page.Failure?.Work);

        _calls.Fails["delete-vault"] = SyncErrors.Of("sync.step_up_required") with { StepUp = new StepUpChallenge(["acr"], TimeSpan.FromMinutes(5)) };
        await page.DeleteAsync();

        Assert.Equal(1, steps);
        Assert.True(page.IsGone);
        Assert.Null(page.Failure);
    }

    [Fact]
    public async Task AVaultThatGoesWhileThePageIsOpenClosesIt()
    {
        var page = await OpenAsync(Vault());
        _calls.Vaults = List();

        await page.LoadAsync();

        Assert.True(page.IsGone);
    }

    [Fact]
    public async Task AVaultThatWasNeverThereSaysSoInstead()
    {
        var page = await OpenAsync(Vault(id: "team_other"));
        Assert.NotNull(page.Vault);
        _calls.Vaults = List();
        var vaults = new TeamVaultsModel(() => Task.FromResult<ITeamCalls>(_calls));
        var missing = new VaultPageModel(
            new VaultTeam(Team, "Acme"),
            Shop,
            vaults,
            () => Task.FromResult<ITeamCalls>(_calls),
            new StepUpRetry(_ => Task.CompletedTask),
            () => 0);

        await missing.LoadAsync();

        Assert.True(missing.HasLoaded);
        Assert.Null(missing.Vault);
        Assert.False(missing.IsGone);
    }

    [Fact]
    public async Task WhoeverTheServerRefusesStaysInTheDraftWithWhy()
    {
        var page = await OpenAsync(Vault());
        var draft = new VaultDraft();
        draft.Add(draft.Choices(page.Candidates));
        Assert.Equal(["ben", "cleo"], draft.Entries.Select(entry => entry.Person.Account));
        draft.SetRole("ben", TeamRole.Admin);
        _calls.Refuses["cleo"] = SyncErrors.Of("sync.person_needs_seat");

        Assert.False(await page.AddAsync(draft));
        var left = Assert.Single(draft.Entries);
        Assert.Equal(("cleo", "sync.person_needs_seat"), (left.Person.Account, left.Refusal?.Code));

        _calls.Refuses.Clear();
        Assert.True(await page.AddAsync(draft));
        Assert.Equal([$"put-person {Shop} ben Admin", $"put-person {Shop} cleo Member"], Changes);
    }

    [Fact]
    public async Task CreatingTheKeyAsksForItAndReadsWhatItWaitsFor()
    {
        _calls.VaultKey = new VaultKey.NoKey(Me);
        var page = await OpenAsync(Vault());
        Assert.IsType<VaultKeyAct.CreateKey>(page.Note?.Act);
        _calls.VaultChanges = () => _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana));

        Assert.True(await page.CreateKeyAsync());

        Assert.Equal([$"request-key {Shop} Ana"], Changes);
        Assert.Equal(new VaultKeyAct.CompareWords(Ana), page.Note?.Act);
    }

    [Fact]
    public async Task WordsThatMatchStartTheKeyOnlyForTheOwnerItWaitsFor()
    {
        foreach (var wait in new VaultKeyWait[]
        {
            new VaultKeyWait.CompareOwner(Ana),
            new VaultKeyWait.OwnerKeysChanged(Ana),
            new VaultKeyWait.OwnerWordsDiffer(Ana),
        })
        {
            var before = Changes.Length;
            _calls.VaultKey = new VaultKey.Starting(wait);
            var page = await OpenAsync(Vault());

            await page.CompareAsync(new VaultKeyAct.CompareWords(Ben), _ => Task.FromResult(true));
            await page.CompareAsync(Asked(page), _ => Task.FromResult(false));
            Assert.Equal(before, Changes.Length);
            await page.CompareAsync(Asked(page), comparison => Task.FromResult(comparison.Person.Account == "ana"));
            Assert.Equal([$"request-key {Shop} Ana"], Changes[before..]);
        }

        var asked = Changes.Length;
        _calls.VaultKey = new VaultKey.KeysChanged(Ana);
        var held = await OpenAsync(Vault());
        await held.CompareAsync(Asked(held), _ => Task.FromResult(true));
        Assert.Equal(asked, Changes.Length);
    }

    private static VaultKeyAct.CompareWords Asked(VaultPageModel page) =>
        Assert.IsType<VaultKeyAct.CompareWords>(page.Note?.Act);

    [Fact]
    public async Task APageReadsTheVaultAgainAfterWordsThatDidNotMatch()
    {
        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana));
        var page = await OpenAsync(Vault());

        await page.CompareAsync(Asked(page), _ =>
        {
            _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.OwnerWordsDiffer(Ana));
            return Task.FromResult(false);
        });

        Assert.Equal("VaultKey_OwnerWordsDiffer", page.Note?.Lines[0].Key);
    }

    [Fact]
    public async Task AKeyTheServerRefusesAfterTheWordsMatchSaysSo()
    {
        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana));
        _calls.Fails["request-key"] = SyncErrors.Of("sync.network");
        var page = await OpenAsync(Vault());

        await page.CompareAsync(Asked(page), _ => Task.FromResult(true));

        Assert.Equal(VaultWork.CreatingKey, page.Failure?.Work);
    }

    [Fact]
    public async Task TheKeyIsAskedForUnderTheNameTheWordsWereComparedFor()
    {
        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana));
        _calls.Keys = _calls.Keys! with
        {
            Members = [new MemberKeys("ana", "Ana Li", null, false, TeamRole.Owner, MemberKeyStatus.AwaitingConfirmation, false)],
        };
        var page = await OpenAsync(Vault());

        await page.CompareAsync(Asked(page), _ => Task.FromResult(true));

        Assert.Equal([$"request-key {Shop} Ana Li"], Changes);
    }

    [Fact]
    public async Task WordsThatMatchAfterThePlanEndedStartNoKey()
    {
        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana));
        var page = await OpenAsync(Vault(), paused: true);

        await page.CompareAsync(Asked(page), _ => Task.FromResult(true));

        Assert.Empty(Changes);
    }

    [Fact]
    public async Task AVaultWhoseOwnerNobodyCanNameAsksForItsKeyAgain()
    {
        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.OwnerUnknown());
        var page = await OpenAsync(Vault());

        Assert.Equal("VaultKey_OwnerUnknown", page.Note?.Lines[0].Key);
        Assert.IsType<VaultKeyAct.CreateKey>(page.Note?.Act);
        Assert.True(await page.CreateKeyAsync());
        Assert.Equal([$"request-key {Shop} Ana"], Changes);
    }

    [Fact]
    public async Task AnOwnerWhoseKeysAreOnTheWayIsNotSaidToHaveNone()
    {
        var ana = Member(Ana, TeamRole.Owner, keys: false);
        var page = await OpenAsync(Vault() with { People = [ana, Member(Me, TeamRole.Admin)] });
        Assert.Equal("VaultPerson_NoKeys", page.Status(ana, "Acme")?.Key);

        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.OwnerKeys(Ana));
        await page.LoadAsync();

        Assert.Null(page.Status(ana, "Acme"));
    }

    [Theory]
    [InlineData(MemberKeyStatus.Holder, true, null, false)]
    [InlineData(MemberKeyStatus.Alert, true, null, false)]
    [InlineData(MemberKeyStatus.NoKeys, false, "VaultKey_OwnerCantOpen", false)]
    [InlineData(MemberKeyStatus.AwaitingConfirmation, false, "VaultKey_OwnerCantOpen", true)]
    [InlineData(MemberKeyStatus.Alert, false, "VaultKey_OwnerCantOpen", true)]
    public async Task WhoeverHasTheKeyIsToldWhileTheOwnerHasNot(MemberKeyStatus status, bool holds, string? note, bool compares)
    {
        _calls.Keys = _calls.Keys! with { Members = [new MemberKeys("ana", "Ana", null, false, TeamRole.Owner, status, holds)] };
        var page = await OpenAsync(Vault());

        Assert.Equal(note, page.Note?.Lines[0].Key);
        Assert.Equal(
            compares ? new VaultKeyAct.CompareWords(Ana, status == MemberKeyStatus.Alert) : null,
            page.Note?.Act);

        _calls.Keys = _calls.Keys with { Holder = false };
        await page.LoadAsync();
        Assert.Null(page.Note);
    }

    [Fact]
    public async Task AVaultWithoutAnOwnerInItsListSaysSo()
    {
        var page = await OpenAsync(Vault() with { People = [Member(Me, TeamRole.Admin)] });

        Assert.Equal("VaultKey_OwnerUnlisted", page.Note?.Lines[0].Key);
        Assert.Null(page.Note?.Act);
    }

    [Fact]
    public async Task TheKeyIsAskedForWithTheOwnerOfTheNoteWhoeverTheListNames()
    {
        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana));
        var vault = Vault();
        var page = await OpenAsync(vault);

        _calls.Vaults = List(vault with { People = [Member(Ben, TeamRole.Owner), Member(Me, TeamRole.Admin)] });
        await page.LoadAsync();
        Assert.Equal(Ben, page.Owner);

        await page.CompareAsync(Asked(page), _ => Task.FromResult(true));
        Assert.Equal([$"request-key {Shop} Ana"], Changes);
    }

    [Fact]
    public async Task AnOwnerOnNeitherListIsComparedAndGetsNoKey()
    {
        _calls.VaultKey = new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana));
        var vault = Vault() with { People = [Member(Me, TeamRole.Admin)] };
        var page = await OpenAsync(vault);
        _calls.Vaults = List(vault) with { TeamPeople = [new TeamPerson(Me, TeamRole.Editor, true)] };
        await page.LoadAsync();
        VaultLine? gone = null;

        await page.CompareAsync(Asked(page), comparison =>
        {
            gone = comparison.Gone;
            return Task.FromResult(true);
        });

        Assert.Equal("VaultPersonGone_Team", gone?.Key);
        Assert.Empty(Changes);
    }

    [Fact]
    public async Task NewKeysTheVaultHangsOnAreComparedAndNeverOnlyAccepted()
    {
        _calls.VaultKey = new VaultKey.KeysChanged(Ana);
        var page = await OpenAsync(Vault());

        Assert.True(page.MustCompare("ana"));
        Assert.False(page.MustCompare("ben"));
        Assert.Equal(new VaultKeyAct.CompareWords(Ana, KeysChanged: true), page.Note?.Act);
        // The team's list can come after the vault's, and the dialog needs the member either way.
        Assert.Equal("Ana", page.Member("ana")?.Name);
    }

    // Dan left the team, and Cleo only the vault.
    [Theory]
    [InlineData("dan", "VaultPersonGone_Team")]
    [InlineData("cleo", "VaultPersonGone_Vault")]
    public async Task SomeoneTakenOutSinceIsStillComparedAndGetsNoKey(string account, string gone)
    {
        var person = new VaultPerson(account, "Someone", null, false);
        _calls.VaultKey = new VaultKey.KeysChanged(person);
        var page = await OpenAsync(Vault());

        Assert.Equal(gone, page.Note?.Lines[^1].Key);
        var compare = await page.AskToCompareAsync(Assert.IsType<VaultKeyAct.CompareWords>(page.Note?.Act));

        Assert.True(compare.NewKeys && page.MustCompare(account));
        Assert.Equal((account, "Someone"), (compare.Person.Account, compare.Person.Name));
        Assert.Equal(gone, compare.Gone?.Key);

        Assert.True(await page.Keys!.AcceptKeyChangeAsync(compare.Person, "new-ik", compared: true, gone: true));
        Assert.Contains($"accept change {account} new-ik True as Someone", _calls.Calls);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("confirm", StringComparison.Ordinal));
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task TheCoreSaysWhetherSomeoneTakenOutHasNewKeysToCompare(bool offered)
    {
        var dan = new VaultPerson("dan", null, null, false);
        var words = new KeyFingerprint("ik", ["a"], "qr");
        _calls.KeyChange = offered ? new KeyChange("dan", words, words, "new-ik") : null;
        _calls.VaultKey = new VaultKey.Held(new VaultKeyEnd.SettleAlert(dan));
        var page = await OpenAsync(Vault());

        // Nobody can take out someone who is gone.
        Assert.DoesNotContain("VaultEnd_NeverMatchRemove", page.Note!.Lines.Select(line => line.Key));
        var compare = await page.AskToCompareAsync(Assert.IsType<VaultKeyAct.CompareWords>(page.Note.Act));

        Assert.Equal(offered, compare.NewKeys);
        Assert.Equal(offered ? MemberKeyStatus.Alert : MemberKeyStatus.WordsDiffer, compare.Person.Status);
    }

    [Fact]
    public async Task WhoeverIsStillInTheVaultIsNotSaidToBeGone()
    {
        _calls.VaultKey = new VaultKey.KeysChanged(Ben);
        var page = await OpenAsync(Vault(more: Member(Ben, TeamRole.Editor)));

        Assert.Null((await page.AskToCompareAsync(new VaultKeyAct.CompareWords(Ben, KeysChanged: true))).Gone);
        Assert.Equal("VaultKey_NewestWaits", page.Note?.Lines[^1].Key);
        Assert.Null(page.Absence(Ana));
        Assert.Null(page.Absence(Me));
    }

    [Fact]
    public async Task AStoppedKeySaysWhyFromTheTeamKeys()
    {
        _calls.VaultKey = new VaultKey.Stopped();
        _calls.Keys = _calls.Keys! with { State = TeamKeyState.Stopped, StoppedCause = StopCause.RestartHeld };
        var page = await OpenAsync(Vault());

        Assert.Equal("VaultKey_RestartHeld", page.Note?.Lines[0].Key);
        Assert.IsType<VaultKeyAct.CompareRestart>(page.Note?.Act);
    }

    [Fact]
    public async Task ChangesThatWaitComeBeforeWhatHoldsUpNewPeople()
    {
        _calls.VaultKey = new VaultKey.Held(new VaultKeyEnd.Confirm(Ben, [Ana]));
        var page = await OpenAsync(Vault());
        Assert.Equal("VaultKey_NewcomersWait", page.Note?.Lines[0].Key);

        _calls.Keys = _calls.Keys! with { RotationDue = true };
        await page.LoadAsync();

        Assert.Equal("VaultKey_RotationDue", page.Note?.Lines[0].Key);
    }

    [Theory]
    [InlineData(false, "VaultKey_KeysChanged")]
    [InlineData(true, "VaultKey_WordsDiffer")]
    public async Task AFirstVaultSaysWhoseWordsItsNewestKeyWaitsFor(bool wordsDiffer, string first)
    {
        _calls.VaultKey = null;
        _calls.Keys = _calls.Keys! with { NextVersionWaitsFor = new NextVersionWait(Ben, wordsDiffer) };
        var page = await OpenAsync(Vault(id: Team, name: "Everyone"));

        Assert.Equal(first, page.Note?.Lines[0].Key);
        Assert.Equal(new VaultKeyAct.CompareWords(Ben, KeysChanged: !wordsDiffer), page.Note?.Act);
        Assert.True(page.MustCompare(Ben.Account));
    }

    [Fact]
    public async Task AFirstVaultsKeyIsItsTeams()
    {
        _calls.VaultKey = null;
        _calls.Keys = _calls.Keys! with { Holder = false };
        var page = await OpenAsync(Vault(id: Team, name: "Everyone"));

        Assert.Equal("VaultKey_FirstClosed", page.Note?.Lines[0].Key);
        Assert.Equal(new VaultWord.Text("Acme"), page.Note?.Lines[0].Words[0]);
    }

    [Theory]
    [InlineData(TeamRole.Owner, "VaultKey_FirstNoKeyYou")]
    [InlineData(TeamRole.Admin, "VaultKey_FirstNoKey")]
    [InlineData(TeamRole.Member, "VaultKey_FirstNoKey")]
    public async Task OnlyTheNoteSaysThatNobodyHasAFirstVaultsKey(TeamRole role, string note)
    {
        _calls.VaultKey = null;
        _calls.Keys = _calls.Keys! with
        {
            Version = null,
            Holder = false,
            Members = [Unconfirmed(Me), Unconfirmed(Ben)],
        };
        var cleo = Member(Cleo, TeamRole.Editor, keys: false);
        var page = await OpenAsync(Vault(role, id: Team, name: "Everyone", more: [Member(Ben, TeamRole.Editor), cleo]));

        Assert.Equal(note, page.Note?.Lines[0].Key);
        Assert.Equal(role == TeamRole.Owner, page.Note?.Act is VaultKeyAct.CreateTeamKeys);
        Assert.All(page.Vault!.People, member => Assert.Null(page.Status(member, "Acme")));
        Assert.Equal("VaultPerson_NoSeat", page.Status(cleo with { HasSeat = false }, "Acme")?.Key);
    }

    // The key's holders are known only to a computer that opens the vault, which reads everyone else as unconfirmed.
    [Theory]
    [InlineData(true, null, "VaultPerson_Unconfirmed")]
    [InlineData(false, "VaultPerson_UnconfirmedYou", null)]
    public async Task WhoWaitsIsSaidOnlyWhereItIsKnown(bool holder, string? me, string? ben)
    {
        _calls.Keys = _calls.Keys! with
        {
            Holder = holder,
            Members =
            [
                holder ? Unconfirmed(Me) with { Status = MemberKeyStatus.Holder, Holder = true } : Unconfirmed(Me),
                Unconfirmed(Ana) with { Holder = true },
                Unconfirmed(Ben),
            ],
        };
        var page = await OpenAsync(Vault(more: Member(Ben, TeamRole.Editor)));

        Assert.Equal(me, page.Status(Member(Me, TeamRole.Admin), "Acme")?.Key);
        Assert.Equal(ben, page.Status(Member(Ben, TeamRole.Editor), "Acme")?.Key);
    }

    [Theory]
    [InlineData(Team)]
    [InlineData(Shop)]
    public async Task AnEndedPlanMakesNoFirstKey(string id)
    {
        _calls.VaultKey = id == Team ? null : new VaultKey.NoKey(Me);
        _calls.Keys = _calls.Keys! with { Version = null, Holder = false };
        var page = await OpenAsync(Vault(TeamRole.Owner, id: id), paused: true);

        Assert.NotNull(page.Note);
        Assert.Null(page.Note.Act);
    }

    private static MemberKeys Unconfirmed(VaultPerson person) => new(
        person.Account,
        person.Name,
        person.Email,
        person.IsSelf,
        TeamRole.Admin,
        MemberKeyStatus.AwaitingConfirmation,
        false);

    [Fact]
    public async Task ARefusalTheNextReadGetsTooIsSaidOnce()
    {
        var page = await OpenAsync(Vault());
        _calls.Fails["rename-vault"] = SyncErrors.Of("sync.server");
        _calls.Fails["vaults"] = SyncErrors.Of("sync.server");

        await page.RenameAsync("Store");

        Assert.Equal("sync.server", page.Failure?.Error.Code);
        Assert.Equal("sync.server", page.LoadFailure?.Code);
        Assert.Null(page.ShownLoadFailure);
    }

    [Fact]
    public async Task OneFailureShowsAtATime()
    {
        var page = await OpenAsync(Vault());
        _calls.Fails["vaults"] = SyncErrors.Of("sync.network");
        _calls.Fails["team"] = SyncErrors.Of("sync.server");

        await page.LoadAsync();

        Assert.Equal("sync.network", page.LoadFailure?.Code);
        Assert.Null(page.KeysFailure);
        await page.LoadAsync();
        Assert.Null(page.LoadFailure);
    }
}
