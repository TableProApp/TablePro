namespace TablePro.Editor.Model;

public enum SharedStep
{
    New,

    // Goes on with the step before, as one run of typing.
    Joined,
}

public readonly record struct SharedEdit(int Offset, int RemovedLength, string Text);

// The history of a text others change too. Each change of theirs moves the places an undo step holds, so whoever merges
// the changes keeps the history, and Undo asks there.
public interface ISharedHistory
{
    // Each change made here, once it is in the text.
    void Record(SharedEdit edit, SharedStep kind);

    // What to change, all in the offsets of the text as it is. Null when there is no step left.
    IReadOnlyList<SharedEdit>? Undo();

    IReadOnlyList<SharedEdit>? Redo();
}

public sealed partial class EditorModel
{
    private ISharedHistory? _shared;

    // Set while others change the text too. The editor's own steps end on both sides of it.
    public ISharedHistory? SharedHistory
    {
        get => _shared;
        set
        {
            _shared = value;
            Document.Undo.Clear();
            Document.Undo.Recorded = value is null
                ? null
                : (change, step) => value.Record(new SharedEdit(change.Offset, change.RemovedLength, change.InsertedText), step);
        }
    }

    // While it is true, a change in the text or the carets is somebody else's.
    public bool IsApplyingRemote { get; private set; }

    // What others changed, all in the offsets of the text as it is. It is no step of undo, and each selection keeps its
    // text: a caret where something is put in stays in front of it.
    public void ApplyRemote(IReadOnlyList<SharedEdit> edits)
    {
        ArgumentNullException.ThrowIfNull(edits);
        if (edits.Count == 0)
        {
            return;
        }

        var selections = _selections.ToList();
        var primary = PrimaryIndex;
        _applying++;
        IsApplyingRemote = true;
        try
        {
            foreach (var edit in edits.OrderByDescending(edit => edit.Offset))
            {
                var change = Document.ReplaceWithoutUndo(edit.Offset, edit.RemovedLength, edit.Text);
                Document.Undo.ShiftLast(change);
                for (var i = 0; i < selections.Count; i++)
                {
                    selections[i] = selections[i].MapRemote(change);
                }
            }

            SetSelections(selections, primary);
        }
        finally
        {
            IsApplyingRemote = false;
            _applying--;
        }
    }

    private void ReplayShared(IReadOnlyList<SharedEdit>? edits)
    {
        if (edits is null || edits.Count == 0)
        {
            return;
        }

        _applying++;
        try
        {
            var carets = new List<Selection>(edits.Count);
            var delta = 0;
            foreach (var edit in edits.OrderBy(edit => edit.Offset))
            {
                carets.Add(Selection.Caret(edit.Offset + delta + edit.Text.Length));
                delta += edit.Text.Length - edit.RemovedLength;
            }

            foreach (var edit in edits.OrderByDescending(edit => edit.Offset))
            {
                Document.ReplaceWithoutUndo(edit.Offset, edit.RemovedLength, edit.Text);
            }

            SetSelections(carets);
            Document.Undo.BreakJoin();
        }
        finally
        {
            _applying--;
        }
    }
}
