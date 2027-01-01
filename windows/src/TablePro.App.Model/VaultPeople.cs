using TablePro.Interop;

namespace TablePro.App.Model;

// What someone who was taken out is no longer in.
public enum VaultAbsence
{
    Vault,
    Team,
}

// The words a key waits for. NewKeys: the person compares keys on offer, not the ones known here.
public sealed record VaultComparison(MemberKeys Person, bool NewKeys, VaultLine? Gone);

public static class VaultPeople
{
    // Null when neither the name nor the email is known here: an older server tells them only to the team's managers.
    public static string? NameOf(VaultPerson person)
    {
        ArgumentNullException.ThrowIfNull(person);
        return !string.IsNullOrWhiteSpace(person.Name) ? person.Name
            : !string.IsNullOrWhiteSpace(person.Email) ? person.Email
            : null;
    }

    // Whether the name alone doesn't tell this person from another one.
    public static bool SharesName(VaultPerson person, IEnumerable<VaultPerson> people)
    {
        ArgumentNullException.ThrowIfNull(people);
        return NameOf(person) is { } name && people.Any(other => other.Account != person.Account
            && string.Equals(NameOf(other)?.Trim(), name.Trim(), StringComparison.OrdinalIgnoreCase));
    }

    public static VaultPerson Of(MemberKeys member)
    {
        ArgumentNullException.ThrowIfNull(member);
        return new VaultPerson(member.Account, member.Name, member.Email, member.IsSelf);
    }

    // The key dialogs take a member of the team's keys. The vault's list can come first, and the words are read by account.
    public static MemberKeys Keys(VaultMember member)
    {
        ArgumentNullException.ThrowIfNull(member);
        return Keys(member.Person, member.Role, MemberKeyStatus.AwaitingConfirmation);
    }

    public static MemberKeys Keys(VaultPerson person, TeamRole role, MemberKeyStatus status)
    {
        ArgumentNullException.ThrowIfNull(person);
        return new MemberKeys(person.Account, person.Name, person.Email, person.IsSelf, role, status, false);
    }

    public static VaultLine Gone(VaultPerson person, VaultAbsence absence) =>
        new("VaultPersonGone_" + absence, new VaultWord.Person(person));

    // Null for someone who opens the vault: only what is in the way is said.
    public static VaultLine? Status(VaultMember member, MemberKeyStatus? keys, string team)
    {
        ArgumentNullException.ThrowIfNull(member);
        var you = member.Person.IsSelf ? "You" : string.Empty;
        if (!member.HasSeat)
        {
            return new VaultLine("VaultPerson_NoSeat" + you, new VaultWord.Text(team), new VaultWord.Role(member.Role));
        }

        if (!member.HasKeys)
        {
            return new VaultLine("VaultPerson_NoKeys" + you);
        }

        return keys switch
        {
            null or MemberKeyStatus.Holder => null,
            MemberKeyStatus.NoKeys => new VaultLine("VaultPerson_NoKeys" + you),
            MemberKeyStatus.AwaitingConfirmation => new VaultLine("VaultPerson_Unconfirmed" + you),
            { } status => new VaultLine("TeamMemberStatus_" + status),
        };
    }

    // Two people without a name are told apart by the end of their account.
    public static string ShortId(VaultPerson person)
    {
        ArgumentNullException.ThrowIfNull(person);
        return person.Account.Length > 6 ? person.Account[^6..] : person.Account;
    }
}
