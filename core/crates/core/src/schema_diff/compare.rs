use super::{ColumnFacet, SchemaDiffNote, SchemaDiffOptions};
use crate::column::{ColumnDefault, ColumnKind, ColumnType, SqlExpression};
use crate::ddl::{
    ColumnDefinition, DdlDialect, DraftColumn, DraftTableOptions, DraftType, ForeignKeyEnforcement, IdentityStyle,
    IndexStatement, PrimaryKeyChange, ReferentialAction, TableChanges, TableDefinition, TableDraft, TablePartitioning,
    ddl_sql, diff_table,
};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, IndexKey};
use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::catalog_text::{normal_form, unqualified_form};
use crate::value::Value;

/// What turns `target` into `wanted`, the source's table by the target's
/// names, and what still differs after that. `unread` are the source's
/// indexes `wanted` lacks because their statements could not be read.
pub(super) fn compare(
    wanted: &TableDefinition,
    target: &TableDefinition,
    unread: &[String],
    options: &SchemaDiffOptions,
    ddl: &dyn DdlDialect,
) -> (TableChanges, Vec<SchemaDiffNote>) {
    Comparison::new(options, ddl).run(wanted, target, unread)
}

/// What a table made from `wanted` still lacks.
pub(super) fn left_out(
    wanted: &TableDefinition,
    options: &SchemaDiffOptions,
    ddl: &dyn DdlDialect,
) -> Option<SchemaDiffNote> {
    let said = Comparison::new(options, ddl).key_options(wanted);
    said.map(|_| SchemaDiffNote::PrimaryKeyOptionsDiffer)
}

struct Comparison<'a> {
    options: &'a SchemaDiffOptions,
    ddl: &'a dyn DdlDialect,
    grammar: SqlGrammar,
    notes: Vec<SchemaDiffNote>,
}

impl<'a> Comparison<'a> {
    fn new(options: &'a SchemaDiffOptions, ddl: &'a dyn DdlDialect) -> Self {
        Self {
            options,
            ddl,
            grammar: ddl.sql_dialect().grammar(),
            notes: Vec::new(),
        }
    }

    fn run(
        mut self,
        wanted: &TableDefinition,
        target: &TableDefinition,
        unread: &[String],
    ) -> (TableChanges, Vec<SchemaDiffNote>) {
        // The draft takes the target's own spelling wherever the two say
        // the same, so `diff_table` finds only what differs.
        let mut draft = TableDraft::from_definition(target);
        draft.columns = wanted
            .columns
            .iter()
            .map(|column| match target.column(column.name()) {
                Some(before) => self.kept_column(column, before),
                None => DraftColumn {
                    original: None,
                    ..DraftColumn::from_definition(column.clone())
                },
            })
            .collect();
        // The source has an index of the name, so the target keeps its own.
        let (kept, compared): (Vec<_>, Vec<_>) = target
            .indexes
            .iter()
            .cloned()
            .partition(|index| unread.iter().any(|name| self.same_name(name, &index.name)));
        draft.indexes = self.indexes(&wanted.indexes, &compared);
        draft.indexes.extend(kept);
        draft.foreign_keys = self.foreign_keys(wanted, target);
        draft.options = self.table_options(wanted, target);

        let mut changes = diff_table(target, &draft);
        for column in &mut changes.added_columns {
            // An added column is written from its definition, which has
            // the expression, the collation and the seed.
            column.original = wanted.column(&column.name).cloned();
        }
        // A UNIQUE whose index cannot be dropped alone goes with its columns.
        changes.dropped_indexes.retain(|index| {
            let dropped = |name: &String| changes.dropped_columns.iter().any(|column| column.name() == name);
            self.ddl.index_removal(target, index).is_allowed() || !index.key_columns().iter().all(dropped)
        });
        // A user who only flags the columns leaves the key's order be. Two
        // tables whose keys have another order differ.
        let key = wanted.primary_key_columns();
        changes.primary_key = (key != target.primary_key_columns()).then(|| PrimaryKeyChange {
            from: target.effective_primary_key(),
            to: key.into_iter().map(str::to_owned).collect(),
        });
        if !self.options.ignore_column_order && shared_order(wanted, target) != shared_order(target, wanted) {
            self.notes.push(SchemaDiffNote::ColumnOrderDiffers);
        }
        if self.key_options(wanted) != self.key_options(target) {
            self.notes.push(SchemaDiffNote::PrimaryKeyOptionsDiffer);
        }
        if !self.same_partitioning(wanted.partitioning.as_ref(), target.partitioning.as_ref()) {
            self.notes.push(SchemaDiffNote::PartitioningDiffers);
        }
        self.notes.extend(engines_differ(wanted, target));
        (changes, self.notes)
    }

