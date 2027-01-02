# 0068: Filter presets and a default filter per table

- **Status**: Accepted
- **Date**: 2027-01-02

## Context

A table's filter bar kept one filter per table: the last one applied. A filter used often had to be typed again after another one.

## Decision

- **Presets belong to one table**, by connection, database, schema and table, as its last filter, column layout and highlight rules do. Two tables rarely share the columns a filter names.
- **They stay on this computer**, in `filter-presets.json`, the core's file. A name a table already has, in any case, gets a number.
- **A preset is the rows as typed**, applied or not. A row that misses its value says so, as Apply does, and nothing is saved.
- **Only a filter that has run on the table can be its default.** A restored filter the server refuses can't be. A table opens with its default over the filter it last had. A tab that comes with a filter of its own keeps it: one from the last run, a copy, and one a foreign key opened.
- **The default always shows.** The menu marks the preset that matches it, or lists "Default filter" when none does, and the bar says "Default filter" while it is the one applied.
- **A change the file refuses isn't kept.** The bar says why: a newer TablePro wrote the file, or the disk refused the write. What goes with a dropped table or a deleted connection is taken out without a word.
- **A drop takes only what went with it.** The tables are listed from the server right before the drop and right after. A table that wasn't listed before, such as one renamed in a query tab, keeps its presets, its last filter, its column layout and its highlight rules under its old name.
- **The bar's commands take a second line** when Match, Presets, Apply and Clear don't fit at the width they ask for.

## Consequences

- A default on a column that is gone fails when the table opens. The bar shows the server's reason, and Clear and "Remove default filter" both work there.
- The Linux app can use the same core file ([roadmap S-10](../../../ROADMAP.md)).
