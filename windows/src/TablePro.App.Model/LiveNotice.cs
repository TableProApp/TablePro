using TablePro.Interop;

namespace TablePro.App.Model;

// What editing together has to say above the text. One at a time, and what keeps the person from going on comes first.
public abstract record LiveNotice
{
    private LiveNotice()
    {
    }

    // HadJoined is false when it never began.
    public sealed record Ended(string Code, bool HadJoined) : LiveNotice;

    public sealed record Stopped(string Code, bool HadJoined) : LiveNotice;

    public sealed record Conflict : LiveNotice;

    public sealed record OlderKey : LiveNotice;

    public sealed record TextMoved : LiveNotice;

    public sealed record SendingStopped : LiveNotice;

    public sealed record TooLong : LiveNotice;

    public sealed record NotStored : LiveNotice;

    public sealed record ChangedWhileAway : LiveNotice;

    public sealed record Uncompared(IReadOnlyList<string> Accounts) : LiveNotice
    {
        public bool Equals(Uncompared? other) => other is not null && Accounts.SequenceEqual(other.Accounts);

        public override int GetHashCode() => Accounts.Count;
    }

    public sealed record Unconfirmed : LiveNotice;

    public bool CanDismiss => this is Ended or TextMoved or ChangedWhileAway or Unconfirmed;

    public static LiveNotice? Of(LiveState state, LiveReading read)
    {
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(read);
        return state switch
        {
            { Phase: LivePhase.Stopped { CanJoinAgain: true } stopped } => new Stopped(stopped.Code, read.HasJoined),
            { Conflict: true } => new Conflict(),
            _ when state.Undecided || read.IsUnderOlderKey => new OlderKey(),
            _ when read.HasMovedText => new TextMoved(),
            { SendingStopped: true } => new SendingStopped(),
            { TooLong: true } => new TooLong(),
            { NotStored: not null } => new NotStored(),
            _ when read.HasChangedWhileAway => new ChangedWhileAway(),
            _ when state.People.Any(person => person.Uncompared) => new Uncompared(
                [.. state.People.Where(person => person.Uncompared).Select(person => person.Account).Distinct()]),
            { Unconfirmed: true } when !read.HasReadUnconfirmed => new Unconfirmed(),
            _ => null,
        };
    }
}

// What the person has still to read, has read, or was in.
public sealed record LiveReading
{
    public bool HasJoined { get; init; }

    public bool IsUnderOlderKey { get; init; }

    public bool HasMovedText { get; init; }

    public bool HasChangedWhileAway { get; init; }

    public bool HasReadUnconfirmed { get; init; }
}
