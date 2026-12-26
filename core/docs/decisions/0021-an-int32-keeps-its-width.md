# 0021: An int32 keeps its width, and an edited value keeps its type

- **Status**: Accepted
- **Date**: 2026-11-11, extended 2026-12-26 from numbers to every value, and to SQLite

## Context

[Linux ADR 0014](../../../linux/docs/decisions/0014-lossless-values-and-dialects.md) gives `Value` one signed integer, `Int(i64)`, and leaves an integer's width to its column. That holds where the column declares a type. A MongoDB column is a census instead: the field's type over the first 1,000 documents ([drivers/mongodb.md](../drivers/mongodb.md#catalogue)). A field the census finds with numbers of two BSON types is a JSON column, which keeps each value's type. A document past the census can still hold an `int` in a field the census typed `long` or `double`. The driver read an int32 and a long as the same `Int`, and an edit was parsed by the column's kind and bound by its type name, so that edit rewrote the value's BSON type: an `int` became a `long` or a `double`. A long past 2^53 lost digits in a `double` field, and a long past the census in an `int` field was refused. Extended JSON and Copy as mongosh wrote a long that fits 32 bits as an int.

The same happens past numbers. A postcode `'02500'` in a field the census typed `int` saved as the number 1234 when edited to `01234`, and `K1A 0B1` was refused; a number, a boolean or a date in a field typed `string` saved as text.

SQLite has it without a sample. A column outside a STRICT table keeps whatever its affinity does not convert, and a column with no declared type converts nothing: `CREATE TABLE t (id, v)`, a view's computed column, a column `CREATE TABLE AS` made from an expression. An edit of the number 10 to 11 there stored the text `'11'`, which SQLite sorts and compares apart from the number.

## Decision

`Value::Int32(i32)` holds an int32 that an engine types apart from its column, and an edited value is written back in the type it was read as when the text names exactly one of that type. This holds in a column typed from a sample, and for a number in a SQLite column whose declared type does not hold it.

## Rationale

- **The width lives in the value.** ADR 0014 puts what the server sent in the value, with a variant per width where one matters (`Float32`, `Float64`). The read value already reaches the edit, the tracker and the FFI store, so only the int32 width was missing. Only the MongoDB driver produces `Int32`; every other engine keeps `Int` and the width on the column.
- **The same number either way.** `same_value`, `ValueIdentity`, `value::order` and the document brackets treat `Int32(n)` and `Int(n)` as one number, so an edit back to the read value is no edit and an `_id` key matches as MongoDB's index does.
- **The save carries the read value.** `RowUpdate::read` holds each assigned cell's read value, which the Linux tracker already kept as `CellEdit.original`. `document::bind_param` binds a number in the read's type when the new value is exactly a value of it: an integer in range, or a double whose shortest form is the decimal typed. Otherwise, and for a null, missing or new cell, the column's type applies. SQL engines ignore it.
- **The edit parses as the cell.** `parse_edit_text` takes the read value and parses as its type first, but only where the column's kind does not hold the read, which a column the server types never shows. So a long keeps its digits in a `double` field and is not refused in an `int` one, and text in an `int` field stays text. Text the read's type does not take is parsed by the column. NULL and an empty cell mean what they mean for the column, since that is what the editor shows.
- **SQLite keeps only numbers this way.** Any text can follow a number there, so a number read followed by a number typed is one, and anything else goes to the column. A whole number is an INTEGER. A number with a point or an exponent is the nearest REAL, as SQLite reads one in a statement: a fraction has no better type there, and text would sort and compare apart. A cell that holds text or NULL, and a new row, still take typed text as text: nothing says a number was meant. A column whose type only the server knows, such as PostgreSQL's `oid`, is read as a number and written as its text, so `ColumnType::stores_any_type` asks for an empty type name or `ANY`.
- **A number that would lose what was typed stays text.** This holds in a column that can keep text: SQLite's with no type and a sampled text field. Digits after a leading zero stay text, or a postcode typed over 2500 as `02500` would lose its zero. So does a leading `+`, which a phone number needs, and a whole number past 64 bits that a double does not hold exactly, since an identifier needs every digit. An INTEGER column refuses that last one as out of range.
- **Text writes the width.** Extended JSON writes `Int32` bare and `Int` as `$numberLong`; a mongosh literal writes `Int` as `NumberLong` unless the column is `int` and the value fits.
- **A toggle is a boolean, not text.** It picks a value, so it writes a boolean over text too: Linux builds the value, and Windows sends `CellEdit::Toggle`. A calendar writes a date into the cell's text, so what it picks keeps the cell's type.
- **The width does not cross the FFI.** `ValueKind::of_value` maps `Int32` to `Integer`; the result store keeps the width in a byte outside `ValueKind`, as it keeps a null, so a window still sends `Integer`.

## Consequences

- Every exhaustive match on `Value` has an `Int32` arm; each SQL driver binds and spells it as the integer it is.
- An edited int32 stays an int32, a long a long, a double a double and a Decimal128 a Decimal128, unless the new value is not one of those. The same goes for text, a boolean, a date, a UUID, an ObjectId and a document in a sampled field of another type.
- The way back is not a cell edit: text in an `int` field stays text when a number is typed over it. The document editor or a query changes a value's type.
- A long that fits 32 bits in an `int` field, past the census, is still refused when edited past 32 bits: the column's range applies, since nothing tells it from an int.
- Windows sends `Integer` for an int32 cell. A save from Windows needs the read value with its width, which the core's result store holds.

## Alternatives considered

- **Only the census decides.** It makes a field of mixed numbers JSON, but it cannot see a value past its first 1,000 documents.
- **Read the document at save time.** A race between the read and the write, and the statement no longer shows what is sent, which the write confirmation compares.
- **A per-row type vector beside the rows.** Every layer that carries a cell would carry it too: the page, the grid, the tracker and the FFI store.
