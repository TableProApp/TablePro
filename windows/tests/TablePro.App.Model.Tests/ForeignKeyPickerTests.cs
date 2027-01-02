using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ForeignKeyPickerTests : IDisposable
{
    private static readonly ForeignKeyTarget Target = new("fk_artist", new TableName(null, "Artist"), "ArtistId", "Id");

    private readonly List<(string Term, IReadOnlyList<string>? Labels)> _asked = [];
    private readonly List<IReadOnlyList<string>> _remembered = [];
    private readonly List<ForeignKeyPicker> _pickers = [];
    private Func<string, CancellationToken, Task<ForeignKeyLookupResult>> _answer = (_, _) => Task.FromResult(Ada());

    public void Dispose() => _pickers.ForEach(picker => picker.Dispose());

    private static ForeignKeyLookupResult Found(params ForeignKeyLookupRow[] rows) => new(
        rows,
        [new("name", "text", true), new("email", "text", true)],
        ["name"],
        AcceptsTypedKey: false,
        TermSearched: true,
        KeyChecked: true,
        HasMore: false,
        LeftOut: 0);

    private static ForeignKeyLookupResult Ada() => Found(new("1", ["Ada"]), new("2", ["Grace", null, "", "Hopper"]));

    private static TableProException Refused(string code) =>
        new(new CoreError(code, [code], code, null, null));

    private static CellEdit.Stored Plain(string key) => new CellEdit.Stored(key, StorageClass.Declared);

    // The debounce never ends by itself, so a test says when a search runs.
    private ForeignKeyPicker Open(string? current = null, IReadOnlyList<string>? labels = null, TimeSpan? debounce = null)
    {
        var picker = new ForeignKeyPicker(
            Target,
            current,
            labels,
            (term, asked, token) =>
            {
                _asked.Add((term, asked));
                return _answer(term, token);
            },
            _remembered.Add)
        {
            Debounce = debounce ?? TimeSpan.FromHours(1),
        };
        _pickers.Add(picker);
        return picker;
    }

    [Fact]
    public async Task APickerJustOpenedSelectsOnlyTheCellsOwnRow()
    {
        var other = Open(current: "999");
        await other.Start();
        Assert.Equal(-1, other.SelectedIndex);
        Assert.Null(await other.ChooseAsync());

        var own = Open(current: "2");
        await own.Start();
        Assert.Equal(1, own.SelectedIndex);
        var row = Assert.IsType<ForeignKeyPickerEntry.Row>(own.Entries[1]);
        Assert.True(row.IsCurrent);
        Assert.Equal("Grace, Hopper", row.Label);
        Assert.Equal(Plain("2"), await own.ChooseAsync());
    }

    [Fact]
    public async Task ANullCellHasNoRowOfItsOwn()
    {
        _answer = (_, _) => Task.FromResult(Found(new ForeignKeyLookupRow(string.Empty, ["Nobody"])));
        var picker = Open(current: null);
        await picker.Start();

        Assert.Equal(-1, picker.SelectedIndex);
    }

    [Theory]
    [InlineData(" 2 ", true, 1, "2")]
    [InlineData("gra", false, 0, "1")]
    [InlineData("99", true, 1, "1")]
    [InlineData("vn", true, 3, "VN")]
    [InlineData("us", true, 4, "us")]
    public async Task EnterWritesTheRowTheTermNamesOrTheFirstMatch(string term, bool accepts, int selected, string written)
    {
        _answer = (_, _) => Task.FromResult(
            Found(new("1", ["Ada"]), new("2", []), new("VN", []), new("US", []), new("us", []))
                with { AcceptsTypedKey = accepts });
        var picker = Open();
        await picker.Start();
        picker.SetSearchText(term);

        Assert.Equal(Plain(written), await picker.ChooseAsync());
        Assert.Equal(selected, picker.SelectedIndex);
    }

    [Theory]
    [InlineData("99", true, "99")]
    [InlineData("vn", true, "vn")]
    [InlineData("VN", true, "VN")]
    [InlineData("gra", false, "1")]
    public async Task EnterKeepsTheTermWhenItsRowCouldNotBeLookedFor(string term, bool accepts, string written)
    {
        _answer = (_, _) => Task.FromResult(
            Found(new("1", ["Ada"]), new("VN", [])) with { AcceptsTypedKey = accepts, KeyChecked = false });
        var picker = Open();
        await picker.Start();
        picker.SetSearchText(term);

        Assert.Equal(Plain(written), await picker.ChooseAsync());
    }

    [Fact]
    public async Task EnterWritesTheTermAsTypedOnlyWhenNoRowIsFound()
    {
        _answer = (_, _) => Task.FromResult(
            Found() with { AcceptsTypedKey = true, TypedKeyStorage = StorageClass.Integer });
        var picker = Open();
        await picker.Start();
        picker.SetSearchText("99");

        Assert.Equal(new CellEdit.Stored("99", StorageClass.Integer), await picker.ChooseAsync());
    }

    [Fact]
    public async Task APickedRowCarriesWhatItsKeyIsStoredAs()
    {
        _answer = (_, _) => Task.FromResult(Found(new ForeignKeyLookupRow("5", ["Ada"], StorageClass.Integer)));
        var picker = Open(current: "5");
        await picker.Start();

        Assert.Equal(new CellEdit.Stored("5", StorageClass.Integer), await picker.ChooseAsync());
    }

    [Fact]
    public async Task EnterWaitsForTheSearchOfTheTextOnScreen()
    {
        var gate = new Gate();
        var picker = Open(current: "1");
        await picker.Start();
        _answer = async (_, token) =>
        {
            await gate.PassAsync(token);
            return Found(new ForeignKeyLookupRow("7", ["Hedy"]));
        };
        picker.SetSearchText("hed");
        Assert.Equal(-1, picker.SelectedIndex);
        Assert.Equal(2, picker.Entries.Count);

        var chosen = picker.ChooseAsync();
        await gate.Reached;
        Assert.False(chosen.IsCompleted);
        gate.Open();

        Assert.Equal(Plain("7"), await chosen);
    }

    [Fact]
    public async Task TypingOnTakesTheEnterBack()
    {
        var gate = new Gate();
        var picker = Open();
        await picker.Start();
        _answer = async (_, token) =>
        {
            await gate.PassAsync(token);
            return Ada();
        };
        picker.SetSearchText("a");
        var chosen = picker.ChooseAsync();
        await gate.Reached;
        picker.SetSearchText("ad");

        Assert.Null(await chosen);
    }

    [Fact]
    public async Task ClosingThePickerTakesTheEnterBack()
    {
        var gate = new Gate();
        var picker = Open(current: "1");
        _answer = async (_, token) =>
        {
            await gate.PassAsync(token);
            return Ada();
        };
        _ = picker.Start();
        var chosen = picker.ChooseAsync();
        picker.Dispose();

        Assert.Null(await chosen);
    }

    [Fact]
    public async Task AnAnswerToAnEarlierTermIsDropped()
    {
        var gate = new Gate(honorsCancel: false);
        _answer = async (_, token) =>
        {
            await gate.PassAsync(token);
            return Found(new ForeignKeyLookupRow("old", []));
        };
        var picker = Open(debounce: TimeSpan.Zero);
        var first = picker.Start();
        await gate.Reached;
        _answer = (_, _) => Task.FromResult(Found(new ForeignKeyLookupRow("new", [])));
        picker.SetSearchText("new");
        Assert.Equal(Plain("new"), await picker.ChooseAsync());
        gate.Open();
        await first;

        Assert.Equal("new", Assert.IsType<ForeignKeyPickerEntry.Row>(Assert.Single(picker.Entries)).Key);
    }

    [Fact]
    public async Task TheStateTellsNoMatchFromATermNoColumnCanHold()
    {
        var picker = Open();
        Assert.Equal(ForeignKeyPickerState.Loading, picker.State);
        _answer = (_, _) => Task.FromResult(Found());
        await picker.Start();
        Assert.Equal(ForeignKeyPickerState.NoMatches, picker.State);

        _answer = (_, _) => Task.FromResult(Found() with { TermSearched = false });
        await picker.RetryAsync();
        Assert.Equal(ForeignKeyPickerState.NotSearchable, picker.State);

        _answer = (_, _) => Task.FromResult(Found() with { LeftOut = 3 });
        await picker.RetryAsync();
        Assert.Equal(ForeignKeyPickerState.AllLeftOut, picker.State);
        Assert.Equal(3, picker.LeftOut);
    }

    [Fact]
    public async Task AFailureOffersTheKeysAloneForThisPickerOnly()
    {
        _answer = (_, _) => Task.FromException<ForeignKeyLookupResult>(Refused("query.failed"));
        var picker = Open();
        await picker.Start();
        Assert.Equal(ForeignKeyPickerState.Failed, picker.State);
        Assert.Equal("query.failed", picker.Failure?.Code);
        Assert.True(picker.OffersKeysOnly);

        _answer = (_, _) => Task.FromResult(Ada() with { ShownLabels = [] });
        await picker.ShowOnlyKeysOnceAsync();

        Assert.Equal(ForeignKeyPickerState.Rows, picker.State);
        Assert.Null(picker.Failure);
        Assert.Equal([], _asked[^1].Labels!);
        Assert.Empty(_remembered);
    }

    [Fact]
    public async Task KeysAloneAreNotOfferedWhereTheyWouldFailToo()
    {
        _answer = (_, _) => Task.FromException<ForeignKeyLookupResult>(Refused("query.failed"));
        var keysAlready = Open(labels: []);
        await keysAlready.Start();
        Assert.False(keysAlready.OffersKeysOnly);

        _answer = (_, _) => Task.FromException<ForeignKeyLookupResult>(Refused(ForeignKeyPicker.MissingKeyColumn));
        var noColumn = Open();
        await noColumn.Start();
        Assert.False(noColumn.OffersKeysOnly);
    }

    [Fact]
    public async Task TheFirstTickAddsToTheColumnShownAndIsRemembered()
    {
        var picker = Open();
        await picker.Start();
        Assert.Null(_asked[0].Labels);

        await picker.ToggleLabelAsync("email");
        Assert.Equal(["name", "email"], _remembered[^1]);
        Assert.Equal(["name", "email"], _asked[^1].Labels!);

        await picker.ToggleLabelAsync("name");
        Assert.Empty(_remembered[^1]);

        await picker.ShowOnlyKeysAsync();
        Assert.Equal(3, _remembered.Count);
    }

    [Fact]
    public async Task TheArrowKeysStayInsideTheRowsAndStopWhileASearchRuns()
    {
        var picker = Open();
        await picker.Start();
        picker.MoveSelection(-1);
        Assert.Equal(1, picker.SelectedIndex);
        picker.MoveSelection(1);
        Assert.Equal(1, picker.SelectedIndex);
        picker.Select(0);
        Assert.Equal(0, picker.SelectedIndex);

        picker.SetSearchText("x");
        picker.MoveSelection(1);
        picker.Select(1);
        Assert.Equal(-1, picker.SelectedIndex);
    }
}