    /// What the primary key says beyond its columns, `None` for nothing.
    fn key_options(&self, table: &TableDefinition) -> Option<String> {
        let index = table.indexes.iter().find(|index| index.primary)?;
        let columns = ddl_sql::column_list(self.ddl.sql_dialect(), &index.key_columns());
        let text = self.normal(index.constraint.as_deref()?);
        let plain = self.normal(&format!("PRIMARY KEY ({columns})"));
        (text != plain).then_some(text)
    }

    fn same_partitioning(&self, left: Option<&TablePartitioning>, right: Option<&TablePartitioning>) -> bool {
        let same = |left: &String, right: &String| self.normal(left) == self.normal(right);
        match (left, right) {
            (Some(TablePartitioning::Parts { scheme: left }), Some(TablePartitioning::Parts { scheme: right }))
            | (Some(TablePartitioning::Parent { scheme: left }), Some(TablePartitioning::Parent { scheme: right })) => {
                same(left, right)
            }
            (
                Some(TablePartitioning::Partition { parent, bound, scheme }),
                Some(TablePartitioning::Partition {
                    parent: other_parent,
                    bound: other_bound,
                    scheme: other_scheme,
                }),
            ) => {
                parent == other_parent
                    && same(bound, other_bound)
                    && match (scheme, other_scheme) {
                        (Some(scheme), Some(other)) => same(scheme, other),
                        (scheme, other) => scheme == other,
                    }
            }
            (left, right) => left.is_none() && right.is_none(),
        }
    }

    fn kept_column(&mut self, wanted: &ColumnDefinition, target: &ColumnDefinition) -> DraftColumn {
        let mut draft = DraftColumn::from_definition(wanted.clone());
        let (from, to) = (&target.attributes, &wanted.attributes);
        if self.same_type(&wanted.info.column_type, &target.info.column_type) {
            draft.column_type = DraftType::Catalog(target.info.column_type.clone());
        }
        let computed = from.generated.is_some() || to.generated.is_some();
        let serial = |column: &ColumnDefinition| column.attributes.identity == IdentityStyle::SequenceDefault;
        match (serial(wanted), serial(target)) {
            // A serial's default names the sequence of its own table.
            (true, false) => draft.default = ColumnDefault::None,
            // Turning the numbering off drops the default.
            (false, true) if wanted.info.default.is_none() => draft.default = target.info.default.clone(),
            (true, true) => draft.default = target.info.default.clone(),
            _ if computed || self.same_default(&wanted.info.default, &target.info.default) => {
                draft.default = target.info.default.clone();
            }
            _ => {}
        }
        if self.options.ignore_comments {
            draft.comment.clone_from(&target.info.comment);
        }
        let mut facets = Vec::new();
        let recollated = draft.collation_differs(Some(from));
        if self.options.ignore_collation || !self.ddl.capabilities().column_collations {
            draft.character_set.clone_from(&from.character_set);
            draft.collation = from.collation.as_ref().map(|collation| collation.name.clone());
            if !self.options.ignore_collation && recollated {
                facets.push(ColumnFacet::Collation);
            }
        }
        facets.extend(self.fixed_facets(wanted, target));
        self.notes
            .extend(facets.into_iter().map(|facet| SchemaDiffNote::ColumnDiffers {
                column: target.name().to_owned(),
                facet,
            }));
        draft.original = Some(target.clone());
        draft
    }

    /// The parts of a kept column no `TableChanges` changes.
    fn fixed_facets(&self, wanted: &ColumnDefinition, target: &ColumnDefinition) -> Vec<ColumnFacet> {
        let (from, to) = (&target.attributes, &wanted.attributes);
        let same_expression = |left: Option<&SqlExpression>, right: Option<&SqlExpression>| match (left, right) {
            (Some(left), Some(right)) => self.normal(left.as_sql()) == self.normal(right.as_sql()),
            (left, right) => left.is_none() && right.is_none(),
        };
        let generated = match (&from.generated, &to.generated) {
            (Some(left), Some(right)) => {
                left.storage != right.storage || !same_expression(Some(&left.expression), Some(&right.expression))
            }
            (left, right) => left.is_some() != right.is_some(),
        };
        let numbered = wanted.info.is_auto_increment && target.info.is_auto_increment;
        let numbering = numbered && (from.identity != to.identity || from.identity_seed != to.identity_seed);
        let values = match (&target.info.column_type.kind, &wanted.info.column_type.kind) {
            (ColumnKind::Enum { .. }, ColumnKind::Enum { .. }) => {
                target.info.column_type.kind != wanted.info.column_type.kind
                    && self.same_type(&wanted.info.column_type, &target.info.column_type)
            }
            _ => false,
        };
        [
            (generated, ColumnFacet::Generated),
            (numbering, ColumnFacet::Numbering),
            (values, ColumnFacet::TypeValues),
            (
                !same_expression(from.on_update.as_ref(), to.on_update.as_ref()),
                ColumnFacet::OnUpdate,
            ),
            (
                !same_expression(from.check.as_ref(), to.check.as_ref()),
                ColumnFacet::Check,
            ),
            (from.visibility != to.visibility, ColumnFacet::Visibility),
            (
                from.spatial_reference != to.spatial_reference,
                ColumnFacet::SpatialReference,
            ),
            (from.sparse != to.sparse, ColumnFacet::Sparse),
            (from.masking_function != to.masking_function, ColumnFacet::Masking),
            (from.storage != to.storage, ColumnFacet::Storage),
            (from.compression != to.compression, ColumnFacet::Compression),
        ]
        .into_iter()
        .filter_map(|(differs, facet)| differs.then_some(facet))
        .collect()
    }

