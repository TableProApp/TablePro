namespace TablePro.Editor.Model.Tests;

// The macOS editor's SnippetSessionTests and SnippetEditingTests, case for case.
public sealed class SnippetTests
{
    // UPDATE <table> SET <column> = <value> WHERE <column> IS NULL, with <column> mirrored.
    private static readonly EditorSnippet Update = new(
        "UPDATE users SET name = 1 WHERE name IS NULL",
        [
            Field(new SnippetSpan(7, 5)),
            Field(new SnippetSpan(17, 4), new SnippetSpan(32, 4)),
            Field(new SnippetSpan(24, 1)),
        ],
        null);

    [Fact]
    public void InsertingSelectsTheFirstFieldAndTabVisitsEachFieldInOrderThenTheEnd()
    {
        var model = Carets.Model("-- |");

        model.InsertSnippet(Update, 3, 3);

        Assert.Equal("-- UPDATE [users] SET name = 1 WHERE name IS NULL", Carets.Show(model));
        Assert.True(model.NextSnippetField());
        Assert.Equal("-- UPDATE users SET [name] = 1 WHERE [name] IS NULL", Carets.Show(model));
        Assert.True(model.NextSnippetField());
        Assert.Equal("-- UPDATE users SET name = [1] WHERE name IS NULL", Carets.Show(model));
        Assert.True(model.NextSnippetField());
        Assert.Null(model.Snippet);
        Assert.Equal("-- UPDATE users SET name = 1 WHERE name IS NULL|", Carets.Show(model));
        Assert.False(model.NextSnippetField());
    }

    [Fact]
    public void ShiftTabGoesBackAFieldAndStopsAtTheFirst()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(Update, 0, 0);

        model.NextSnippetField();
        Assert.True(model.PreviousSnippetField());
        Assert.True(model.PreviousSnippetField());

