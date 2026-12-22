#!/usr/bin/env python3
"""Fail when SQL a DuckDB driver writes for itself calls a function, or builds a list, without naming system.main.

DuckDB looks a bare function up in the opened file's own schema before system.main, so a macro the file stores under
a built-in's name runs in its place. The drivers refuse a file whose macros take a built-in's name when they open or
attach it; naming system.main in their own catalog reads, probes and render statements is the second layer, the one
that still holds for a catalog the user attaches and switches to by hand. A `[...]` list literal binds list_value and
a subscript list_extract, the same way. Operators, comparisons and casts are left to the open check: an operator has
no qualified spelling, and a built-in macro looks its own calls up along the path whatever name the caller writes.
Skipped: SQL comments and string literals inside the SQL, a column list after an alias, logged or localized text,
Rust tests, and the expressions a file stores, listed below.

Usage:
    check-duckdb-qualified-calls.py [path...]    # default: every source that writes the drivers' own DuckDB SQL
"""

import importlib.util
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

_SPEC = importlib.util.spec_from_file_location(
    "swift_string_literals", ROOT / "apple/scripts/ci/swift_string_literals.py"
)
_SWIFT = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(_SWIFT)

DEFAULT_PATHS = [
    ROOT / "apple/Plugins/DuckDBDriverPlugin",
    ROOT / "apple/Packages/TableProCore/Sources/TableProDuckDBCore",
    ROOT / "core/crates/drivers/duckdb/src",
]

# The dialect builds the SQL the app shows and saves for a table (counts, filters, cell values), which the open check
# covers and which keeps the engine's ordinary spelling.
EXCLUDED_FILES = {"dialect.rs"}

# A default the driver writes into a table's DDL is part of the file's own schema, not a statement the driver runs, and
# the Rust catalog reads such a default back to classify it.
STORED_EXPRESSIONS = {("DuckDBSchemaQueries.swift", "nextval"), ("catalog/mod.rs", "nextval")}

# Unquoted words a parenthesis follows that DuckDB parses as grammar, statement options, type modifiers or operators.
NOT_FUNCTIONS = {
    "all", "analyze", "and", "any", "array", "as", "between", "bigint", "blob", "boolean", "by", "case", "cast",
    "char", "check", "coalesce", "columns", "constraint", "copy", "cube", "database", "decimal", "default",
    "distinct", "double", "else", "enum", "except", "exclude", "exists", "explain", "extract", "filter", "float",
    "for", "foreign", "format", "from", "group", "grouping", "having", "if", "ilike", "in", "index", "insert",
    "integer", "intersect", "interval", "into", "is", "join", "key", "lateral", "like", "limit", "list", "map",
    "materialized", "not", "null", "nullif", "numeric", "of", "on", "or", "order", "over", "partition", "pivot",
    "primary", "qualify", "range", "recursive", "references", "rename", "replace", "returning", "rollup", "row",
    "rows", "sample", "select", "set", "sets", "some", "struct", "table", "then", "timestamp", "to", "try_cast",
    "union", "unique", "unpivot", "update", "using", "values", "varchar", "view", "when", "where", "window", "with",
    "within",
}

# A quoted name resolves along the path as a bare one does; "?" stands for an interpolated value and is no name. A
# name after `::` is a type.
CALL = re.compile(r'(?<![\w.$"])(?<!::)([A-Za-z_][A-Za-z0-9_$]*|"(?:[^"?]|"")+")\s*\(')
# `VARCHAR[]` is a list type, which binds nothing.
LIST = re.compile(r"\[(?!\])")
# A bracket is SQL only in a statement; elsewhere it is Swift or Rust text, a host literal or a configuration value.
STATEMENT = re.compile(r"\b(?:SELECT|FROM|SET|INSERT|UPDATE|DELETE|CREATE|ATTACH|COPY|WITH|VALUES|PRAGMA|CALL)\b")
ALIAS_COLUMNS = re.compile(r"(?:^|\W)(?:as|with|recursive)\s*$", re.I)
STRINGS_AND_COMMENTS = re.compile(r'"(?:[^"]|"")*"|\'(?:[^\']|\'\')*\'|--[^\n]*|/\*.*?\*/', re.S)

SWIFT_NOT_SQL = re.compile(
    r"String\(\s*localized:\s*$|\.(?:debug|info|notice|warning|error|fault|critical|log|trace)\(\s*$"
)
RUST_NOT_SQL = re.compile(
    r"(?:\b(?:debug|info|warn|error|trace|panic|unreachable|todo|assert|assert_eq|assert_ne|debug_assert)!\(|"
    r"\.(?:expect|context)\()\s*[^;]*$"
)
SWIFT_ESCAPE = re.compile(r'\\(["\\])')
INTERPOLATION = '"?"'


def blanked(match):
    token = match.group(0)
    if token.startswith('"'):
        return token
    return re.sub(r"[^\n]", " ", token)


