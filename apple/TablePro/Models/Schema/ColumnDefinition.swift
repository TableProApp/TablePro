//
//  ColumnDefinition.swift
//  TablePro
//
//  Represents a column definition for schema editing.
//

import Foundation
import TableProPluginKit

/// Column definition for schema modification (editable structure tab)
struct EditableColumnDefinition: Hashable, Codable, Identifiable {
    var id: UUID
    var name: String
    var dataType: String
    var isNullable: Bool
    var defaultValue: String?
    var autoIncrement: Bool
    var unsigned: Bool  // MySQL only
    var comment: String?
    var collation: String?
    var onUpdate: String?  // MySQL timestamp columns
    var charset: String?
    var extra: String?
    var generationExpression: String?
    var generationKind: GenerationKind?
    /// Not encoded: it names columns of the table it was read from.
    var columnCheck: String?

    var isPrimaryKey: Bool

    /// The server's own spellings of `dataType`, `defaultValue`, `generationExpression` and
    /// `collation` for a `CREATE TABLE`, carried from the catalog read.
    ///
    /// Each applies only while its field still holds the value it was read with. An edit in the
    /// structure editor changes the field, and a spelling that outlived it would recreate the column
    /// as it used to be. The pair is stored rather than cleared on edit, so changing a type and
    /// changing it back restores the spelling and leaves the column equal to the one loaded: cleared,
    /// that column stayed staged as a change no statement could express, and the save was refused.
    ///
    /// Not encoded. A column pasted from the clipboard can come from another connection, where a
    /// `public.geometry` names a schema this one may not have.
    var ddlSpelling: String? { catalogType?.spelling(for: dataType) }
    var ddlDefault: String? { catalogDefault?.spelling(for: defaultValue) }
    var ddlGenerationExpression: String? { catalogGeneration?.spelling(for: generationExpression) }
    /// Paired with a `collation` that can be nil: PostgreSQL shows no collation name for a column
    /// declared `COLLATE "default"` over a type whose own collation is `C`, and that column still
    /// has one to write.
    var ddlCollation: String? { catalogCollation?.spelling(for: collation) }
    /// Paired with `dataType` like the spellings above: a type typed into the structure editor is
    /// classified as the user wrote it, and the catalog's hint returns if the edit is undone.
    var classificationTypeName: String? { catalogClassification?.spelling(for: dataType) }

    /// What a classifier reads. `ColumnInfo.typeNameForClassification` says why it is not `dataType`.
    var typeNameForClassification: String { classificationTypeName ?? dataType }

    private var catalogType: CatalogSpelling<String>?
    private var catalogDefault: CatalogSpelling<String>?
    private var catalogGeneration: CatalogSpelling<String>?
    private var catalogCollation: CatalogSpelling<String?>?
    private var catalogClassification: CatalogSpelling<String>?

    var identity: PluginIdentityOptions? { autoIncrement ? catalogIdentity : nil }
    // Kept while auto increment is off, so turning it back on leaves the column equal to the one loaded.
    private var catalogIdentity: PluginIdentityOptions?

    var isInvisible: Bool {
        get { invisibleMark == true }
        set { invisibleMark = newValue ? true : nil }
    }
    // Optional, so a column copied by a version without it still decodes.
    private var invisibleMark: Bool?

    private enum CodingKeys: String, CodingKey {
        case id, name, dataType, isNullable, defaultValue, autoIncrement, unsigned, comment, collation
        case onUpdate, charset, extra, generationExpression, generationKind, isPrimaryKey
        // Two numbers name nothing on the server they were read from, so unlike a spelling they travel with a paste.
        case catalogIdentity = "identity"
        case invisibleMark = "isInvisible"
    }

    static let currentTimestampExpression = "CURRENT_TIMESTAMP"

