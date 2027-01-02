using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

internal sealed class CompareRowView(CompareRow row)
{
    public CompareRow Row { get; } = row;

    public string Name { get; } = row.Table.Name;

    public string Status { get; } = CompareText.Status(row);

    public Visibility Loses { get; } = row.LosesData ? Visibility.Visible : Visibility.Collapsed;

    // What Narrator says for the row.
    public override string ToString() =>
        Row.LosesData
            ? Strings.List([Name, Status, Strings.Get("CompareRowLoses")])
            : Strings.List([Name, Status]);
}