def bare_calls(sql, exempt=frozenset()):
    """Yield (offset, name) for each call or list in `sql` that names no catalog."""
    text = STRINGS_AND_COMMENTS.sub(blanked, sql)
    for match in CALL.finditer(text):
        name = match.group(1)
        if ALIAS_COLUMNS.search(text, 0, match.start()):
            continue
        if name.startswith('"'):
            # A quoted table before a column list, `INSERT INTO "t" (a)`, is spaced; a quoted call is not.
            if match.group(0).endswith(name + "("):
                yield match.start(), name
            continue
        lowered = name.lower()
        if lowered in NOT_FUNCTIONS or lowered in exempt:
            continue
        yield match.start(), name
    if STATEMENT.search(text):
        for match in LIST.finditer(text):
            yield match.start(), "["


def rust_string_literals(source):
    """Yield (line, text, before) for each string literal of a Rust source outside comments and its tests module."""
    tests = re.search(r"^#\[cfg\(test\)\]\s*\n\s*mod \w+", source, re.M)
    if tests:
        source = source[:tests.start()]
    i = 0
    line = 1
    length = len(source)
    while i < length:
        char = source[i]
        if char == "\n":
            line += 1
            i += 1
        elif source.startswith("//", i):
            end = source.find("\n", i)
            i = length if end == -1 else end
        elif source.startswith("/*", i):
            end = source.find("*/", i + 2)
            end = length if end == -1 else end + 2
            line += source.count("\n", i, end)
            i = end
        elif char == "'" and re.match(r"'(?:[^'\\]|\\.[^']*)'", source[i:i + 12]):
            i = source.index("'", i + 2 if source[i + 1] == "\\" else i + 1) + 1
        elif char == '"' or (char in "rb" and re.match(r'(?:b?r#*"|b")', source[i:i + 8])
                             and (i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_"))):
            opener = re.match(r'(b?)(r?)(#*)"', source[i:]).group(0)
            raw = "r" in opener
            hashes = opener.count("#")
            closer = '"' + "#" * hashes
            before = source[max(0, i - 80):i]
            j = i + len(opener)
            pieces = []
            while j < length and not source.startswith(closer, j):
                if not raw and source[j] == "\\":
                    following = source[j + 1:j + 2]
                    if following == "\n":
                        j += 2
                        while j < length and source[j] in " \t\n":
                            j += 1
                        pieces.append(" ")
                        continue
                    pieces.append({"n": "\n", "t": " ", '"': '"', "\\": "\\"}.get(following, " "))
                    j += 2
                    continue
                pieces.append(source[j])
                j += 1
            yield line, "".join(pieces), before
            line += source.count("\n", i, j)
            i = j + len(closer)
        else:
            i += 1


# A `format!` argument reads as an interpolated name; `{{` and `}}` are braces in the text.
FORMAT_ARGUMENT = re.compile(r"\{\{|\}\}|\{[^{}]*\}")


def format_text(text):
    return FORMAT_ARGUMENT.sub(lambda match: match.group(0)[0] if len(match.group(0)) == 2 else INTERPOLATION, text)


def violations(path):
    found = []
    source = path.read_text(encoding="utf-8")
    exempt = frozenset(name for suffix, name in STORED_EXPRESSIONS if path.as_posix().endswith(suffix))
    if path.suffix == ".rs":
        literals = ((line, format_text(text), before) for line, text, before in rust_string_literals(source))
        not_sql = RUST_NOT_SQL
    else:
        literals = (
            (line, SWIFT_ESCAPE.sub(r"\1", text), before)
            for line, text, before in _SWIFT.string_literals(source, INTERPOLATION)
        )
        not_sql = SWIFT_NOT_SQL
    for line, sql, before in literals:
        if not_sql.search(before):
            continue
        for offset, name in bare_calls(sql, exempt):
            found.append((line + sql.count("\n", 0, offset), name))
    return sorted(found)


def source_files(paths):
    for path in paths:
        if path.is_file():
            yield path
        elif path.is_dir():
            for pattern in ("*.swift", "*.rs"):
                yield from (file for file in sorted(path.rglob(pattern)) if file.name not in EXCLUDED_FILES)


def main(argv):
    paths = [Path(arg) for arg in argv] or DEFAULT_PATHS
    missing = [path for path in paths if not path.exists()]
    if missing:
        for path in missing:
            print(f"error: {path} does not exist", file=sys.stderr)
        return 2
    failures = 0
    for path in source_files(paths):
        for line, name in violations(path):
            failures += 1
            if name == "[":
                print(f"{path}:{line}: a [...] list or subscript names no catalog; "
                      "write system.main.list_value(...) or system.main.list_extract(...)")
            else:
                print(f"{path}:{line}: {name}(...) names no catalog; call it as system.main.{name}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