    /// Spelled out rather than left to the memberwise init so the two generation fields can carry
    /// defaults. `redundant_optional_initialization` is on under `swiftlint --strict`, so `= nil`
    /// on the stored properties is not an option.
    init(
        id: UUID,
        name: String,
        dataType: String,
        isNullable: Bool,
        defaultValue: String?,
        autoIncrement: Bool,
        unsigned: Bool,
        comment: String?,
        collation: String?,
        onUpdate: String?,
        charset: String?,
        extra: String?,
        generationExpression: String? = nil,
        generationKind: GenerationKind? = nil,
        columnCheck: String? = nil,
        identity: PluginIdentityOptions? = nil,
        isPrimaryKey: Bool,
        ddlSpelling: String? = nil,
        ddlDefault: String? = nil,
        ddlGenerationExpression: String? = nil,
        ddlCollation: String? = nil,
        classificationTypeName: String? = nil,
        isInvisible: Bool = false
    ) {
        self.id = id
        self.name = name
        self.dataType = dataType
        self.isNullable = isNullable
        self.defaultValue = defaultValue
        self.autoIncrement = autoIncrement
        self.unsigned = unsigned
        self.comment = comment
        self.collation = collation
        self.onUpdate = onUpdate
        self.charset = charset
        self.extra = extra
        self.generationExpression = generationExpression
        self.generationKind = generationKind
        self.columnCheck = columnCheck
        self.catalogIdentity = identity
        self.isPrimaryKey = isPrimaryKey
        self.catalogType = ddlSpelling.map { CatalogSpelling(value: dataType, spelling: $0) }
        self.catalogDefault = Self.catalogSpelling(value: defaultValue, spelling: ddlDefault)
        self.catalogGeneration = Self.catalogSpelling(value: generationExpression, spelling: ddlGenerationExpression)
        self.catalogCollation = ddlCollation.map { CatalogSpelling(value: collation, spelling: $0) }
        self.catalogClassification = classificationTypeName.map { CatalogSpelling(value: dataType, spelling: $0) }
        self.invisibleMark = isInvisible ? true : nil
    }

    private static func catalogSpelling(value: String?, spelling: String?) -> CatalogSpelling<String>? {
        guard let value, let spelling else { return nil }
        return CatalogSpelling(value: value, spelling: spelling)
    }

    /// For a column said again in another engine's words, where none of this server's spellings
    /// name anything the target has. The classification hint stays: it names a kind, not an object,
    /// and a domain column still holds an integer wherever it is written.
    mutating func dropCatalogSpellings() {
        catalogType = nil
        catalogDefault = nil
        catalogGeneration = nil
        catalogCollation = nil
    }

    /// The same column with the catalog's own spellings dropped and its collation said the way
    /// another schema resolves it: the one name a comparison still has to write.
    ///
    /// `dataType`, `defaultValue` and `generationExpression` are already schema-relative on the side
    /// they were read from, so the catalog spellings, which name the source's schema, would bind the
    /// target's column to the source's types. A collation has no such spelling to fall back on:
    /// dropped outright, `ALTER ... TYPE` resets the column to its type's default collation, which
    /// changes sort order and uniqueness on a column the comparison reported as matching.
    func droppingCatalogSpellings(collationRelativeTo schema: String?) -> EditableColumnDefinition {
        var copy = self
        let collationSpelling = catalogCollation
        let hadCatalogType = catalogType != nil
        copy.dropCatalogSpellings()
        if hadCatalogType {
            copy.catalogType = CatalogSpelling(value: dataType, spelling: dataType)
        }
        copy.catalogCollation = collationSpelling.map {
            CatalogSpelling(value: $0.value, spelling: SchemaRelativeSpelling.of($0.spelling, ownSchema: schema))
        }
        return copy
    }

    /// The same column holding `other`'s character set and collation, with the catalog spelling
    /// that goes with them.
    ///
    /// For a comparison that reports no collation difference: a column changed for some other reason
    /// is rewritten whole on engines that restate the column to alter it, and with the source's
    /// collation in it that rewrite changed a collation the comparison had left alone. Only for a
    /// column of `other`'s type: a collation is read on its type, and `INT CHARACTER SET utf8mb4` is
    /// a syntax error.
    func keepingCollation(of other: EditableColumnDefinition) -> EditableColumnDefinition {
        var copy = self
        copy.charset = other.charset
        copy.collation = other.collation
        copy.catalogCollation = other.catalogCollation
        return copy
    }

    // When the seed is ignored: `other`'s seed with this column's increment and kind, or `other`'s where this one has
    // none. A plain `other` has no seed to keep, so the seed is left unread.
    func keepingIdentitySeed(of other: EditableColumnDefinition) -> EditableColumnDefinition {
        var copy = self
        guard let kept = other.catalogIdentity else {
            copy.catalogIdentity = catalogIdentity?.kind.map {
                PluginIdentityOptions(seed: "", increment: catalogIdentity?.increment ?? "", kind: $0)
            }
            return copy
        }
        copy.catalogIdentity = PluginIdentityOptions(
            seed: kept.seed,
            increment: catalogIdentity?.increment ?? kept.increment,
            kind: catalogIdentity?.kind ?? kept.kind
        )
        return copy
    }

