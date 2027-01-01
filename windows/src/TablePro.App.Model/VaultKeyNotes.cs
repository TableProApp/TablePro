using TablePro.Interop;

namespace TablePro.App.Model;

// A sentence of the vault views: a string's name and what goes into its places. The app puts the words together.
public sealed record VaultLine(string Key, params IReadOnlyList<VaultWord> Words);

public abstract record VaultWord
{
    private VaultWord()
    {
    }

    public sealed record Text(string Value) : VaultWord;

    public sealed record Person(VaultPerson Who) : VaultWord;

    // The people one of whom does it, or all of them.
    public sealed record People(IReadOnlyList<VaultPerson> Who, bool All = false) : VaultWord;

    // The team's owner, whose name may be unknown.
    public sealed record Owner(VaultPerson? Who, bool StartsSentence) : VaultWord;

    public sealed record Role(TeamRole Value) : VaultWord;

    public sealed record Phrase(VaultLine Line) : VaultWord;
}

public abstract record VaultKeyAct
{
    private VaultKeyAct()
    {
    }

    public sealed record CreateKey : VaultKeyAct;

    // A first vault opens with the team's keys, which only the team's owner makes.
    public sealed record CreateTeamKeys : VaultKeyAct;

    // KeysChanged: the new key is accepted first, in another dialog than the words of a key never compared.
    public sealed record CompareWords(VaultPerson Person, bool KeysChanged = false) : VaultKeyAct;

    public sealed record ShowMyWords : VaultKeyAct;

    public sealed record CheckAgain : VaultKeyAct;

    public sealed record CompareRestart : VaultKeyAct;

    public sealed record ChangeWithoutThem(IReadOnlyList<MemberKeys> Members) : VaultKeyAct;
}

public enum VaultNoteTone
{
    Info,
    Warning,
    Error,
}

// What a vault's page says about its key, what ends it, and the one thing this person can do about it here.
public sealed record VaultKeyNote(VaultNoteTone Tone, IReadOnlyList<VaultLine> Lines, VaultKeyAct? Act = null);

// Who reads the note: it says "you" where the reader is the one to act, and names the owner otherwise.
// Absence tells who was taken out since: a key can still wait for their words.
public sealed record VaultReader(TeamRole? Role, VaultPerson? Owner, Func<VaultPerson, VaultAbsence?>? Absence = null)
{
    public bool IsOwner => Role == TeamRole.Owner;

    public bool Manages => Role is TeamRole.Owner or TeamRole.Admin;
}

