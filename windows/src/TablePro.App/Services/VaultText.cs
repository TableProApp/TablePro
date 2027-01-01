using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// Vaults in words, as the macOS app's vault pages word them.
internal static class VaultText
{
    public static string Name(VaultPerson person)
    {
        ArgumentNullException.ThrowIfNull(person);
        return VaultPeople.NameOf(person)
            ?? (person.IsSelf ? Strings.Get("VaultYou") : Strings.Format("VaultUnknownPerson", VaultPeople.ShortId(person)));
    }

    // With the email too, where the person here has to tell who it really is.
    public static string FullName(VaultPerson person)
    {
        ArgumentNullException.ThrowIfNull(person);
        return VaultPeople.NameOf(person) is null ? Name(person) : TeamText.FullName(new ShownAs(person.Name, person.Email));
    }

    public static string NameAmong(VaultPerson person, IEnumerable<VaultPerson> people) =>
        VaultPeople.SharesName(person, people) ? FullName(person) : Name(person);

    public static string Title(VaultPerson person) => person.IsSelf && VaultPeople.NameOf(person) is { } name
        ? Strings.Format("TeamMemberYou", name)
        : Name(person);

    public static string Role(TeamRole role) => Strings.Get("VaultRole_" + role);

    public static string Permission(VaultMember member)
    {
        ArgumentNullException.ThrowIfNull(member);
        return member.HasSeat ? Role(member.Role) : Strings.Get("VaultNoAccess");
    }

    public static string? Say(VaultLine? line) =>
        line is null ? null : Strings.Format(line.Key, [.. line.Words.Select(Word)]);

    public static string Say(IEnumerable<VaultLine> lines) => Strings.Sentences([.. lines.Select(Say)]);

    public static string ActKey(VaultKeyAct act) => act switch
    {
        VaultKeyAct.CreateKey => "VaultKeyAct_CreateKey",
        VaultKeyAct.CreateTeamKeys => "TeamCreateKeys",
        VaultKeyAct.CompareWords => "VaultKeyAct_CompareWords",
        VaultKeyAct.ShowMyWords => "VaultKeyAct_ShowMyWords",
        VaultKeyAct.CheckAgain => "VaultKeyAct_CheckAgain",
        VaultKeyAct.CompareRestart => "VaultKeyAct_CompareRestart",
        VaultKeyAct.ChangeWithoutThem => "VaultKeyAct_ChangeWithoutThem",
        _ => throw new ArgumentOutOfRangeException(nameof(act), act, null),
    };

    private static string? Word(VaultWord word) => word switch
    {
        VaultWord.Text text => text.Value,
        VaultWord.Person person => Name(person.Who),
        VaultWord.People people => Names(people.Who, people.All),
        VaultWord.Owner owner => owner.Who is { } who
            ? Name(who)
            : Strings.Get(owner.StartsSentence ? "VaultOwnerUnnamedFirst" : "VaultOwnerUnnamed"),
        VaultWord.Role role => Role(role.Value),
        VaultWord.Phrase phrase => Say(phrase.Line),
        _ => throw new ArgumentOutOfRangeException(nameof(word), word, null),
    };

    // "Ana, Ben, or you": this person comes last, as English has it.
    public static string Names(IReadOnlyList<VaultPerson> people, bool all)
    {
        ArgumentNullException.ThrowIfNull(people);
        List<string> names = [.. people.Where(person => !person.IsSelf).Select(Name)];
        if (names.Count < people.Count)
        {
            names.Add(Strings.Get("VaultYouInList"));
        }

        return all ? Strings.ListAnd(names) : Strings.ListOr(names);
    }

    // How a row names a vault's people and what this person may do there.
    public static string Detail(TeamVault vault)
    {
        ArgumentNullException.ThrowIfNull(vault);
        var self = vault.People.FirstOrDefault(member => member.Person.IsSelf);
        return Strings.List(
        [
            self is not null ? Permission(self) : vault.Role is { } role ? Role(role) : Strings.Get("VaultNotInIt"),
            Strings.Plural("VaultPeopleCount", vault.People.Count, vault.People.Count),
        ]);
    }

