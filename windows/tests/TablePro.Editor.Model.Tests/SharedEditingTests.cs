namespace TablePro.Editor.Model.Tests;

public sealed class SharedEditingTests
{
    private sealed class Shared : ISharedHistory
    {
        public List<(SharedEdit Edit, SharedStep Step)> Told { get; } = [];

        public IReadOnlyList<SharedEdit>? Next { get; set; }

        public void Record(SharedEdit edit, SharedStep kind) => Told.Add((edit, kind));

        public IReadOnlyList<SharedEdit>? Undo() => Next;

        public IReadOnlyList<SharedEdit>? Redo() => Next;
    }

    private static EditorModel Open(string text, params Selection[] selections)
    {
        var model = new EditorModel(new TextDocument(text));
        model.SetSelections(selections.Length == 0 ? [Selection.Caret(0)] : selections);
        return model;
    }

    [Fact]
    public void SelectionKeepsItsTextThroughOthersChanges()
    {
        var model = Open("SELECT a FROM t", new Selection(7, 8));
        model.ApplyRemote([new(7, 0, "x, "), new(8, 0, ", y"), new(0, 6, "select")]);
        Assert.Equal("select x, a, y FROM t", model.Document.GetText());
        Assert.Equal("a", model.GetSelectedText());
    }

    [Fact]
    public void ReversedSelectionStaysReversed()
    {
        var model = Open("one two", new Selection(7, 4));
        model.ApplyRemote([new(0, 0, "-- ")]);
        Assert.Equal(new Selection(10, 7), model.Primary);
    }

    [Theory]
    [InlineData(4, 0, "x", 4)]
    [InlineData(3, 0, "x", 5)]
    [InlineData(3, 1, "", 3)]
    [InlineData(2, 4, "zz", 2)]
    [InlineData(4, 2, "zz", 4)]
    [InlineData(5, 1, "zz", 4)]
    public void CaretStaysInFrontOfWhatOthersPutIn(int offset, int removed, string text, int expected)
    {
        var model = Open("01234567", Selection.Caret(4));
        model.ApplyRemote([new(offset, removed, text)]);
        Assert.Equal(Selection.Caret(expected), model.Primary);
    }

    [Fact]
    public void OthersChangesAreNoStepOfUndo()
    {
        var model = Open("a");
        model.ApplyRemote([new(0, 0, "b")]);
        Assert.False(model.Document.Undo.CanUndo);
        Assert.False(model.IsApplyingRemote);
    }

    [Fact]
    public void ListenersCanTellWhoseChangeItIs()
    {
        var model = Open("a");
        var seen = new List<bool>();
        model.Document.Changed += (_, _) => seen.Add(model.IsApplyingRemote);
        model.SelectionsChanged += (_, _) => seen.Add(model.IsApplyingRemote);
        model.ApplyRemote([new(0, 0, "b")]);
        Assert.Equal([true, true], seen);
        model.Type("c");
        Assert.All(seen.Skip(2), Assert.False);
    }

    [Fact]
    public void TypingIsToldKeyByKeyInRuns()
    {
        var model = Open(string.Empty);
        var shared = new Shared();
        model.SharedHistory = shared;
        foreach (var key in "ab c")
        {
            model.Type(key.ToString());
        }
        Assert.Equal(
            [
                (new SharedEdit(0, 0, "a"), SharedStep.New),
                (new SharedEdit(1, 0, "b"), SharedStep.Joined),
                (new SharedEdit(2, 0, " "), SharedStep.New),
                (new SharedEdit(3, 0, "c"), SharedStep.Joined),
            ],
            shared.Told);
    }

    [Fact]
    public void ARunGoesOnWhenSomebodyTypesAboveIt()
    {
        var model = Open("x\n", Selection.Caret(2));
        var shared = new Shared();
        model.SharedHistory = shared;
        model.Type("a");
        model.ApplyRemote([new(0, 0, "-- ")]);
        model.Type("b");
        Assert.Equal([SharedStep.New, SharedStep.Joined], shared.Told.Select(told => told.Step));
        Assert.Equal(new SharedEdit(6, 0, "b"), shared.Told[^1].Edit);
    }

    [Fact]
    public void AChangeAtSeveralCaretsIsOneStep()
    {
        var model = Open("a\nb", Selection.Caret(1), Selection.Caret(3));
        var shared = new Shared();
        model.SharedHistory = shared;
        model.Type(";");
        Assert.Equal([SharedStep.New, SharedStep.Joined], shared.Told.Select(told => told.Step));
    }

    [Fact]
    public void UndoAsksWhoeverMergesAndTellsNobody()
    {
        var model = Open("one two three");
        var shared = new Shared();
        model.SharedHistory = shared;
        shared.Next = [new(0, 3, "1"), new(8, 5, "3!")];
        model.Undo();
        Assert.Equal("1 two 3!", model.Document.GetText());
        Assert.Equal([Selection.Caret(1), Selection.Caret(8)], model.Selections);
        Assert.Empty(shared.Told);
        shared.Next = null;
        model.Redo();
        Assert.Equal("1 two 3!", model.Document.GetText());
    }

    [Fact]
    public void TheEditorsOwnStepsEndOnBothSides()
    {
        var model = Open(string.Empty);
        model.Type("a");
        model.SharedHistory = new Shared();
        model.Type("b");
        model.SharedHistory = null;
        model.Undo();
        Assert.Equal("ab", model.Document.GetText());
        model.Type("c");
        model.Undo();
        Assert.Equal("ab", model.Document.GetText());
    }

    // What the color schemes and the Windows colors draw on.
    [Theory]
    [InlineData(0xFFFFFFFF)]
    [InlineData(0xFF1C1C1C)]
    [InlineData(0xFF000000)]
    [InlineData(0xFFF7F7F7)]
    public void EveryPersonIsReadable(uint background) =>
        Assert.All(PeopleColors.On(background), color => Assert.InRange(PeopleColors.Contrast(color, background), 4.5, 21));
}
