using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryTabCatalogTests
{
    private readonly FakeSession _session = new() { Changes = sql => sql is "create table t (id int)" or "COMMIT" };
    private readonly FakeQueryView _view = new();
    private readonly QueryTab _tab;
    private int _changes;

    public QueryTabCatalogTests()
    {
        _tab = new QueryTab("Query 1", _session, _view, new FakeResults(), DataModel.Relational, () => new AppSettings());
        _tab.CatalogChanged += (_, _) => _changes++;
    }

    [Fact]
    public async Task ARunThatMakesATableListsTheObjectsAgain()
    {
        await RunAsync("create table t (id int)");
        Assert.Equal(1, _changes);

        await RunAsync("select 1");
        Assert.Equal(1, _changes);
    }

    [Fact]
    public async Task ACommitThatFailsListsNothingAgain()
    {
        await RunAsync("create table t (id int)", TransactionState.InTransaction);
        _session.Script = _ => FakeRun.Ending(new QueryOutcome.Failed(Errors.Of("query.constraint")));

        await _tab.CommitAsync();

        Assert.Equal(0, _changes);
    }

    [Fact]
    public async Task ATableMadeInATransactionIsListedOnceItCommits()
    {
        await RunAsync("create table t (id int)", TransactionState.InTransaction);
        await RunAsync("select 1", TransactionState.InTransaction);
        Assert.Equal(0, _changes);

        _session.Script = _ => FakeRun.Rows(0);
        await _tab.CommitAsync();

        Assert.Equal(1, _changes);
    }

    [Fact]
    public async Task ATableRolledBackIsNotListedThenOrLater()
    {
        await RunAsync("create table t (id int)", TransactionState.InTransaction);
        _session.Script = _ => FakeRun.Rows(0);
        await _tab.RollBackAsync();

        await RunAsync("insert into people values (1)", TransactionState.InTransaction);
        _session.Script = _ => FakeRun.Rows(0);
        await _tab.CommitAsync();

        Assert.Equal(0, _changes);
    }

    private Task RunAsync(string sql, TransactionState leaves = TransactionState.Idle)
    {
        _view.WholeText = sql;
        _session.Script = _ => FakeRun.Rows(0, leaves);
        return _tab.RunAsync();
    }
}