    // The kind means the same on every engine that has one, where a seed and an increment may not.
    mutating func dropIdentityOptions() {
        catalogIdentity = catalogIdentity?.kind.map { PluginIdentityOptions(seed: "", increment: "", kind: $0) }
    }

    // An engine that writes `IDENTITY(seed, increment)` refuses an empty pair, which Oracle and SAP HANA read; its
    // own default stands in for options never read.
    mutating func dropUnreadIdentityOptions() {
        guard let identity = catalogIdentity, identity.kind != nil, identity.seed.isEmpty, identity.increment.isEmpty
        else { return }
        catalogIdentity = nil
    }

    // For a table created to take the source's keys on an engine with no form that overrides an ALWAYS identity.
    func generatedByDefault() -> EditableColumnDefinition {
        guard let identity = catalogIdentity, identity.kind == .always else { return self }
        var copy = self
        copy.catalogIdentity = PluginIdentityOptions(
            seed: identity.seed, increment: identity.increment, kind: .byDefault
        )
        return copy
    }

    /// Create a placeholder column for adding new columns
    static func placeholder() -> EditableColumnDefinition {
        EditableColumnDefinition(
            id: UUID(),
            name: "",
            dataType: "",
            isNullable: true,
            defaultValue: nil,
            autoIncrement: false,
            unsigned: false,
            comment: nil,
            collation: nil,
            onUpdate: nil,
            charset: nil,
            extra: nil,
            isPrimaryKey: false
        )
    }

    var isGenerated: Bool { generationExpression?.isEmpty == false }

    var hasNullDefault: Bool { ColumnDefaultLiteral.isNull(defaultValue) }

    /// A column that stops accepting NULL cannot keep NULL as its default: MySQL and MariaDB refuse
    /// `NOT NULL DEFAULT NULL` with `ERROR 1067`, and elsewhere the pair only moves the failure to
    /// the first insert that relies on it. The default goes with the nullability, in one edit, so
    /// undo brings both back.
    mutating func setNullable(_ isNullable: Bool) {
        self.isNullable = isNullable
        guard !isNullable, hasNullDefault else { return }
        defaultValue = nil
    }

    /// One write for the pair, since MySQL refuses a collation from another character set.
    mutating func setCharacterSet(_ name: String?, collation: String?) {
        charset = name
        self.collation = collation
    }

    /// MySQL refuses `INT CHARACTER SET latin1` with ERROR 1064, so the pair goes in the same edit.
    mutating func setDataType(_ dataType: String) {
        self.dataType = dataType
        guard !ColumnTextType.takesCharacterSet(dataType) else { return }
        setCharacterSet(nil, collation: nil)
    }

    var hasName: Bool { !name.trimmingCharacters(in: .whitespaces).isEmpty }

    var hasDataType: Bool { !dataType.trimmingCharacters(in: .whitespaces).isEmpty }

    /// Check if this definition is valid (not a placeholder)
    var isValid: Bool { hasName && hasDataType }

    /// Whether this column, as edited, lacks something a save has to write.
    ///
    /// A column the save adds is written from nothing, so it needs a name and a type. A loaded one
    /// only has to keep what it had. SQLite reports a column declared without a type as type `''`,
    /// and SQLite and MongoDB both hold a column or field whose name is empty, so an edit is never
    /// asked for a name or a type the column did not have when it was read.
    func isIncomplete(over loaded: EditableColumnDefinition?) -> Bool {
        !hasSavableName(over: loaded) || !hasSavableDataType(over: loaded)
    }

    /// Whether the name this column is saved under is one the table holds.
    ///
    /// A blank name is a real name when the column was read with one: SQLite keeps `""` and `"   "`
    /// as two columns, and renaming one onto the other fails with "duplicate column name". A blank
    /// name on a column that is new, or that had a name when it was read, is still to be filled in.
    func hasSavableName(over loaded: EditableColumnDefinition?) -> Bool {
        hasName || loaded?.hasName == false
    }

