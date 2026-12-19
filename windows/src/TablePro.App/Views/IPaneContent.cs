using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Views;

internal interface IPaneContent : ITabContent
{
    SessionShare<DatabaseSession>? Share { get; }

    string ConnectionName { get; }

    string EngineId { get; }

    string? ConnectionColor { get; }

    string? ConnectionDatabase { get; }
}
