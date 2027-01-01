using TablePro.Interop;
using static TablePro.App.Model.Tests.VaultFixture;

namespace TablePro.App.Model.Tests;

// What a vault's page says of its key to each person who may read it.
public sealed class VaultKeyNotesTests
{
    private static readonly VaultReader s_owner = new(TeamRole.Owner, Me);
    private static readonly VaultReader s_admin = new(TeamRole.Admin, Ana);
    private static readonly VaultReader s_viewer = new(TeamRole.Member, Ana);

    public static IReadOnlyList<VaultReader> Readers { get; } =
        [s_owner, s_admin, new(TeamRole.Editor, Ana), s_viewer, new(TeamRole.Admin, null)];

    private static IEnumerable<VaultKeyElse> Elses =>
        [new VaultKeyElse.AddBack(Ben), new VaultKeyElse.DeleteOnceRefused(), new VaultKeyElse.Delete()];

    private static IEnumerable<IReadOnlyList<VaultPerson>> Groups => [[Me], [Ben], [Me, Ben], [Ben, Me], [Ana, Ben, Cleo]];

    private static IEnumerable<VaultKeyEnd> Ends =>
    [
        .. Groups.Select(people => new VaultKeyEnd.Opens(people)),
        .. Groups.Select(people => new VaultKeyEnd.ConfirmFirst(people)),
        .. Groups.SelectMany(people => Elses.Select(otherwise => new VaultKeyEnd.HolderSigns(people, otherwise))),
        .. Groups.SelectMany(people => Elses.Select(otherwise => new VaultKeyEnd.MakeAdmin(people, otherwise))),
        .. Groups.SelectMany(people => new VaultKeyEnd[]
        {
            new VaultKeyEnd.Confirm(Me, people),
            new VaultKeyEnd.Confirm(Cleo, people),
            new VaultKeyEnd.OwnerSetsUpKeys(Me, people),
            new VaultKeyEnd.OwnerSetsUpKeys(Ana, people),
        }),
        .. new[] { Me, Ana, Ben }.SelectMany(person => new VaultKeyEnd[]
        {
            new VaultKeyEnd.SettleAlert(person),
            new VaultKeyEnd.Compare(person),
            new VaultKeyEnd.AddBack(person),
        }),
        new VaultKeyEnd.KeyLost(),
    ];

    // Every state the core can answer with, each ending in each place it can be.
    public static IEnumerable<VaultKey> States =>
    [
        new VaultKey.Reading(),
        new VaultKey.NoKey(Me),
        new VaultKey.NoKey(Ben),
        new VaultKey.Starting(new VaultKeyWait.Pass()),
        new VaultKey.Starting(new VaultKeyWait.CompareOwner(Ana)),
        new VaultKey.Starting(new VaultKeyWait.OwnerKeysChanged(Ana)),
        new VaultKey.Starting(new VaultKeyWait.OwnerWordsDiffer(Ana)),
        new VaultKey.Starting(new VaultKeyWait.OwnerKeys(Ana)),
        new VaultKey.Starting(new VaultKeyWait.OwnerUnknown()),
        new VaultKey.KeysChanged(Ana),
        new VaultKey.WordsDiffer(Ana),
        new VaultKey.Held(null),
        new VaultKey.Stopped(),
        .. Ends.SelectMany(end => new VaultKey[]
        {
            new VaultKey.Unconfirmed(end),
            new VaultKey.Refused(end),
            new VaultKey.Held(end),
        }),
    ];

    private static VaultKeyNote Note(VaultKey key, VaultReader reader) =>
        Assert.IsType<VaultKeyNote>(VaultKeyNotes.Of(key, reader));

    [Fact]
    public void OnlyAVaultThatOpensForEverybodySaysNothing()
    {
        foreach (var reader in Readers)
        {
            foreach (var key in States)
            {
                Assert.Equal(key is VaultKey.Held { NewcomersWait: null }, VaultKeyNotes.Of(key, reader) is null);
            }
        }
    }

    [Fact]
    public void NobodyIsAskedToCompareTheirOwnWords()
    {
        foreach (var key in States)
        {
            foreach (var reader in Readers)
            {
                Assert.NotEqual(Me.Account, (VaultKeyNotes.Of(key, reader)?.Act as VaultKeyAct.CompareWords)?.Account);
            }
        }
    }

    [Fact]
    public void WhoeverActsReadsYouAndTheOthersReadWhoDoes()
    {
        var compare = new VaultKey.Unconfirmed(new VaultKeyEnd.Compare(Ben));

        var owner = Note(compare, s_owner);
        Assert.Equal(["VaultKey_Closed", "VaultEnd_YouCompare"], owner.Lines.Select(line => line.Key));
        Assert.Equal(new VaultKeyAct.CompareWords("ben"), owner.Act);

        var viewer = Note(compare, s_viewer);
        Assert.Equal("VaultEnd_OwnerCompares", viewer.Lines[1].Key);
        Assert.Equal(new VaultWord.Owner(Ana, true), viewer.Lines[1].Words[0]);
        Assert.Null(viewer.Act);

        Assert.IsType<VaultKeyAct.ShowMyWords>(Note(new VaultKey.Unconfirmed(new VaultKeyEnd.Compare(Me)), s_admin).Act);
    }

    [Fact]
    public void WordsThatNeverMatchEndInWhatThisReaderCanDo()
    {
        VaultKey Alert(VaultPerson person) => new VaultKey.Refused(new VaultKeyEnd.SettleAlert(person));

        Assert.Equal("VaultEnd_NeverMatchRemove", Note(Alert(Ben), s_owner).Lines[^1].Key);
        Assert.Equal("VaultEnd_NeverMatchManager", Note(Alert(Ben), s_viewer).Lines[^1].Key);
        // Nobody takes the owner out.
        Assert.Equal("VaultEnd_NeverMatchOwner", Note(Alert(Ana), s_admin).Lines[^1].Key);
    }

    [Fact]
    public void DeletingComesOnlyAfterEveryComputerWasChecked()
    {
        var refused = Note(
            new VaultKey.Refused(new VaultKeyEnd.HolderSigns([Me, Ben], new VaultKeyElse.DeleteOnceRefused())),
            s_owner);

        Assert.Equal(
            ["VaultKey_Refused", "VaultEnd_YouCompareHolder", "VaultElse_YouDeleteAll", "VaultElse_CheckAllFirst"],
            refused.Lines.Select(line => line.Key));
        Assert.Equal("VaultComputers_YoursFirst", Assert.IsType<VaultWord.Phrase>(refused.Lines[1].Words[0]).Line.Key);
    }

    [Fact]
    public void SomeoneNewWaitingIsNoWarningForWhoeverOpensTheVault()
    {
        var end = new VaultKeyEnd.Confirm(Ben, [Me]);

        Assert.Equal(VaultNoteTone.Info, Note(new VaultKey.Held(end), s_admin).Tone);
        Assert.Equal(VaultNoteTone.Warning, Note(new VaultKey.Unconfirmed(end), s_admin).Tone);
    }
}
