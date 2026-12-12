namespace TablePro.Editor.Model;

// UTF-16 units of the document, or of a snippet's own text before it goes in.
public readonly record struct SnippetSpan(int Start, int Length)
{
    public int End => Start + Length;
}

// Every copy of one field, where it sits in the snippet's text; a choice field starts at its first choice.
public sealed record EditorSnippetField(IReadOnlyList<SnippetSpan> Ranges, IReadOnlyList<string> Choices);

// Text holds '\n' breaks only, as the document does. Fields come in Tab order; a null Final ends at the text's end.
public sealed record EditorSnippet(string Text, IReadOnlyList<EditorSnippetField> Fields, SnippetSpan? Final);

// The fields of a snippet being filled in, tracked through every edit as the macOS editor's SnippetSession is: typing
// at an edge grows only the current field, and an edit across a field's edge ends the session.
public sealed class SnippetSession
{
    private List<Field> _fields;

    // The current field was typed away: Current names the field after it, which the next Tab selects.
    private bool _currentIsGone;

    private SnippetSession(List<Field> fields, SnippetSpan final, SnippetSpan span)
    {
        _fields = fields;
        Final = final;
        Span = span;
    }

    public SnippetSpan Final { get; private set; }

    public SnippetSpan Span { get; private set; }

    public int Current { get; private set; }

    public int FieldCount => _fields.Count;

    // Empty once the current field was typed away.
    public IReadOnlyList<SnippetSpan> CurrentRanges => CurrentField?.Ranges ?? [];

    public IReadOnlyList<string> CurrentChoices => CurrentField?.Choices ?? [];

    public IEnumerable<SnippetSpan> AllRanges => _fields.SelectMany(field => field.Ranges);

    private Field? CurrentField => !_currentIsGone && Current < _fields.Count ? _fields[Current] : null;

    internal IReadOnlyList<SnippetSpan> RangesOf(int field) => _fields[field].Ranges;

    // Null when no field has a range, so there is nothing to visit.
    internal static SnippetSession? Start(EditorSnippet snippet, int at)
    {
        var fields = snippet.Fields
            .Select(field => new Field(
                [.. field.Ranges.Select(range => range with { Start = range.Start + at }).OrderBy(copy => copy.Start)],
                field.Choices))
            .Where(field => field.Ranges.Count > 0)
            .ToList();
        if (fields.Count == 0)
        {
            return null;
        }
        var final = snippet.Final ?? new SnippetSpan(snippet.Text.Length, 0);
        var span = new SnippetSpan(at, snippet.Text.Length);
        return new SnippetSession(fields, final with { Start = final.Start + at }, span);
    }

    // False once Tab has passed the last field: the final stop ends the session.
    internal bool Advance()
    {
        var next = _currentIsGone ? Current : Current + 1;
        if (next >= _fields.Count)
        {
            return false;
        }
        Current = next;
        _currentIsGone = false;
        return true;
    }

    internal void Retreat()
    {
        Current = Math.Max(Current - 1, 0);
        _currentIsGone = false;
    }

    internal bool Contains(Selection selection) => selection.Start >= Span.Start && selection.End <= Span.End;

    // False when the edit leaves nothing sound to track: it replaced the whole snippet, as undoing the insertion does,
    // crossed a field's edge, or took every field. Typing over a field that is the whole snippet keeps it.
    internal bool Apply(SnippetSpan edit, int length, bool isUndo)
    {
        var active = CurrentField?.Ranges ?? [];
        if (edit.Length > 0 && edit.Start <= Span.Start && edit.End >= Span.End && (isUndo || !active.Contains(edit)))
        {
            return false;
        }
        var (spanKept, span) = Adjust(Span, edit, length, growsAtEdges: true, growsAtStart: true);
        if (spanKept != Outcome.Kept)
        {
            return false;
        }
        var kept = new List<Field>(_fields.Count);
        var current = Current;
        var currentIsGone = _currentIsGone;
        for (var index = 0; index < _fields.Count; index++)
        {
            var field = _fields[index];
            var isActive = index == Current && !_currentIsGone;
            var ranges = new List<SnippetSpan>(field.Ranges.Count);
            foreach (var range in field.Ranges)
            {
                var growsAtEdges = isActive || Encloses(range, active, edit.Start);
                // Typing at the end of one copy that touches the next belongs to the first: the second shifts.
                var followsCopy = active.Any(copy => copy != range && copy.End == range.Start);
                var (outcome, adjusted) = Adjust(range, edit, length, growsAtEdges, growsAtStart: !followsCopy);
                if (outcome == Outcome.Crossed)
                {
                    return false;
                }
                if (outcome == Outcome.Kept)
                {
                    ranges.Add(adjusted);
                }
            }
            if (ranges.Count == 0)
            {
                if (index < Current)
                {
                    current--;
                }
                if (isActive)
                {
                    currentIsGone = true;
                }
                continue;
            }
            kept.Add(field with { Ranges = ranges });
        }
        if (kept.Count == 0)
        {
            return false;
        }
        var (finalKept, final) = Adjust(Final, edit, length, growsAtEdges: false, growsAtStart: false);
        Final = finalKept == Outcome.Kept ? final : new SnippetSpan(edit.Start + length, 0);
        _fields = kept;
        Current = current;
        _currentIsGone = currentIsGone;
        Span = span;
        return true;
    }

    // A field that holds the active one grows with it, so text typed at their shared edge stays inside both. An empty
    // field holds nothing: two empty fields at one spot are neighbours.
    private static bool Encloses(SnippetSpan outer, IReadOnlyList<SnippetSpan> active, int point) =>
        outer.Length > 0 && active.Any(inner => inner.Start >= outer.Start && inner.End <= outer.End
            && inner.Start <= point && point <= inner.End);

    // Typing at an edge grows only the active field, so text typed after an empty field never joins the next one.
    private static (Outcome Outcome, SnippetSpan Span) Adjust(
        SnippetSpan tracked,
        SnippetSpan edit,
        int length,
        bool growsAtEdges,
        bool growsAtStart)
    {
        var delta = length - edit.Length;
        var start = tracked.Start;
        var end = tracked.End;
        if (edit.Length == 0)
        {
            var point = edit.Start;
            if (point < start)
            {
                return (Outcome.Kept, tracked with { Start = start + delta });
            }
            if (point > end)
            {
                return (Outcome.Kept, tracked);
            }
            var growsHere = point == start ? growsAtEdges && growsAtStart : growsAtEdges;
            if ((point > start && point < end) || growsHere)
            {
                return (Outcome.Kept, tracked with { Length = tracked.Length + length });
            }
            return point == start ? (Outcome.Kept, tracked with { Start = start + length }) : (Outcome.Kept, tracked);
        }
        if (edit.End <= start)
        {
            return (Outcome.Kept, tracked with { Start = start + delta });
        }
        if (edit.Start >= end)
        {
            return (Outcome.Kept, tracked);
        }
        if (edit.Start >= start && edit.End <= end)
        {
            return (Outcome.Kept, tracked with { Length = tracked.Length + delta });
        }
        return edit.Start <= start && edit.End >= end ? (Outcome.Swallowed, default) : (Outcome.Crossed, default);
    }

    private enum Outcome
    {
        Kept,
        Swallowed,
        Crossed,
    }

    private sealed record Field(IReadOnlyList<SnippetSpan> Ranges, IReadOnlyList<string> Choices);
}
