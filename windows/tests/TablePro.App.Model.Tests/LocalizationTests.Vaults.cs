using System.Text.RegularExpressions;
using TablePro.Interop;
using static TablePro.App.Model.Tests.VaultFixture;

namespace TablePro.App.Model.Tests;

// The names VaultText builds from a state, and that each sentence takes as many words as its note gives it.
public sealed partial class LocalizationTests
{
    [GeneratedRegex(@"\{(\d+)")]
    private static partial Regex Placeholder();

    private static IEnumerable<VaultLine> Lines(VaultLine line) =>
        [line, .. line.Words.OfType<VaultWord.Phrase>().SelectMany(phrase => Lines(phrase.Line))];

    private static IEnumerable<string> Problems(IEnumerable<VaultLine> lines) => lines
        .SelectMany(Lines)
        .Select(line => (line.Key, line.Words.Count))
        .Distinct()
        .Select(line => !s_strings.Value.TryGetValue(line.Key, out var text) ? $"no string {line.Key}"
            : Placeholder().Matches(text).Select(match => match.Groups[1].Value).Distinct().Count() != line.Count
                ? $"{line.Key} gets {line.Count} words: {text}"
                : string.Empty)
        .Where(problem => problem.Length > 0);

    [Fact]
    public void EverythingAVaultsKeyCanSayHasItsWords() => Assert.Empty(Problems(
        VaultKeyNotesTests.States
            .SelectMany(key => VaultKeyNotesTests.Readers.Select(reader => VaultKeyNotes.Of(key, reader)))
            .SelectMany(note => note?.Lines ?? [])));

    [Fact]
    public void EveryStateOfSomeoneInAVaultHasItsWords()
    {
        bool[] yesOrNo = [true, false];
        MemberKeyStatus?[] statuses = [null, .. Enum.GetValues<MemberKeyStatus>()];
        var lines =
            from person in new[] { Me, Ben }
            from seat in yesOrNo
            from keys in yesOrNo
            from status in statuses
            let line = VaultPeople.Status(Member(person, TeamRole.Editor, seat, keys), status, "Acme")
            where line is not null
            select line;

        // Someone without a seat is told of the team and the role; a sentence may leave the role out.
        var missing = lines.SelectMany(Lines).Select(line => line.Key).Where(key => !s_strings.Value.ContainsKey(key)).ToList();
        Assert.Empty(missing);
    }

    [Fact]
    public void EveryRoleActionAndKeptKindOfAVaultHasItsWords()
    {
        var names = Enum.GetValues<TeamRole>().Select(role => "VaultRole_" + role)
            .Concat(Enum.GetValues<VaultWork>().Select(work => "VaultFailed_" + work))
            .Concat(Enum.GetValues<TeamItemKind>().Select(kind => "VaultKeptKind_" + kind));

        var missing = names.Where(name => !s_strings.Value.ContainsKey(name)).ToList();
        Assert.Empty(missing);
    }

    // The notes that come from the team keys call, which VaultPageTests reach one at a time.
    [Theory]
    [InlineData("VaultKey_FirstClosed", 1)]
    [InlineData("VaultKey_OwnerCantOpen", 1)]
    [InlineData("VaultKey_OwnerUnlisted", 0)]
    [InlineData("VaultKey_FirstNoKeyYou", 0)]
    [InlineData("VaultKey_FirstNoKey", 0)]
    [InlineData("VaultKey_AwaitingConfirmation", 0)]
    [InlineData("VaultKey_Ended", 0)]
    [InlineData("VaultKey_UpdateNeeded", 0)]
    [InlineData("VaultKey_StoppedCatchUp", 0)]
    [InlineData("VaultKey_RestoreWait", 0)]
    [InlineData("VaultKey_RestartHeld", 0)]
    [InlineData("VaultKey_RotationDue", 0)]
    [InlineData("VaultKey_RotationWaitsManager", 0)]
    [InlineData("VaultKey_RotationWaitsConfirm", 1)]
    [InlineData("VaultKey_RotationWaitsUpdate", 1)]
    public void ANoteFromTheTeamKeysHasItsWords(string key, int words)
    {
        Assert.True(s_strings.Value.TryGetValue(key, out var text), key);
        Assert.Equal(words, Placeholder().Matches(text).Select(match => match.Groups[1].Value).Distinct().Count());
    }
}
