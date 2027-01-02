using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ForeignKeyPickerTests
{
    [Fact]
    public void BuildEntriesPrependsLiteralOnlyWhenMissingAndAccepted()
    {
        ForeignKeyLookupRow[] rows =
        [
            new("1", ["Ada"]),
            new("2", ["Grace", "Hopper"]),
        ];

        var accepted = ForeignKeyPicker.BuildEntries(rows, " 99 ", acceptsTypedKey: true);
        var refused = ForeignKeyPicker.BuildEntries(rows, "Big", acceptsTypedKey: false);
        var exact = ForeignKeyPicker.BuildEntries(rows, "2", acceptsTypedKey: true);

        Assert.Equal(new ForeignKeyPickerEntry.Literal("99"), accepted[0]);
        Assert.Equal(3, accepted.Count);
        Assert.Equal(2, refused.Count);
        Assert.All(refused, entry => Assert.IsType<ForeignKeyPickerEntry.Row>(entry));
        Assert.Equal(2, exact.Count);
        Assert.Equal("Grace, Hopper", Assert.IsType<ForeignKeyPickerEntry.Row>(exact[1]).Label);
    }

    [Fact]
    public void DefaultSelectionMatchesMacRules()
    {
        ForeignKeyLookupRow[] rows =
        [
            new("10", ["alpha"]),
            new("2", ["beta"]),
        ];

        var unfiltered = ForeignKeyPicker.BuildEntries(rows, string.Empty, acceptsTypedKey: false);
        Assert.Equal(-1, ForeignKeyPicker.DefaultSelectionIndex(unfiltered, string.Empty, null));
        Assert.Equal(-1, ForeignKeyPicker.DefaultSelectionIndex(unfiltered, string.Empty, "999"));
        Assert.Equal(1, ForeignKeyPicker.DefaultSelectionIndex(unfiltered, string.Empty, "2"));

        var exact = ForeignKeyPicker.BuildEntries(rows, "2", acceptsTypedKey: true);
        Assert.Equal(1, ForeignKeyPicker.DefaultSelectionIndex(exact, "2", null));

        var literal = ForeignKeyPicker.BuildEntries(rows, "42", acceptsTypedKey: true);
        Assert.Equal(0, ForeignKeyPicker.DefaultSelectionIndex(literal, "42", null));
    }

    [Fact]
    public void LabelJoiningAndSummarySkipNullAndEmptyValues()
    {
        Assert.Null(ForeignKeyPicker.JoinLabel([null, string.Empty]));
        Assert.Equal("Ada, ada@example.com", ForeignKeyPicker.JoinLabel(["Ada", null, "", "ada@example.com"]));
        Assert.Equal("None", ForeignKeyPicker.LabelSummary([], "None"));
        Assert.Equal("name, email", ForeignKeyPicker.LabelSummary(["name", "email"], "None"));
    }
}
