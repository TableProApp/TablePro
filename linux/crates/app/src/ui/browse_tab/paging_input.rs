use tablepro_core::FilterSet;

/// What moves the tab to other rows of the table: the page, its size,
/// the sort, the filter, a refresh and the row count.
#[derive(Debug)]
pub(crate) enum PagingInput {
    /// F5.
    Refresh,
    /// F5: the window asks first when the tab has unsaved changes.
    RequestRefresh,
    /// The Filter button.
    ToggleFilterStrip,
    /// Ctrl+F, which opens the strip or takes the focus into it.
    ShowFilterStrip,
    /// The strip's rules, or an empty set for Clear All.
    FilterApplied(FilterSet),
    FirstPage,
    PrevPage,
    NextPage,
    LastPage,
    PageSizeChanged(u64),
    /// Count Rows, or Try Again after a count failed.
    CountRows,
    /// Set the table tab's session-only Auto Refresh interval, in seconds.
    SetAutoRefresh(u64),
    /// One Auto Refresh timer tick fired.
    AutoRefreshTick,
    /// The workspace selected or deselected this tab.
    SetSelected(bool),
    /// The window hosting this tab became visible or hidden.
    SetWindowVisible(bool),
}