    /// Whether two declarations name one type. An extension's type can be
    /// installed in another schema on each side.
    fn same_type(&self, left: &ColumnType, right: &ColumnType) -> bool {
        match (&left.catalog, &right.catalog) {
            (Some(left), Some(right)) => {
                let form = |sql: &str| unqualified_form(sql, self.grammar, false);
                form(left.declaration.as_sql()) == form(right.declaration.as_sql())
            }
            (None, None) => left == right,
            _ => false,
        }
    }

    fn same_default(&self, left: &ColumnDefault, right: &ColumnDefault) -> bool {
        let absent =
            |default: &ColumnDefault| matches!(default, ColumnDefault::None | ColumnDefault::Literal(Value::Null));
        match (left, right) {
            (ColumnDefault::Expression(left), ColumnDefault::Expression(right)) => {
                self.normal(left.as_sql()) == self.normal(right.as_sql())
            }
            (left, right) => left == right || (absent(left) && absent(right)),
        }
    }

    fn indexes(&mut self, wanted: &[IndexInfo], target: &[IndexInfo]) -> Vec<IndexInfo> {
        let secondary = |indexes: &[IndexInfo]| -> Vec<IndexInfo> {
            indexes.iter().filter(|index| !index.primary).cloned().collect()
        };
        let (wanted, target) = (secondary(wanted), secondary(target));
        let matched = matched(
            &wanted,
            &target,
            |index| Some(&index.name),
            |left, right| self.same_index(left, right),
        );
        for (index, kept) in wanted.iter().zip(&matched) {
            if let Some(kept) = kept
                .map(|at| &target[at])
                .filter(|kept| !self.same_name(&kept.name, &index.name))
            {
                self.notes.push(SchemaDiffNote::IndexNameDiffers {
                    source: index.name.clone(),
                    target: kept.name.clone(),
                });
            }
        }
        aligned(wanted, &target, &matched)
    }

    /// Both statements say all there is to an index, and a constraint as
    /// much of the one it owns. With one missing, only the keys are left.
    fn same_index(&self, left: &IndexInfo, right: &IndexInfo) -> bool {
        let fold = self.options.ignore_identifier_case;
        let comments = !self.options.ignore_comments;
        let signature = |index: &IndexInfo| match (&index.constraint, &index.definition) {
            (Some(constraint), _) => Some(self.normal(constraint)),
            (None, Some(sql)) => {
                let statement = IndexStatement::read(sql, self.grammar)?;
                Some(statement.signature(fold, comments).join(" "))
            }
            (None, None) => None,
        };
        if let (Some(left), Some(right)) = (signature(left), signature(right)) {
            return left == right;
        }
        let keys = |index: &IndexInfo| -> Vec<(bool, String, bool)> {
            index
                .keys
                .iter()
                .map(|key| match key {
                    IndexKey::Column { name, descending } => (false, name.clone(), *descending),
                    IndexKey::Expression { sql, descending } => (true, self.normal(sql), *descending),
                })
                .collect()
        };
        let predicate = |index: &IndexInfo| index.predicate.as_deref().map(|sql| self.normal(sql));
        left.unique == right.unique && keys(left) == keys(right) && predicate(left) == predicate(right)
    }

    fn foreign_keys(&mut self, wanted: &TableDefinition, target: &TableDefinition) -> Vec<ForeignKeyInfo> {
        let schema = target.table.schema.as_deref();
        let matched = matched(
            &wanted.foreign_keys,
            &target.foreign_keys,
            |key| (!key.details.unnamed).then_some(&key.name),
            |left, right| self.same_foreign_key(left, right, schema),
        );
        for (key, kept) in wanted.foreign_keys.iter().zip(&matched) {
            let Some(kept) = kept.map(|at| &target.foreign_keys[at]) else {
                continue;
            };
            let named = !kept.details.unnamed && !key.details.unnamed;
            if named && !self.same_name(&kept.name, &key.name) {
                self.notes.push(SchemaDiffNote::ForeignKeyNameDiffers {
                    source: key.name.clone(),
                    target: kept.name.clone(),
                });
            }
            if kept.details.enforcement != key.details.enforcement {
                self.notes
                    .push(SchemaDiffNote::ForeignKeyValidationDiffers(kept.name.clone()));
            }
        }
        aligned(wanted.foreign_keys.clone(), &target.foreign_keys, &matched)
    }

