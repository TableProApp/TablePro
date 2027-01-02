# Puts the old behaviour back, run in apple/. Each text must be there exactly once.
from pathlib import Path
def sub(path, *pairs):
    text = Path(path).read_text()
    for old, new in pairs:
        assert text.count(old) == 1, (path, text.count(old), old)
        text = text.replace(old, new)
    Path(path).write_text(text)
sub("TablePro/Core/Compare/CompareIndexRules.swift",
    ("writesKeyOrder = source.keyOrder != .ignored && target.keyOrder != .ignored", "writesKeyOrder = comparesKeyOrder"))
sub("TablePro/Core/Compare/StructureDiffEngine+Members.swift",
    ("String(index.isHidden)", 'String(false)'),
    ("if !options.ignoreCommentsAndOwners {\n            parts.append(options.normalizedText(index.catalogComment) ?? \"\")\n        }", ""))
sub("TablePro/Core/Compare/CompareSyncEngineFamily.swift",
    ("return release.version >= (release.isMariaDB ? (10, 6) : (8, 0))", "return release.version >= (0, 0)"))
sub("TablePro/Core/Compare/SyncSafetyClassifier.swift",
    ("if old.catalogComment != nil, old.catalogComment != new.catalogComment {", "if old.name == new.name {"))
sub("TablePro/Core/SchemaTracking/ReplicaIdentity.swift",
    ("guard !support.rows.isEmpty else { return nil }", "guard support.rows.count > 1 else { return nil }"))
sub("TablePro/Core/SchemaTracking/SchemaChangeScript.swift",
    ('lost + " " + String(localized: "Its comment isn\'t kept either.")', 'lost'))
sub("TablePro/Models/Schema/IndexDefinition.swift",
    ("catalogKeys = ascending.map { CatalogSpelling(value: keyShape, spelling: $0) }", "catalogKeys = ascending.flatMap { _ in nil }"))
sub("Plugins/MySQLDriverPlugin/MySQLCreateTableSQL.swift",
    ("[options.hiddenWord].compactMap { $0 }", "[String]()"),
    ("guard options.hiddenWord == nil, let word", "guard let word"))
sub("Plugins/MySQLDriverPlugin/MySQLIndexGrouping.swift",
    ('? "INDEX_COMMENT" : "NULL"', '? "NULL" : "NULL"'),
    ("hidden = MySQLServerVersion.hiddenIndex(banner: banner, flavor: flavor)", "hidden = nil"))
