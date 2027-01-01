using System.Text.RegularExpressions;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The names SyncText builds from a state, and every code the core's sync, keys and account can answer with.
public sealed partial class LocalizationTests
{
    // Where the core's sync, keys and account errors name their codes. CloudKit's are iCloud's, which Windows never
    // runs, so they are left out.
    private static readonly string[] CodeSources =
    [
        "sync/src/api/error.rs",
        "sync/src/api/transport.rs",
        "sync/src/api/device_store.rs",
        "sync/src/api/team_library.rs",
        "sync/src/api/vaults.rs",
        "keys/src/error.rs",
        "account/src/account_error.rs",
        "account/src/server.rs",
        "account/src/license.rs",
        "ffi/src/account/account_service.rs",
    ];

    [Fact]
    public void EverySyncStateTheSectionShowsHasItsWords()
    {
        var names = Enum.GetValues<SyncStatusKind>().Select(kind => "SyncStatus" + kind)
            .Concat(Enum.GetValues<SyncLockCause>().SelectMany(cause =>
                new[] { "SyncLockTitle_" + cause, "SyncLockMessage_" + cause }))
            .Concat(Enum.GetValues<SyncServerPolicy>().Select(policy => "SyncPolicy_" + policy))
            .Concat(Enum.GetValues<SyncRefusal>().Select(refusal => "SyncRefusal_" + refusal))
            .Concat(Enum.GetValues<UploadKeysStep>().Select(step => "SyncUploadKeys_" + step))
            .Concat(["SyncProviderOffSummary", "SyncProviderTableProSyncSummary", "SyncPasswordsEncrypted"])
            .Concat(["SyncPasswordsOffOnServer", "SyncUploadButton", "AccountTryAgain"])
            .Concat(Enum.GetValues<UploadKeysStep>().Select(step => "SyncUploadKeysAction_" + step))
            .Concat(Enum.GetValues<ResetState>().Select(state => "KeysResetEnded_" + state))
            .Concat(Enum.GetValues<ResetKind>().SelectMany(kind =>
                new[] { "KeysResetExplain_" + kind, "KeysResetCard_" + kind }))
            .Concat(Enum.GetValues<AccountKeyNoticeKind>().Select(kind => "KeysNotice_" + kind))
            .Concat(["KeysDismissFailedTitle", "KeysCheckAgain"])
            .Concat(["SyncStatusApproveAgain", "SyncStatusRemoved", "SyncStatusKeysLost"])
            .Concat(UnsyncedReasons.SelectMany(reason =>
                new[] { "SyncUnsynced" + reason + "_one", "SyncUnsynced" + reason + "_other" }))
            .Concat(["SyncUnsyncedApproveLeftOut", "SyncUnsyncedAskAdministrator", "SyncUnsyncedContactSupport"])
            .Concat(["SyncUnsyncedReportSecurity", "SyncUnsyncedRestSynced"]);

        var missing = names.Where(name => !s_strings.Value.ContainsKey(name)).ToList();

        Assert.Empty(missing);
    }

    [Fact]
    public void EveryStateOfAQueryMoveHasItsWords()
    {
        var item = new QueryMoveItem(new TeamItemRef(TeamItemKind.Query, "q"), "Q", null, 0, []);
        QueryPlace team = new("one"), other = new("two");
        var move = QueryMoveFixture.Move(new QueryMoveState.Waiting());
        var names = Enum.GetValues<QueryMoveMark>().Select(mark => "QueryMoveMark_" + mark)
            .Concat(new QueryMoveState[]
            {
                new QueryMoveState.Blocked("x"), QueryMoveFixture.TwoVersions, new QueryMoveState.Refused("x", false),
                new QueryMoveState.CameBack(),
            }.Select(state => QueryMoveWords.NoticeKey(move with { State = state })))
            .Concat(new[] { (QueryPlace.MyQueries, team), (team, QueryPlace.MyQueries), (team, other) }
                .Select(places => QueryMoveWords.ConsequenceKey(new QueryMoveRequest([item], places.Item1, places.Item2)))
                .SelectMany(key => new[] { key + "_one", key + "_other" }))
            .Concat(new[]
            {
                TeamProblems.SeatRequired, TeamLibraryModel.NotWritable, "sync.team_library.id_case_collision", "too_large",
                "quota_exceeded",
            }.Select(code => QueryMoveWords.CodeKey(code)!))
            .Concat(new[]
            {
                TeamProblems.SeatRequired, TeamLibraryModel.NotWritable, TeamLibraryModel.UnknownTeam, "sync.signed_out",
            }.Select(code => QueryMoveWords.SaveKey(code)!))
            .Concat(["QueryMoveFolderQueries_one", "QueryMoveFolderQueries_other"])
            .Concat(["QueryMoveFoldersQueries_one", "QueryMoveFoldersQueries_other"])
            .Concat(["QueryMoveHiddenAlone", "QueryMoveHidden_one", "QueryMoveHidden_other"])
            .Concat(["QueryMoveUndo", "QueryMoveRedo", "TeamPublishLeftOut_one", "TeamPublishLeftOut_other"]);

        Assert.Empty(names.Where(name => !s_strings.Value.ContainsKey(name)).ToList());
    }