    /// A key with no schema of its own references the table's. Whether the
    /// rows already there were checked is about them and not the key.
    fn same_foreign_key(&self, left: &ForeignKeyInfo, right: &ForeignKeyInfo, own: Option<&str>) -> bool {
        let schema = |key: &ForeignKeyInfo| {
            key.ref_schema
                .as_deref()
                .filter(|schema| !schema.is_empty())
                .or(own)
                .map(str::to_owned)
        };
        let action = |action: Option<ReferentialAction>| action.filter(|action| !action.is_default());
        let same_names = |left: &[String], right: &[String]| {
            left.len() == right.len() && left.iter().zip(right).all(|(left, right)| self.same_name(left, right))
        };
        let details = |key: &ForeignKeyInfo| {
            let details = &key.details;
            let off = details.enforcement == ForeignKeyEnforcement::Off;
            (details.match_full, details.deferral, off, details.unmodeled.clone())
        };
        same_names(&left.columns, &right.columns)
            && details(left) == details(right)
            && same_names(&left.ref_columns, &right.ref_columns)
            && self.same_name(&left.ref_table, &right.ref_table)
            && schema(left) == schema(right)
            && action(left.on_delete) == action(right.on_delete)
            && action(left.on_update) == action(right.on_update)
    }

    fn table_options(&self, wanted: &TableDefinition, target: &TableDefinition) -> Option<DraftTableOptions> {
        let mut draft = DraftTableOptions::from_options(target.options.as_ref()?);
        let Some(wanted) = &wanted.options else {
            return Some(draft);
        };
        if !self.options.ignore_collation {
            draft.character_set.clone_from(&wanted.character_set);
            draft.collation.clone_from(&wanted.collation);
        }
        if !self.options.ignore_auto_increment_seed {
            draft.next_auto_increment = wanted.next_auto_increment;
        }
        Some(draft)
    }

    fn same_name(&self, left: &str, right: &str) -> bool {
        left == right || (self.options.ignore_identifier_case && left.to_lowercase() == right.to_lowercase())
    }

    fn normal(&self, sql: &str) -> String {
        normal_form(sql, self.grammar, self.options.ignore_identifier_case)
    }
}

fn engines_differ(wanted: &TableDefinition, target: &TableDefinition) -> Option<SchemaDiffNote> {
    let engine = |table: &TableDefinition| table.options.as_ref()?.engine.clone();
    let (source, target) = (engine(wanted)?, engine(target)?);
    (!source.eq_ignore_ascii_case(&target)).then_some(SchemaDiffNote::EngineDiffers { source, target })
}

/// The target member each wanted one is: the same one under its own name
/// first, then the same under another. A target whose name another
/// wanted member has is not taken, since that one needs the name. A
/// member without a name is matched by what it is alone.
fn matched<T>(
    wanted: &[T],
    target: &[T],
    name: impl Fn(&T) -> Option<&String>,
    same: impl Fn(&T, &T) -> bool,
) -> Vec<Option<usize>> {
    let mut free = vec![true; target.len()];
    let mut matched: Vec<Option<usize>> = wanted
        .iter()
        .map(|member| {
            let at = target
                .iter()
                .position(|other| name(member).is_some() && name(other) == name(member) && same(member, other))?;
            free[at] = false;
            Some(at)
        })
        .collect();
    for (member, slot) in wanted.iter().zip(&mut matched).filter(|(_, slot)| slot.is_none()) {
        *slot = (0..target.len()).find(|&at| {
            let taken = name(&target[at]);
            let needed = taken.is_some() && wanted.iter().any(|other| name(other) == taken);
            free[at] && !needed && same(member, &target[at])
        });
        if let Some(at) = *slot {
            free[at] = false;
        }
    }
    matched
}

/// The target's own member where one matched, and the wanted one where
/// none did.
fn aligned<T: Clone>(wanted: Vec<T>, target: &[T], matched: &[Option<usize>]) -> Vec<T> {
    wanted
        .into_iter()
        .zip(matched)
        .map(|(member, at)| at.map_or(member, |at| target[at].clone()))
        .collect()
}

/// The columns of `table` the other one has as well, in order.
fn shared_order<'a>(table: &'a TableDefinition, other: &TableDefinition) -> Vec<&'a str> {
    table
        .columns
        .iter()
        .map(ColumnDefinition::name)
        .filter(|name| other.column(name).is_some())
        .collect()
}
