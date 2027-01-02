using TablePro.Interop;

namespace TablePro.App.Model;

// Tells a screen reader where editing together stands when that changes, and who came and went at most once in ten
// seconds. People are kept by account, with their names.
public sealed class LivePeopleAnnouncer(
    Action<LivePhase, IReadOnlyList<string>> stand,
    Action<IReadOnlyList<string>, IReadOnlyList<string>> say,
    TimeProvider? clock = null)
{
    public static readonly TimeSpan Interval = TimeSpan.FromSeconds(10);

    private readonly TimeProvider _clock = clock ?? TimeProvider.System;
    private LivePhase? _phase;
    private IReadOnlyDictionary<string, string>? _said;
    private IReadOnlyDictionary<string, string>? _now;
    private bool _waiting;

    public async void Follow(LivePhase phase, IReadOnlyDictionary<string, string> people)
    {
        ArgumentNullException.ThrowIfNull(people);
        // Soon over.
        if (phase is LivePhase.CatchingUp)
        {
            return;
        }

        // It has a message of its own.
        if (phase is LivePhase.Stopped)
        {
            _phase = null;
            return;
        }

        var isTogether = phase is LivePhase.Together;
        if (phase != _phase)
        {
            _phase = phase;
            // This names everyone who is here.
            (_said, _now) = isTogether ? (people, people) : (_said, _said);
            stand(phase, [.. people.Values.Order()]);
            return;
        }

        // Offline nobody knows who left.
        if (!isTogether)
        {
            return;
        }

        _now = people;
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

    public void Forget() => (_phase, _said, _now) = (null, null, null);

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