    // Each count of SyncUnsynced, which SyncText.Unsynced words in a line of its own.
    private static readonly string[] UnsyncedReasons = [.. typeof(SyncUnsynced).GetProperties()
        .Where(property => property.PropertyType == typeof(int) && property.Name != nameof(SyncUnsynced.Total))
        .Select(property => property.Name)];

    // The team library record fields a conflict can name.
    private static readonly string[] TeamFields =
        ["name", "query", "keyword", "folder_client_id", "parent_client_id", "connection_client_id", "sort_order"];

    [Fact]
    public void EveryTeamStateTheTeamViewsShowHasItsWords()
    {
        var names = Enum.GetValues<TeamKeyStatus>().Select(status => "TeamKeyStatus_" + status)
            .Concat(Enum.GetValues<MemberKeyStatus>().Select(status => "TeamMemberStatus_" + status))
            .Concat(Enum.GetValues<TeamRole>().Select(role => "TeamRole_" + role))
            .Concat(Enum.GetValues<TeamKeyNoticeKind>().Select(kind => "TeamNotice_" + kind))
            .Concat(Enum.GetValues<TeamConflictCase>().SelectMany(conflict => new[]
            {
                "TeamConflictTitle_" + conflict, "TeamConflictMessage_" + conflict,
                "PersonalConflictTitle_" + conflict, "PersonalConflictMessage_" + conflict,
            }))
            .Concat(["TeamConflictTheirs", "PersonalConflictTheirs"])
            .Concat(TeamFields.Select(field => "TeamField_" + field));

        var missing = names.Where(name => !s_strings.Value.ContainsKey(name)).ToList();
        Assert.Empty(missing);
    }

    [Fact]
    public void EveryTeamEncryptionStateHasItsWords()
    {
        TeamLibraryNoticeAction[] acts = [.. Enum.GetValues<TeamLibraryNoticeAction>()
            .Where(action => action != TeamLibraryNoticeAction.None)];
        // NeedsAnswers counts its items, so its words are a plural of their own.
        var names = Enum.GetValues<TeamEncryptionLine>().Select(line => "TeamEncryption_" + line)
            .Concat(Enum.GetValues<TeamEncryptionAction>().Select(action => "TeamEncryptionAction_" + action))
            .Concat(Enum.GetValues<TeamEncryptionState>().Select(state => "TeamEncryptionShort_" + state))
            .Concat(Enum.GetValues<TeamLibraryNotice>().SelectMany(notice => ((IEnumerable<bool>)[false, true])
                .Select(inVault => TeamLibraryNotices.TextKey(notice, inVault))
                .SelectMany(key => notice is TeamLibraryNotice.ItemsWaiting or TeamLibraryNotice.ItemsWaitingOwner
                    ? new[] { key + "_one", key + "_other" }
                    : [key])
                .Append(TeamLibraryNotices.VaultTitleKey(notice))))
            .Concat(acts.Select(action => "TeamLibraryNoticeAction_" + action))
            .Concat(Enum.GetValues<TeamRiskReason>().Select(reason => "TeamRisk_" + reason))
            .Concat(Enum.GetValues<TeamUndecidedReason>().Select(reason => "TeamDecisionReason_" + reason))
            .Concat(Enum.GetValues<TeamItemKind>().SelectMany(kind =>
                new[] { "TeamItemKind_" + kind, "TeamItemKindName_" + kind }))
            .Concat(TeamShownFacts.Of(new TeamConnectionShown("a", "a", "1", "a", "a", "a", "a", "a"))
                .Select(fact => "TeamField_" + fact.Field))
            .Concat(["TeamKeyStatus_EndedOwner", "TeamKeyHoldsEdits", "TeamKeyEndedEdits", "TeamEncryptionShortNotFully"])
            .Concat(["TeamEncryptionNotFully_one", "TeamEncryptionNotFully_other"])
            .Concat(["TeamEncryptionStoppedForKeyChange", "TeamDecisionRefused_too_large", "TeamDecisionRefused_secret_key", "TeamDecisionRefused_quota_exceeded", "TeamDecisionDestinationChanged"]);

        var missing = names.Where(name => !s_strings.Value.ContainsKey(name)).ToList();

        Assert.Empty(missing);
    }

