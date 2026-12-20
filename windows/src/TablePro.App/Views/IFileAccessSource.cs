namespace TablePro.App.Views;

// A tab whose error offers to let SQL reach files outside the database; the window asks, saves it and connects again.
internal interface IFileAccessSource
{
    event EventHandler? FileAccessRequested;
}