public static class VaultKeyNotes
{
    // Null when there is nothing to say: the vault opens, and so it does for whoever is added.
    public static VaultKeyNote? Of(VaultKey key, VaultReader reader)
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(reader);
        return key switch
        {
            VaultKey.Reading => Info("VaultKey_Reading"),
            VaultKey.NoKey { By.IsSelf: true } =>
                new VaultKeyNote(VaultNoteTone.Info, [new VaultLine("VaultKey_NoKeyYou")], new VaultKeyAct.CreateKey()),
            VaultKey.NoKey none => Info("VaultKey_NoKey", Who(none.By)),
            VaultKey.Starting starting => Of(starting.Wait),
            VaultKey.Unconfirmed unconfirmed => Ending("VaultKey_Closed", unconfirmed.Ends, reader),
            VaultKey.KeysChanged changed => new VaultKeyNote(
                VaultNoteTone.Warning,
                [
                    new VaultLine("VaultKey_KeysChanged", Who(changed.Person)),
                    new VaultLine("VaultKey_NewestWaits"),
                    .. Absent(changed.Person, reader),
                ],
                Compare(changed.Person, keysChanged: true)),
            VaultKey.WordsDiffer differ => new VaultKeyNote(
                VaultNoteTone.Warning,
                [
                    new VaultLine("VaultKey_WordsDiffer", Who(differ.Person)),
                    new VaultLine("VaultKey_NewestWaits"),
                    .. Absent(differ.Person, reader),
                ],
                Compare(differ.Person)),
            VaultKey.Refused refused => Ending("VaultKey_Refused", refused.Ends, reader),
            VaultKey.Held { NewcomersWait: { } ends } =>
                Ending("VaultKey_NewcomersWait", ends, reader) with { Tone = VaultNoteTone.Info },
            VaultKey.Held => null,
            _ => new VaultKeyNote(VaultNoteTone.Warning, [new VaultLine("VaultKey_Stopped")]),
        };
    }

    // What the team keys call says of a key this computer had: the vault's own state doesn't tell why it stopped, or that
    // it is due a change. A first vault has only this, and firstVaultOf names its team, whose card holds what is done.
    public static VaultKeyNote? Of(TeamKeysModel keys, VaultReader reader, string? firstVaultOf)
    {
        ArgumentNullException.ThrowIfNull(keys);
        ArgumentNullException.ThrowIfNull(reader);
        return keys.Status switch
        {
            null or TeamKeyStatus.Holder => null,
            TeamKeyStatus.ReadingKeys => Info("VaultKey_Reading"),
            TeamKeyStatus.NoKeys when firstVaultOf is not null => reader.IsOwner
                ? Info("VaultKey_FirstNoKeyYou") with { Act = new VaultKeyAct.CreateTeamKeys() }
                : Info("VaultKey_FirstNoKey"),
            TeamKeyStatus.NoKeys or TeamKeyStatus.NoHolderLeft or TeamKeyStatus.AwaitingAnotherAdmin =>
                firstVaultOf is { } team
                    ? Warning("VaultKey_FirstClosed", new VaultWord.Text(team))
                    : Warning("VaultKey_Stopped"),
            TeamKeyStatus.AwaitingConfirmation =>
                Warning("VaultKey_AwaitingConfirmation") with { Act = new VaultKeyAct.ShowMyWords() },
            TeamKeyStatus.Ended => new VaultKeyNote(VaultNoteTone.Error, [new VaultLine("VaultKey_Ended")]),
            TeamKeyStatus.UpdateNeeded => Warning("VaultKey_UpdateNeeded") with { Act = new VaultKeyAct.CheckAgain() },
            TeamKeyStatus.StoppedCatchUp => Warning("VaultKey_StoppedCatchUp"),
            TeamKeyStatus.RestoreWait => Info("VaultKey_RestoreWait"),
            TeamKeyStatus.RestartHeld => Warning("VaultKey_RestartHeld") with { Act = new VaultKeyAct.CompareRestart() },
            TeamKeyStatus.NewestWaits when keys.Snapshot?.NextVersionWaitsFor is { } waits => Of(
                waits.WordsDiffer ? new VaultKey.WordsDiffer(waits.Person) : new VaultKey.KeysChanged(waits.Person),
                reader),
            _ => Rotation(keys, reader),
        };
    }

    // For someone who has the vault's key: while the owner doesn't, it can go with the people who do (core ADR 0160).
    public static VaultKeyNote? OfOwner(TeamKeysModel keys, VaultPerson? owner)
    {
        ArgumentNullException.ThrowIfNull(keys);
        if (keys.Snapshot is not { Holder: true, HoldersKnown: true })
        {
            return null;
        }

        if (owner is null)
        {
            return Warning("VaultKey_OwnerUnlisted");
        }

        if (owner.IsSelf || keys.Member(owner.Account) is not { Holder: false } member)
        {
            return null;
        }

        var compares = keys.CanWrapCurrentVersion
            && member.Status is not (MemberKeyStatus.NoKeys or MemberKeyStatus.UpdateNeeded);
        return Info("VaultKey_OwnerCantOpen", Who(owner)) with
        {
            Act = compares ? Compare(owner, keysChanged: member.Status == MemberKeyStatus.Alert) : null,
        };
    }

    private static VaultKeyNote Rotation(TeamKeysModel keys, VaultReader reader)
    {
        if (keys.RotationWaitsFor is not { Count: > 0 } waits)
        {
            return Info("VaultKey_RotationDue");
        }

        if (!reader.Manages)
        {
            return Info("VaultKey_RotationWaitsManager");
        }

        return keys.RotationWaitsForConfirming is { Count: > 0 } unconfirmed
            ? Warning("VaultKey_RotationWaitsConfirm", All(unconfirmed))
            : Warning("VaultKey_RotationWaitsUpdate", All(waits)) with { Act = new VaultKeyAct.ChangeWithoutThem(waits) };
    }

    private static VaultKeyNote Of(VaultKeyWait wait) => wait switch
    {
        VaultKeyWait.CompareOwner compare => Warning("VaultKey_CompareOwner", Who(compare.Owner)) with
        {
            Act = Compare(compare.Owner),
        },
        VaultKeyWait.OwnerKeysChanged changed => Warning("VaultKey_OwnerKeysChanged", Who(changed.Owner)) with
        {
            Act = Compare(changed.Owner, keysChanged: true),
        },
        VaultKeyWait.OwnerWordsDiffer differ => Warning("VaultKey_OwnerWordsDiffer", Who(differ.Owner)) with
        {
            Act = Compare(differ.Owner),
        },
        VaultKeyWait.OwnerKeys keys => Info("VaultKey_OwnerKeys", Who(keys.Owner)),
        VaultKeyWait.OwnerUnknown => Warning("VaultKey_OwnerUnknown") with { Act = new VaultKeyAct.CreateKey() },
        _ => Info("VaultKey_StartsNextSync"),
    };

    private static VaultKeyNote Ending(string first, VaultKeyEnd end, VaultReader reader)
    {
        var (lines, act) = End(end, reader);
        return new VaultKeyNote(VaultNoteTone.Warning, [new VaultLine(first), .. lines], act);
    }

    // What has to happen, and by whom. Nothing is said to happen by itself unless an app does it with no person.
    private static (IReadOnlyList<VaultLine> Lines, VaultKeyAct? Act) End(VaultKeyEnd end, VaultReader reader)
    {
        var owner = new VaultWord.Owner(reader.Owner, StartsSentence: true);
        switch (end)
        {
            case VaultKeyEnd.Opens opens:
                return opens.People.All(person => person.IsSelf)
                    ? ([new VaultLine("VaultEnd_OpensYours")], null)
                    : ([new VaultLine("VaultEnd_Opens", Any(opens.People))], null);
            case VaultKeyEnd.SettleAlert settle:
                return (
                    [
                        new VaultLine("VaultEnd_SettleAlert", Who(settle.Person)),
                        .. Absent(settle.Person, reader) is { Count: > 0 } absent
                            ? absent
                            : [NeverMatch(settle.Person, reader)],
                    ],
                    Compare(settle.Person));
            case VaultKeyEnd.ConfirmFirst first:
                return (
                    [new VaultLine("VaultEnd_ConfirmFirst", new VaultWord.People(first.People, All: true))],
                    first.People is [var only] ? Compare(only) : null);
            case VaultKeyEnd.OwnerSetsUpKeys { Owner.IsSelf: true } sets:
                return ([new VaultLine("VaultEnd_YouSetUpKeys", Any(sets.By))], null);
            case VaultKeyEnd.OwnerSetsUpKeys sets:
                return ([new VaultLine("VaultEnd_OwnerSetsUpKeys", Who(sets.Owner), Any(sets.By))], null);
            case VaultKeyEnd.Confirm { Person.IsSelf: true } confirm:
                return ([new VaultLine("VaultEnd_ConfirmsYou", Any(confirm.By))], new VaultKeyAct.ShowMyWords());
            case VaultKeyEnd.Confirm confirm when confirm.By.Any(person => person.IsSelf):
                return ([new VaultLine("VaultEnd_YouConfirm", Who(confirm.Person))], Compare(confirm.Person));
            case VaultKeyEnd.Confirm confirm:
                return ([new VaultLine("VaultEnd_Confirms", Who(confirm.Person), Any(confirm.By))], null);
            case VaultKeyEnd.MakeAdmin admin:
                return (
                    [
                        reader.IsOwner
                            ? new VaultLine("VaultEnd_YouMakeAdmin", Any(admin.People))
                            : new VaultLine("VaultEnd_OwnerMakesAdmin", owner, Any(admin.People)),
                        .. Otherwise(admin.People, admin.Otherwise, reader),
                    ],
                    null);
            case VaultKeyEnd.Compare compare when reader.IsOwner:
                return ([new VaultLine("VaultEnd_YouCompare", Who(compare.With))], Compare(compare.With));
            case VaultKeyEnd.Compare { With.IsSelf: true }:
                return ([new VaultLine("VaultEnd_OwnerComparesYou", owner)], new VaultKeyAct.ShowMyWords());
            case VaultKeyEnd.Compare compare:
                return ([new VaultLine("VaultEnd_OwnerCompares", owner, Who(compare.With))], null);
            case VaultKeyEnd.HolderSigns holder:
                return ([HolderSigns(holder.People, reader), .. Otherwise(holder.People, holder.Otherwise, reader)], null);
            case VaultKeyEnd.AddBack back:
                return (
                    [
                        reader.IsOwner
                            ? new VaultLine("VaultEnd_YouAddBack", Who(back.Person))
                            : new VaultLine("VaultEnd_OwnerAddsBack", owner, Who(back.Person)),
                    ],
                    null);
            default:
                return (
                    [reader.IsOwner ? new VaultLine("VaultEnd_YouLostKey") : new VaultLine("VaultEnd_KeyLost", owner)],
                    null);
        }
    }

    private static IReadOnlyList<VaultLine> Absent(VaultPerson person, VaultReader reader) =>
        reader.Absence?.Invoke(person) is { } absence ? [VaultPeople.Gone(person, absence)] : [];

    private static VaultLine NeverMatch(VaultPerson person, VaultReader reader) => new(
        person.Account == reader.Owner?.Account ? "VaultEnd_NeverMatchOwner"
        : reader.Manages ? "VaultEnd_NeverMatchRemove"
        : "VaultEnd_NeverMatchManager");

    private static VaultLine HolderSigns(IReadOnlyList<VaultPerson> people, VaultReader reader)
    {
        IReadOnlyList<VaultPerson> others = [.. people.Where(person => !person.IsSelf)];
        if (others.Count == 0)
        {
            return new VaultLine("VaultEnd_OpenOnYours");
        }

        // Whoever used the key first is named first, so this account's other computers keep their place.
        var computers = new VaultWord.Phrase(new VaultLine(
            others.Count == people.Count ? "VaultComputers_Theirs"
            : people[0].IsSelf ? "VaultComputers_YoursFirst"
            : "VaultComputers_YoursLast",
            Any(others)));
        return reader.IsOwner
            ? new VaultLine("VaultEnd_YouCompareHolder", computers)
            : new VaultLine("VaultEnd_OwnerComparesHolder", computers, new VaultWord.Owner(reader.Owner, StartsSentence: false));
    }

    private static IReadOnlyList<VaultLine> Otherwise(
        IReadOnlyList<VaultPerson> people,
        VaultKeyElse otherwise,
        VaultReader reader)
    {
        var owner = new VaultWord.Owner(reader.Owner, StartsSentence: false);
        if (otherwise is VaultKeyElse.AddBack back)
        {
            return
            [
                reader.IsOwner
                    ? new VaultLine("VaultElse_YouAddBack", Who(back.Person))
                    : new VaultLine("VaultElse_OwnerAddsBack", owner, Who(back.Person)),
            ];
        }

        // This account's other computers count too, whoever the people are.
        var whose = people.All(person => person.IsSelf) ? "Yours" : "All";
        var delete = reader.IsOwner
            ? new VaultLine("VaultElse_YouDelete" + whose)
            : new VaultLine("VaultElse_OwnerDeletes" + whose, owner);
        return otherwise is VaultKeyElse.DeleteOnceRefused ? [delete, new VaultLine("VaultElse_CheckAllFirst")] : [delete];
    }

    private static VaultKeyAct.CompareWords? Compare(VaultPerson person, bool keysChanged = false) =>
        person.IsSelf ? null : new VaultKeyAct.CompareWords(person, keysChanged);

    private static VaultKeyNote Info(string key, params IReadOnlyList<VaultWord> words) =>
        new(VaultNoteTone.Info, [new VaultLine(key, words)]);

    private static VaultKeyNote Warning(string key, params IReadOnlyList<VaultWord> words) =>
        new(VaultNoteTone.Warning, [new VaultLine(key, words)]);

    private static VaultWord.Person Who(VaultPerson person) => new(person);

    private static VaultWord.People Any(IReadOnlyList<VaultPerson> people) => new(people);

    private static VaultWord.People All(IReadOnlyList<MemberKeys> members) =>
        new([.. members.Select(VaultPeople.Of)], All: true);
}