    public static string PeopleNote(TeamVault vault)
    {
        ArgumentNullException.ThrowIfNull(vault);
        return Strings.Sentences(
            Strings.Get("VaultPermissionsNote"),
            vault.IsFirst ? Strings.Get("VaultFirstNote") : null,
            vault.People.Any(member => !member.Person.IsSelf && VaultPeople.NameOf(member.Person) is null)
                ? Strings.Get("VaultUnnamedNote")
                : null);
    }

    // Whoever has the vault's key alone is told so when they make it (core ADR 0160).
    public static string OnlyHolder(VaultPerson owner)
    {
        ArgumentNullException.ThrowIfNull(owner);
        return owner.IsSelf ? Strings.Get("NewVaultOnlyYou") : Strings.Format("NewVaultOnlyYouAndOwner", Name(owner));
    }

    // Why there is no new vault yet. Not found is the team here, never the vault.
    public static string MakeFailure(CoreError error, bool mayExist)
    {
        ArgumentNullException.ThrowIfNull(error);
        return Strings.Sentences(
            error.Code == "sync.not_found" ? Strings.Get("NewVaultNotTaken") : Failure(error, naming: true),
            mayExist ? Strings.Get("NewVaultMayExist") : null);
    }

    public static string FailureTitle(VaultFailure failure, string vault)
    {
        ArgumentNullException.ThrowIfNull(failure);
        return Strings.Format(
            "VaultFailed_" + failure.Work,
            failure.Person is { } person ? Name(person) : vault);
    }

    // The codes a vault words in its own way; the rest read as everywhere. Naming: the change sent a name, the one value
    // the server can refuse there.
    public static string Failure(CoreError error, VaultPerson? person = null, bool naming = false)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Code switch
        {
            "sync.person_needs_seat" when person is not null => Strings.Format("VaultError_PersonNeedsSeat", Name(person)),
            "sync.first_vault" when person is not null => Strings.Format("VaultError_RoleChanged", Name(person)),
            "sync.feature_required" or "sync.license_expired" => Strings.Get("VaultError_NoChanges"),
            "sync.validation_failed" when naming => Strings.Get("VaultError_Name"),
            "sync.not_found" => Strings.Get("VaultGone"),
            _ => Strings.Error(error),
        };
    }

    public static string Removal(VaultRemoval removal)
    {
        ArgumentNullException.ThrowIfNull(removal);
        var name = Name(removal.Member.Person);
        if (removal.Risk is not { } risk)
        {
            return Strings.Format("VaultRemoveMessage", name);
        }

        IReadOnlyList<VaultPerson> others = [.. risk.Confirmers.Where(person => !person.IsSelf)];
        return Paragraphs(
            Strings.Format("VaultRemoveRisk", name),
            risk.Confirmers.Count == 0
                ? Strings.Get("VaultRemoveNobodyConfirms")
                : Strings.Sentences(
                    others.Count < risk.Confirmers.Count ? Strings.Get("VaultEnd_OpenOnYours") : null,
                    others.Count > 0 ? Strings.Format("VaultRemoveConfirmFirst", Names(others, all: false), name) : null));
    }

    public static string Leaving(VaultLeaving leaving)
    {
        ArgumentNullException.ThrowIfNull(leaving);
        return Paragraphs(
            leaving.OnlyHolder ? Strings.Get("VaultLeaveOnlyHolder") : null,
            Strings.Sentences(
                Strings.Get("VaultLeaveMessage"),
                leaving.OnlyHolder ? null : Strings.Get("VaultLeaveBack")),
            Kept(leaving.Unsent));
    }

    public static string Deletion(bool isUsed, int unsent) =>
        Paragraphs(Strings.Get(isUsed ? "VaultDeleteMessage" : "VaultDeleteUnusedMessage"), Kept(unsent));

    private static string? Kept(int unsent) => unsent == 0 ? null : Strings.Plural("VaultUnsentStays", unsent, unsent);

    private static string Paragraphs(params string?[] parts) =>
        string.Join("\n\n", parts.Where(part => !string.IsNullOrEmpty(part)));
}
