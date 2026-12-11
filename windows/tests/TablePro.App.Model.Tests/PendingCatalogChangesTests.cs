using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class PendingCatalogChangesTests
{
    private static readonly PendingObject Orders = new("public", "orders", ObjectKind.Table);
    private static readonly PendingObject Recent = new("public", "recent", ObjectKind.View);
    private static readonly PendingObject OrdersView = new("public", "orders", ObjectKind.View);

    private static CatalogOperation.TruncateTable Truncate(PendingObject target) =>
        new CatalogOperation.TruncateTable(target.Table, Cascade: false, RestartIdentity: false, Cluster: null);

    private static CatalogOperation Drop(PendingObject target) =>
        target.Kind is ObjectKind.Table
            ? new CatalogOperation.DropTable(target.Table, Cascade: false)
            : new CatalogOperation.DropObject(DroppableObject.View, target.Table, Cascade: false);

    [Fact]
    public void EachObjectHoldsOneChangeAndAnotherTakesItsPlace()
    {
        var pending = new PendingCatalogChanges();
        var changes = 0;
        pending.Changed += (_, _) => changes++;

        pending.Stage(Orders, Truncate(Orders));
        pending.Stage(Recent, Drop(Recent));
        pending.Stage(Orders, Drop(Orders));

        Assert.Equal(3, changes);
        Assert.Equal(2, pending.Count);
        Assert.Equal(PendingObjectChange.Drop, pending.StateOf(Orders));
        Assert.Equal(PendingObjectChange.None, pending.StateOf(OrdersView));
        Assert.Equal([Drop(Orders), Drop(Recent)], pending.Operations);
        Assert.Equal([Orders, Recent], pending.Dropped);
        Assert.Empty(pending.Truncated);
    }

    [Fact]
    public void AnUnstagedObjectLeavesTheRestAsStaged()
    {
        var pending = new PendingCatalogChanges();
        pending.Stage(Orders, Truncate(Orders));
        pending.Stage(Recent, Drop(Recent));

        var removed = pending.Unstage(Orders);
        var again = pending.Unstage(Orders);

        Assert.True(removed);
        Assert.False(again);
        Assert.Equal([Drop(Recent)], pending.Operations);
        Assert.Equal(PendingObjectChange.None, pending.StateOf(Orders));
    }

    [Fact]
    public void OnlyEmptyingAndDroppingWaitForSave()
    {
        var pending = new PendingCatalogChanges();

        Assert.Throws<ArgumentException>(() =>
            pending.Stage(Orders, new CatalogOperation.DropSchema("public", Cascade: false)));
        Assert.True(pending.IsEmpty);
    }

    [Fact]
    public void WhatASaveRanIsTakenOutOnceAndTheRestWaits()
    {
        var pending = new PendingCatalogChanges();
        pending.Stage(Orders, Truncate(Orders));
        pending.Stage(Recent, Drop(Recent));
        pending.Stage(OrdersView, Drop(OrdersView));
        var changes = 0;
        pending.Changed += (_, _) => changes++;

        var landed = pending.ForgetLanded([Truncate(Orders), Drop(Recent), Drop(Recent)]);
        var none = pending.ForgetLanded([]);

        Assert.Equal(
            [new PendingLanded(Orders, PendingObjectChange.Truncate), new PendingLanded(Recent, PendingObjectChange.Drop)],
            landed);
        Assert.Empty(none);
        Assert.Equal(1, changes);
        Assert.Equal([OrdersView], pending.Objects);
    }

    [Fact]
    public void ASaveThatMayHaveRunInPartForgetsOnlyTheDropsOfObjectsThatWent()
    {
        var pending = new PendingCatalogChanges();
        pending.Stage(Orders, Truncate(Orders));
        pending.Stage(Recent, Drop(Recent));
        pending.Stage(OrdersView, Drop(OrdersView));

        pending.ForgetDropped(target => target == Recent);
        pending.ForgetDropped(target => target == Orders);

        Assert.Equal([Orders, OrdersView], pending.Objects);
        pending.Clear();
        Assert.True(pending.IsEmpty);
    }
}