        Assert.Equal("UPDATE [users] SET name = 1 WHERE name IS NULL", Carets.Show(model));
    }

    [Fact]
    public void TypingIntoAMirroredFieldChangesEveryCopy()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(Update, 0, 0);
        model.NextSnippetField();

        model.Type("email");

        Assert.Equal("UPDATE users SET email| = 1 WHERE email| IS NULL", Carets.Show(model));
        Assert.True(model.NextSnippetField());
        Assert.Equal("UPDATE users SET email = [1] WHERE email IS NULL", Carets.Show(model));
    }

    [Fact]
    public void ACompletionTakenInAMirroredFieldGoesIntoEveryCopyAsOneUndoStep()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(Update, 0, 0);
        model.NextSnippetField();
        model.Type("em");
        Assert.True(model.CaretsAreSnippetCopies);

        Assert.True(model.ReplaceInSnippetCopies(17, 19, "email"));

        Assert.Equal("UPDATE users SET email| = 1 WHERE email| IS NULL", Carets.Show(model));
        model.Undo();
        Assert.Equal("UPDATE users SET em = 1 WHERE em IS NULL", model.Document.GetText());
    }

    [Fact]
    public void AWordOutsideTheCurrentFieldIsLeftToTheCaller()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(Update, 0, 0);
        model.NextSnippetField();

        Assert.False(model.ReplaceInSnippetCopies(0, 6, "DELETE"));
        Assert.False(model.CaretsAreSnippetCopies);
    }

    [Fact]
    public void AClosingPairTypedInAFieldKeepsTheLaterFieldsInPlace()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(
            new EditorSnippet("SELECT x FROM t", [Field(new SnippetSpan(7, 1)), Field(new SnippetSpan(14, 1))], null),
            0,
            0);

        model.Type("(");

        Assert.StartsWith("SELECT (", model.Document.GetText(), StringComparison.Ordinal);
        Assert.True(model.NextSnippetField());
        Assert.Equal("SELECT (x) FROM [t]", Carets.Show(model));
    }

    [Fact]
    public void EndingTheSnippetLeavesTheTextAndTheSelection()
    {
        var model = Carets.Model("|");
        var changes = 0;
        model.SnippetChanged += (_, _) => changes++;
        model.InsertSnippet(Update, 0, 0);

        model.EndSnippet();

        Assert.Null(model.Snippet);
        Assert.Equal("UPDATE [users] SET name = 1 WHERE name IS NULL", Carets.Show(model));
        Assert.Equal(2, changes);
    }

    [Fact]
    public void ACaretOutsideTheSnippetEndsItAndTabIsTheEditorsAgain()
    {
        var model = Carets.Model("SELECT 1;\n|");
        model.InsertSnippet(Update, 10, 10);
        Assert.NotNull(model.Snippet);

        model.SetCaret(2);

        Assert.Null(model.Snippet);
        Assert.False(model.NextSnippetField());
    }

    [Fact]
    public void AChoiceReplacesTheFieldAndStaysSelected()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(
            new EditorSnippet("ORDER BY id ASC", [new EditorSnippetField([new SnippetSpan(12, 3)], ["ASC", "DESC"])], null),
            0,
            0);
        Assert.Equal<string>(["ASC", "DESC"], model.Snippet?.CurrentChoices);

        model.ChooseSnippetValue("DESC");

        Assert.Equal("ORDER BY id [DESC]", Carets.Show(model));
        Assert.NotNull(model.Snippet);
    }

    [Fact]
    public void ASnippetWithOnlyAFinalStopPlacesTheCaretAndStartsNoSession()
    {
        var model = Carets.Model("|");

        model.InsertSnippet(new EditorSnippet("WHERE id = ", [], new SnippetSpan(6, 0)), 0, 0);

        Assert.Null(model.Snippet);
        Assert.Equal("WHERE |id = ", Carets.Show(model));
    }

    [Fact]
    public void OneUndoRemovesTheWholeInsertionAndEndsTheSnippet()
    {
        var model = Carets.Model("-- |");
        model.InsertSnippet(Update, 3, 3);

        model.Undo();

        Assert.Equal("-- |", Carets.Show(model));
        Assert.Null(model.Snippet);
    }

    [Fact]
    public void UndoingASnippetThatIsOneFieldPutsTheWordBack()
    {
        var model = Carets.Model("kw|");
        model.InsertSnippet(new EditorSnippet("users", [Field(new SnippetSpan(0, 5))], null), 0, 2);
        Assert.NotNull(model.Snippet);

        model.Undo();

        Assert.Equal("kw", model.Document.GetText());
        Assert.Null(model.Snippet);
    }

    [Fact]
    public void UndoInsideTheSnippetEndsItWithTheTextPutBack()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(
            new EditorSnippet("SELECT a FROM b", [Field(new SnippetSpan(7, 1)), Field(new SnippetSpan(14, 1))], null),
            0,
            0);
        model.Backspace();
        model.NextSnippetField();

        model.Undo();

        Assert.Equal("SELECT a FROM b", model.Document.GetText());
        Assert.Null(model.Snippet);
    }

    [Fact]
    public void ReplacingTheDocumentEndsTheSnippet()
    {
        var model = Carets.Model("|");
        model.InsertSnippet(Update, 0, 0);

        model.Document.SetText("SELECT 1");

        Assert.Null(model.Snippet);
    }

    [Fact]
    public void AnInsertionReplacesTheWordTypedAsOneUndoStep()
    {
        var model = Carets.Model("SELECT 1;\nins|");

        model.InsertSnippet(new EditorSnippet("INSERT INTO t", [Field(new SnippetSpan(12, 1))], null), 10, 13);

        Assert.Equal("SELECT 1;\nINSERT INTO [t]", Carets.Show(model));
        Assert.Equal(1, model.Document.Undo.UndoCount);
    }

    [Fact]
    public void RangesMoveToTheInsertionPointAndTheFinalStopDefaultsToTheEnd()
    {
        var session = Session();

        Assert.Equal<SnippetSpan>([new SnippetSpan(17, 1)], session.RangesOf(0));
        Assert.Equal<SnippetSpan>([new SnippetSpan(24, 1)], session.RangesOf(1));
        Assert.Equal(new SnippetSpan(25, 0), session.Final);
        Assert.Equal(new SnippetSpan(10, 15), session.Span);
    }

    [Fact]
    public void TypingOverTheActiveFieldResizesItAndMovesWhatFollows()
    {
        var session = Session();

        Assert.True(session.Apply(new SnippetSpan(17, 1), 5, isUndo: false));

        Assert.Equal<SnippetSpan>([new SnippetSpan(17, 5)], session.RangesOf(0));
        Assert.Equal<SnippetSpan>([new SnippetSpan(28, 1)], session.RangesOf(1));
        Assert.Equal(new SnippetSpan(10, 19), session.Span);
    }

    [Fact]
    public void TypingAtTheEdgeOfAnEmptyActiveFieldGrowsItAndNotTheNext()
    {
        var session = Start(new EditorSnippet(string.Empty, [Field(new SnippetSpan(0, 0)), Field(new SnippetSpan(0, 0))], null), 0);

        Assert.True(session.Apply(new SnippetSpan(0, 0), 2, isUndo: false));

        Assert.Equal<SnippetSpan>([new SnippetSpan(0, 2)], session.RangesOf(0));
        Assert.Equal<SnippetSpan>([new SnippetSpan(2, 0)], session.RangesOf(1));
    }

    [Fact]
    public void TypingAtTheEndOfAnActiveNestedFieldGrowsTheFieldAroundIt()
    {
        var session = Start(new EditorSnippet("abcx", [Field(new SnippetSpan(0, 4)), Field(new SnippetSpan(3, 1))], null), 0);
        Assert.True(session.Advance());

        Assert.True(session.Apply(new SnippetSpan(3, 1), 1, isUndo: false));
        Assert.True(session.Apply(new SnippetSpan(4, 0), 1, isUndo: false));

        Assert.Equal<SnippetSpan>([new SnippetSpan(0, 5)], session.RangesOf(0));
        Assert.Equal<SnippetSpan>([new SnippetSpan(3, 2)], session.RangesOf(1));
    }

    [Fact]
    public void TypingAtTheEndOfOneCopyThatTouchesTheNextGrowsTheFirstAndMovesTheSecond()
    {
        var session = Start(new EditorSnippet("xx", [Field(new SnippetSpan(0, 1), new SnippetSpan(1, 1))], null), 0);

        Assert.True(session.Apply(new SnippetSpan(2, 0), 1, isUndo: false));
        Assert.True(session.Apply(new SnippetSpan(1, 0), 1, isUndo: false));

        Assert.Equal<SnippetSpan>([new SnippetSpan(0, 2), new SnippetSpan(2, 2)], session.RangesOf(0));
    }

    [Fact]
    public void UndoingTheInsertionEndsTheSessionEvenWithAnEmptyFieldAtItsEnd()
    {
        var session = Start(new EditorSnippet("SELECT ", [Field(new SnippetSpan(7, 0))], null), 4);

        Assert.False(session.Apply(new SnippetSpan(4, 7), 3, isUndo: true));
    }

    [Fact]
    public void AFieldAnEditSwallowsIsDroppedAndTabLandsOnTheOneAfterIt()
    {
        var session = Start(
            new EditorSnippet(
                "SELECT * FROM t",
                [Field(new SnippetSpan(7, 8)), Field(new SnippetSpan(7, 1)), Field(new SnippetSpan(14, 1))],
                null),
            0);
        Assert.True(session.Advance());

        Assert.True(session.Apply(new SnippetSpan(7, 2), 1, isUndo: false));

        Assert.Equal(2, session.FieldCount);
        Assert.Equal<SnippetSpan>([new SnippetSpan(7, 7)], session.RangesOf(0));
        Assert.Empty(session.CurrentRanges);
        Assert.True(session.Advance());
        Assert.Equal<SnippetSpan>([new SnippetSpan(13, 1)], session.CurrentRanges);
    }

    [Fact]
    public void AnEditCrossingAFieldEdgeEndsTheSession()
    {
        var session = Start(new EditorSnippet("SELECT users", [Field(new SnippetSpan(7, 5))], null), 0);

        Assert.False(session.Apply(new SnippetSpan(5, 4), 0, isUndo: false));
    }

    [Fact]
    public void AnEditThatTakesTheWholeSnippetEndsTheSession()
    {
        Assert.False(Session().Apply(new SnippetSpan(5, 30), 0, isUndo: false));
    }

    [Fact]
    public void AdvanceStopsAfterTheLastFieldAndRetreatAtTheFirst()
    {
        var session = Session();

        session.Retreat();
        Assert.Equal(0, session.Current);
        Assert.True(session.Advance());
        Assert.False(session.Advance());
        Assert.Equal(1, session.Current);
    }

    [Fact]
    public void ASnippetWithNoFieldsStartsNoSession()
    {
        Assert.Null(SnippetSession.Start(new EditorSnippet("SELECT 1", [], null), 0));
    }

    // "SELECT a FROM b": field 1 at 7, field 2 at 14, inserted at 10.
    private static SnippetSession Session() =>
        Start(new EditorSnippet("SELECT a FROM b", [Field(new SnippetSpan(7, 1)), Field(new SnippetSpan(14, 1))], null), 10);

    private static SnippetSession Start(EditorSnippet snippet, int at) =>
        SnippetSession.Start(snippet, at) ?? throw new InvalidOperationException("no fields");

    private static EditorSnippetField Field(params SnippetSpan[] ranges) => new(ranges, []);
}