    // The same code says a publish left the passwords out, which is not why a team waits.
    [Theory]
    [InlineData(TeamProblems.EncryptionOff)]
    [InlineData(TeamProblems.NoTeamKey)]
    [InlineData(TeamProblems.NotConfirmed)]
    [InlineData(TeamProblems.RotationDue)]
    [InlineData(TeamProblems.SealingUndone)]
    [InlineData(TeamProblems.NotReady)]
    [InlineData(TeamProblems.EncryptionUnavailable)]
    [InlineData(TeamProblems.ConversionStalled)]
    [InlineData(TeamProblems.SeatRequired)]
    [InlineData("sync.team_library.not_owner")]
    [InlineData(TeamProblems.ServerTooOld)]
    [InlineData(TeamProblems.KeyStopped)]
    [InlineData(TeamProblems.KeyEnded)]
    [InlineData(TeamProblems.UpdateNeeded)]
    [InlineData(TeamProblems.LeftInTheClear)]
    [InlineData(TeamProblems.ItemUnreadable)]
    public void EveryTeamProblemIsWordedAsAProblem(string code)
    {
        var text = s_strings.Value.GetValueOrDefault(TeamProblems.TextKey(code) ?? "Error_" + code.Replace('.', '_'));

        Assert.False(string.IsNullOrEmpty(text));
        Assert.DoesNotContain("without their passwords", text, StringComparison.Ordinal);
        Assert.Equal(TeamProblems.SaysWhereEditsStay(code), text.Contains("your edits", StringComparison.Ordinal));
    }

    // TablePro tries again by itself, so the reason for a wait never asks the person to.
    [Fact]
    public void NoReasonForAWaitAsksToTryAgain()
    {
        string[] retried =
        [
            "sync.network", "sync.server", "sync.rate_limited", "sync.restore_check_unavailable", "sync.use_dpop_nonce",
            "sync.idempotency_in_progress",
        ];

        foreach (var code in retried)
        {
            var key = TeamProblems.WaitKey(code);
            Assert.NotNull(key);
            var text = s_strings.Value.GetValueOrDefault(key);
            Assert.False(string.IsNullOrEmpty(text));
            Assert.DoesNotContain("try again", text, StringComparison.OrdinalIgnoreCase);
        }
    }

    // The code doesn't say which of the two ended.
    [Theory]
    [InlineData("sync.license_expired")]
    [InlineData(TeamLibraryModel.PullOnly)]
    public void ASyncThatTakesNoChangesNamesThePlanAndTheServersLicense(string code)
    {
        var text = s_strings.Value["Error_" + code.Replace('.', '_')];
        Assert.Contains("plan", text, StringComparison.Ordinal);
        Assert.Contains("the server's license", text, StringComparison.Ordinal);
    }

    [Fact]
    public void EveryValueTheApprovalsPageShowsHasItsWords()
    {
        var names = Enum.GetValues<ApprovalLabel>().Select(label => "SyncApprovalLabel_" + label)
            .Concat(Enum.GetValues<ApprovalWord>().Select(word => "SyncApprovalWord_" + word))
            .Concat(Enum.GetValues<ApprovalUnused>().Select(why => "SyncApprovalUnused_" + why))
            .Concat(Enum.GetValues<ApprovalRecordKind>().SelectMany(kind =>
                new[] { "SyncApprovalNew_" + kind, "SyncApprovalChanged_" + kind })
                .SelectMany(name => new[] { name, name + "InVault" }))
            .Concat(Enum.GetValues<ApprovalFailureKind>().Select(kind => "SyncApprovalFailure_" + kind))
            .Concat(["SyncApprovalDontApplyHint", "SyncApprovalDontApplyNewHint"]);

        var missing = names.Where(name => !s_strings.Value.ContainsKey(name)).ToList();

        Assert.Empty(missing);
    }

    [Fact]
    public void EveryStateOfAnItemsHistoryHasItsWords()
    {
        var names = Enum.GetValues<RestoreNote>().Select(note => "HistoryNote_" + note)
            .Concat(Enum.GetValues<TeamItemKind>().Select(kind => "HistoryKind_" + kind))
            .Concat(new[] { TeamItemKind.Query, TeamItemKind.Connection }.Select(kind => "HistoryClearPassword_" + kind))
            .Concat(new[] { ItemVersionState.Deleted, ItemVersionState.Unreadable }
                .SelectMany(state => new[] { "HistoryState_" + state, "HistoryDetail_" + state }));

        Assert.All(names, name => Assert.Contains(name, s_strings.Value.Keys));
    }

    [Fact]
    public void EveryCodeTheCoresSyncKeysAndAccountReturnIsWorded()
    {
        var crates = Path.Combine(Sources, "..", "..", "core", "crates");
        var codes = CodeSources
            .SelectMany(file => CoreCode().Matches(File.ReadAllText(Path.Combine(crates, file))))
            .Select(match => match.Groups["code"].Value)
            .Distinct(StringComparer.Ordinal)
            .ToList();

        Assert.Contains("sync.network", codes);
        Assert.Contains("sync.first_vault", codes);
        Assert.Contains("keys.recovery_key", codes);
        Assert.Contains("account.step_up_required", codes);
        var unworded = codes.Where(code => !s_strings.Value.ContainsKey("Error_" + code.Replace('.', '_'))).ToList();
        Assert.Empty(unworded);
    }

    // A code as a match arm, a worded refusal's pair or a failure the FFI builds names it; a bare string is a detail.
    [GeneratedRegex(@"(?:=>\s*|,\s*|failed\()""(?<code>(?:sync|keys|account)\.[a-z_]+(?:\.[a-z_]+)?)""")]
    private static partial Regex CoreCode();
}
