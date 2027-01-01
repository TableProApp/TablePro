using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    public static TeamVaultList Vaults(Native.TeamVaultsInfo list) => new(
        [.. list.Vaults.Select(Vault)],
        list.Limit is { } limit ? checked((int)limit) : null,
        list.CanMake,
        list.TeamPeople is { } people
            ? [.. people.Select(person => new TeamPerson(
                Person(person.Person),
                person.Role is { } role ? Role(role) : null,
                person.HasSeat))]
            : null);

    private static TeamVault Vault(Native.VaultInfo vault) => new(
        vault.Id,
        vault.Name,
        vault.IsFirst,
        vault.Role is { } role ? Role(role) : null,
        [.. vault.People.Select(member =>
            new VaultMember(Person(member.Person), Role(member.Role), member.HasSeat, member.HasKeys))],
        vault.CanDelete);

    public static VaultPerson Person(Native.VaultPersonInfo person) =>
        new(person.Account, person.Name, person.Email, person.IsSelf);

    private static IReadOnlyList<VaultPerson> People(IEnumerable<Native.VaultPersonInfo> people) => [.. people.Select(Person)];

    public static Native.TeamRoleTag Role(TeamRole role) => role switch
    {
        TeamRole.Owner => Native.TeamRoleTag.Owner,
        TeamRole.Admin => Native.TeamRoleTag.Admin,
        TeamRole.Editor => Native.TeamRoleTag.Editor,
        _ => Native.TeamRoleTag.Member,
    };

    public static VaultKey Key(Native.VaultKeyInfo key) => key switch
    {
        Native.VaultKeyInfo.Reading => new VaultKey.Reading(),
        Native.VaultKeyInfo.NoKey none => new VaultKey.NoKey(Person(none.By)),
        Native.VaultKeyInfo.Starting starting => new VaultKey.Starting(Wait(starting.Wait)),
        Native.VaultKeyInfo.Unconfirmed unconfirmed => new VaultKey.Unconfirmed(End(unconfirmed.Ends)),
        Native.VaultKeyInfo.KeysChanged changed => new VaultKey.KeysChanged(Person(changed.Person)),
        Native.VaultKeyInfo.WordsDiffer differ => new VaultKey.WordsDiffer(Person(differ.Person)),
        Native.VaultKeyInfo.Refused refused => new VaultKey.Refused(End(refused.Ends)),
        Native.VaultKeyInfo.Held held => new VaultKey.Held(held.NewcomersWait is { } wait ? End(wait) : null),
        Native.VaultKeyInfo.Stopped => new VaultKey.Stopped(),
        _ => throw new ArgumentOutOfRangeException(nameof(key)),
    };

    private static VaultKeyWait Wait(Native.VaultKeyWaitInfo wait) => wait switch
    {
        Native.VaultKeyWaitInfo.Pass => new VaultKeyWait.Pass(),
        Native.VaultKeyWaitInfo.CompareOwner compare => new VaultKeyWait.CompareOwner(Person(compare.Owner)),
        Native.VaultKeyWaitInfo.OwnerKeysChanged changed => new VaultKeyWait.OwnerKeysChanged(Person(changed.Owner)),
        Native.VaultKeyWaitInfo.OwnerWordsDiffer differ => new VaultKeyWait.OwnerWordsDiffer(Person(differ.Owner)),
        Native.VaultKeyWaitInfo.OwnerKeys keys => new VaultKeyWait.OwnerKeys(Person(keys.Owner)),
        Native.VaultKeyWaitInfo.OwnerUnknown => new VaultKeyWait.OwnerUnknown(),
        _ => throw new ArgumentOutOfRangeException(nameof(wait)),
    };

    private static VaultKeyEnd End(Native.VaultKeyEndInfo end) => end switch
    {
        Native.VaultKeyEndInfo.Opens opens => new VaultKeyEnd.Opens(People(opens.People)),
        Native.VaultKeyEndInfo.SettleAlert settle => new VaultKeyEnd.SettleAlert(Person(settle.Person)),
        Native.VaultKeyEndInfo.ConfirmFirst first => new VaultKeyEnd.ConfirmFirst(People(first.People)),
        Native.VaultKeyEndInfo.OwnerSetsUpKeys owner => new VaultKeyEnd.OwnerSetsUpKeys(Person(owner.Owner), People(owner.By)),
        Native.VaultKeyEndInfo.Confirm confirm => new VaultKeyEnd.Confirm(Person(confirm.Person), People(confirm.By)),
        Native.VaultKeyEndInfo.MakeAdmin admin => new VaultKeyEnd.MakeAdmin(People(admin.People), Else(admin.Otherwise)),
        Native.VaultKeyEndInfo.Compare compare => new VaultKeyEnd.Compare(Person(compare.With)),
        Native.VaultKeyEndInfo.HolderSigns holder => new VaultKeyEnd.HolderSigns(People(holder.People), Else(holder.Otherwise)),
        Native.VaultKeyEndInfo.AddBack back => new VaultKeyEnd.AddBack(Person(back.Person)),
        Native.VaultKeyEndInfo.KeyLost => new VaultKeyEnd.KeyLost(),
        _ => throw new ArgumentOutOfRangeException(nameof(end)),
    };

    private static VaultKeyElse Else(Native.VaultKeyElseInfo otherwise) => otherwise switch
    {
        Native.VaultKeyElseInfo.AddBack back => new VaultKeyElse.AddBack(Person(back.Person)),
        Native.VaultKeyElseInfo.DeleteOnceRefused => new VaultKeyElse.DeleteOnceRefused(),
        Native.VaultKeyElseInfo.Delete => new VaultKeyElse.Delete(),
        _ => throw new ArgumentOutOfRangeException(nameof(otherwise)),
    };
}
