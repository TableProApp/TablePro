namespace TablePro.App.Model;

// Tells a screen reader who came and went, at most once in ten seconds. People are kept by account, with their names.
public sealed class LivePeopleAnnouncer(
    Action<IReadOnlyList<string>, IReadOnlyList<string>> say,
    TimeProvider? clock = null)
{
    public static readonly TimeSpan Interval = TimeSpan.FromSeconds(10);

    private readonly TimeProvider _clock = clock ?? TimeProvider.System;
    private IReadOnlyDictionary<string, string>? _said;
    private IReadOnlyDictionary<string, string>? _now;
    private bool _waiting;

    // The first call only says who was here before.
    public async void Follow(IReadOnlyDictionary<string, string> people)
    {
        ArgumentNullException.ThrowIfNull(people);
        _now = people;
        _said ??= people;
        if (_waiting || !SayChanges())
        {
            return;
        }

        _waiting = true;
        do
        {
            await Task.Delay(Interval, _clock).ConfigureAwait(true);
        }
        while (SayChanges());
        _waiting = false;
    }

    public void Forget() => (_said, _now) = (null, null);

    // False when nothing is left to say.
    private bool SayChanges()
    {
        if (_now is not { } now || _said is not { } said)
        {
            return false;
        }

        string[] joined = [.. now.Where(person => !said.ContainsKey(person.Key)).Select(person => person.Value).Order()];
        string[] left = [.. said.Where(person => !now.ContainsKey(person.Key)).Select(person => person.Value).Order()];
        _said = now;
        if (joined.Length == 0 && left.Length == 0)
        {
            return false;
        }

        say(joined, left);
        return true;
    }
}