    func hasSavableDataType(over loaded: EditableColumnDefinition?) -> Bool {
        hasDataType || loaded?.hasDataType == false
    }

    static func from(_ columnInfo: ColumnInfo) -> EditableColumnDefinition {
        EditableColumnDefinition(
            id: columnInfo.id,
            name: columnInfo.name,
            dataType: columnInfo.dataType,
            isNullable: columnInfo.isNullable,
            defaultValue: columnInfo.defaultValue,
            // PostgreSQL, Oracle and SAP HANA report an identity by its kind alone, with no `extra`.
            autoIncrement: columnInfo.extra?.lowercased().contains("auto_increment") == true
                || columnInfo.extra == "IDENTITY"
                || columnInfo.identityKind != nil
                || columnInfo.identity?.kind != nil,
            unsigned: columnInfo.dataType.contains("unsigned"),
            comment: columnInfo.comment,
            collation: columnInfo.collation,
            onUpdate: onUpdateExpression(fromExtra: columnInfo.extra),
            charset: columnInfo.charset,
            extra: columnInfo.extra,
            generationExpression: columnInfo.generationExpression,
            generationKind: columnInfo.generationKind,
            columnCheck: columnInfo.columnCheck,
            identity: columnInfo.identity,
            isPrimaryKey: columnInfo.isPrimaryKey,
            ddlSpelling: columnInfo.ddlSpelling,
            ddlDefault: columnInfo.ddlDefault,
            ddlGenerationExpression: columnInfo.ddlGenerationExpression,
            ddlCollation: columnInfo.ddlCollation,
            classificationTypeName: columnInfo.classificationTypeName,
            isInvisible: columnInfo.isInvisible
        )
    }

    /// Normalised to the bare expression: fractional-second precision is redundant with the
    /// column's declared type and is re-derived when generating DDL.
    private static func onUpdateExpression(fromExtra extra: String?) -> String? {
        guard let extra, extra.lowercased().contains("on update") else { return nil }
        return currentTimestampExpression
    }

    func toPlugin() -> PluginColumnDefinition {
        var definition = PluginColumnDefinition(
            name: name, dataType: dataType, isNullable: isNullable, defaultValue: defaultValue,
            isPrimaryKey: isPrimaryKey, autoIncrement: autoIncrement, comment: comment,
            unsigned: unsigned, onUpdate: onUpdate, charset: charset, collation: collation,
            generationExpression: generationExpression, generationKind: generationKind,
            ddlSpelling: ddlSpelling,
            ddlDefault: ddlDefault,
            ddlGenerationExpression: ddlGenerationExpression,
            ddlCollation: ddlCollation,
            columnCheck: columnCheck,
            identity: identity
        )
        definition.isInvisible = isInvisible
        return definition
    }

    /// Convert back to ColumnInfo
    func toColumnInfo() -> ColumnInfo {
        ColumnInfo(
            name: name,
            dataType: dataType,
            isNullable: isNullable,
            isPrimaryKey: isPrimaryKey,
            defaultValue: defaultValue,
            extra: extra,
            charset: charset,
            collation: collation,
            comment: comment,
            isGenerated: isGenerated,
            generationExpression: generationExpression,
            generationKind: generationKind,
            ddlSpelling: ddlSpelling,
            ddlDefault: ddlDefault,
            ddlGenerationExpression: ddlGenerationExpression,
            ddlCollation: ddlCollation,
            classificationTypeName: classificationTypeName,
            columnCheck: columnCheck,
            identity: identity,
            isInvisible: isInvisible
        )
    }

    /// A copy under a fresh identity, for paste and duplicate. Assigning `id` rather than
    /// re-listing every property is what stops a newly added field being silently dropped here.
    func withNewIdentity() -> EditableColumnDefinition {
        var copy = self
        copy.id = UUID()
        return copy
    }

    /// The expression is SQL of the engine it was copied from. In another kind of database the column keeps it only where
    /// `showsExpression` lets it be corrected, and an ephemeral column never does, since no other engine has one.
    func pasted(
        from source: DatabaseType?, into target: DatabaseType, showsExpression: Bool
    ) -> EditableColumnDefinition {
        var copy = withNewIdentity()
        guard let source, source != target else { return copy }
        copy.isInvisible = false
        if !showsExpression || !isReadable {
            copy.generationKind = nil
            copy.generationExpression = nil
            copy.extra = nil
        }
        return copy
    }
}
