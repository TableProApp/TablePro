namespace TablePro.Editor.Model;

// A snippet's fields, filled in with Tab and Shift+Tab as the macOS editor does (TextViewController+Snippets.swift).
public sealed partial class EditorModel
{
    private SnippetSession? _snippet;

    // A snippet began, moved to another field or ended.
    public event EventHandler? SnippetChanged;

    // Null outside a snippet.
    public SnippetSession? Snippet => _snippet;

    // Typing in a mirrored field leaves a caret in every copy, which a completion treats as one caret.
    public bool CaretsAreSnippetCopies
    {
        get
        {
            if (_snippet?.CurrentRanges is not { Count: > 1 } copies || _selections.Count != copies.Count)
            {
                return false;
            }
            var offset = -1;
            for (var i = 0; i < copies.Count; i++)
            {
                var caret = _selections[i];
                if (!caret.IsEmpty || caret.Active < copies[i].Start || caret.Active > copies[i].End)
                {
                    return false;
                }
                var at = caret.Active - copies[i].Start;
                if (offset >= 0 && offset != at)
                {
                    return false;
                }
                offset = at;
            }
            return true;
        }
    }

    // One undo step over start..end. Every copy of the first field is selected, or the final stop when there is none.
    public void InsertSnippet(EditorSnippet snippet, int start, int end)
    {
        ArgumentNullException.ThrowIfNull(snippet);
        if (snippet.Text.Contains('\r', StringComparison.Ordinal) || !Fits(snippet))
        {
            throw new ArgumentException("a snippet's text holds '\\n' breaks and its ranges lie inside it", nameof(snippet));
        }
        EndSnippet();
        start = Clamp(start);
        end = Math.Max(start, Clamp(end));
        Document.Undo.Begin(EditKind.Other, _selections.ToList());
        _applying++;
        try
        {
            if (end > start || snippet.Text.Length > 0)
            {
                Document.Replace(start, end - start, snippet.Text);
            }
            _snippet = SnippetSession.Start(snippet, start);
            if (_snippet is { } session)
            {
                SetSelections(Selected(session.CurrentRanges), 0);
            }
            else
            {
                var final = snippet.Final ?? new SnippetSpan(snippet.Text.Length, 0);
                SetSelections([new Selection(start + final.Start, start + final.End)]);
            }
        }
        finally
        {
            _applying--;
            Document.Undo.End(_selections.ToList());
        }
        SnippetChanged?.Invoke(this, EventArgs.Empty);
    }

    // Tab. Past the last field the snippet ends at its final stop. False outside a snippet.
    public bool NextSnippetField()
    {
        if (_snippet is not { } session)
        {
            return false;
        }
        if (!session.Advance())
        {
            var final = session.Final;
            EndSnippet();
            SetSelections([new Selection(final.Start, final.End)]);
            return true;
        }
        SetSelections(Selected(session.CurrentRanges), 0);
        SnippetChanged?.Invoke(this, EventArgs.Empty);
        return true;
    }

    // Shift+Tab, which stays on the first field. False outside a snippet.
    public bool PreviousSnippetField()
    {
        if (_snippet is not { } session)
        {
            return false;
        }
        session.Retreat();
        if (session.CurrentRanges.Count > 0)
        {
            SetSelections(Selected(session.CurrentRanges), 0);
        }
        SnippetChanged?.Invoke(this, EventArgs.Empty);
        return true;
    }

    // Escape, and anything that leaves the snippet; the text and the carets stay as they are.
    public void EndSnippet()
    {
        if (_snippet is null)
        {
            return;
        }
        _snippet = null;
        SnippetChanged?.Invoke(this, EventArgs.Empty);
    }

    // A choice goes into every copy of the current field as one undo step, and stays selected there.
    public void ChooseSnippetValue(string choice)
    {
        ArgumentNullException.ThrowIfNull(choice);
        if (_snippet?.CurrentRanges is not { Count: > 0 } copies)
        {
            return;
        }
        choice = TextDocument.Normalize(choice);
        Apply(EditKind.Other, [.. copies.Select(copy => new Edit(copy.Start, copy.End, choice, 0, choice.Length))], 0);
    }

    // A completion taken in one copy of a mirrored field goes into every copy, as typing does. False when start..end is
    // not inside a copy of the current field, or the copies no longer read the same, and the caller replaces it alone.
    public bool ReplaceInSnippetCopies(int start, int end, string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (_snippet?.CurrentRanges is not { Count: > 1 } copies)
        {
            return false;
        }
        var source = -1;
        for (var i = 0; i < copies.Count && source < 0; i++)
        {
            if (copies[i].Start <= start && end <= copies[i].End)
            {
                source = i;
            }
        }
        if (source < 0)
        {
            return false;
        }
        var sourceText = Document.GetText(copies[source].Start, copies[source].Length);
        if (copies.Any(copy => copy.Length != sourceText.Length || Document.GetText(copy.Start, copy.Length) != sourceText))
        {
            return false;
        }
        text = TextDocument.Normalize(text);
        var offset = start - copies[source].Start;
        var length = end - start;
        Apply(
            EditKind.Other,
            [.. copies.Select(copy => Edit.Insert(copy.Start + offset, copy.Start + offset + length, text))],
            source);
        return true;
    }

    // Undo and redo put back text but not which field it was in, so a replay ends the snippet.
    private void TrackSnippet(object? sender, TextChange change)
    {
        if (_snippet is { } session
            && (Document.Undo.IsReplaying
                || !session.Apply(new SnippetSpan(change.Offset, change.RemovedLength), change.InsertedLength, isUndo: false)))
        {
            EndSnippet();
        }
    }

    // A caret or a selection that leaves the snippet ends it.
    private void KeepSnippetAround(IReadOnlyList<Selection> selections)
    {
        if (_snippet is { } session && !selections.All(session.Contains))
        {
            EndSnippet();
        }
    }

    private static List<Selection> Selected(IReadOnlyList<SnippetSpan> ranges) =>
        [.. ranges.Select(range => new Selection(range.Start, range.End))];

    private static bool Fits(EditorSnippet snippet)
    {
        var length = snippet.Text.Length;
        bool Inside(SnippetSpan span) => span.Start >= 0 && span.Length >= 0 && span.End <= length;
        return snippet.Fields.All(field => field.Ranges.All(Inside)) && (snippet.Final is not { } final || Inside(final));
    }
}
