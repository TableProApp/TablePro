using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// The table designer's words for what the core refuses, blocks and loses, as the Linux structure tab words them.
internal static class DesignText
{
    public static string Unseen(IEnumerable<UnseenPart> parts) => Strings.Format(
        "StructureUnseen",
        Strings.ListAnd([.. parts.Select(part => Strings.Format($"StructureUnseen_{part.Kind}", part.Name))]));

    public static string Refusal(ChangeRefusal refusal) => refusal switch
    {
        ChangeRefusal.KeyColumn => Strings.Get("DesignRefusalKeyColumn"),
        ChangeRefusal.GeneratedColumn => Strings.Get("DesignRefusalGeneratedColumn"),
        ChangeRefusal.IdentityColumn => Strings.Get("DesignRefusalIdentityColumn"),
        ChangeRefusal.NotAnInteger => Strings.Get("DesignRefusalNotAnInteger"),
        ChangeRefusal.AlwaysNumbered => Strings.Get("DesignRefusalAlwaysNumbered"),
        ChangeRefusal.AttributeNotModeled attribute => Strings.Format("DesignRefusalUnmodeledAttribute", attribute.Attribute),
        ChangeRefusal.ColumnInUse inUse => Strings.Format("DesignRefusalColumnInUse", Strings.ListAnd(inUse.Users)),
        ChangeRefusal.ReferencedByForeignKeys keys =>
            Strings.Format("DesignRefusalReferenced", Strings.ListAnd(keys.Keys)),
        ChangeRefusal.UnreadableDefinition => Strings.Get("DesignRefusalUnreadableDefinition"),
        ChangeRefusal.UnseenDefault => Strings.Get("DesignRefusalUnseenDefault"),
        ChangeRefusal.AttributeConflicts attribute =>
            Strings.Format("DesignRefusalConflictingAttribute", attribute.Attribute),
        ChangeRefusal.NamesRenamedColumn renamed => Strings.Format("DesignRefusalNamesRenamedColumn", renamed.Column),
        ChangeRefusal.InsertedByPosition triggers =>
            Strings.Format("DesignRefusalInsertedByPosition", Strings.ListAnd(triggers.Triggers)),
        ChangeRefusal.ColumnsConverted => Strings.Get("DesignRefusalColumnsConverted"),
        _ => Strings.Get("DesignRefusalEngine"),
    };

    public static string TypeProblem(SyntaxProblem problem) => problem switch
    {
        SyntaxProblem.Empty => Strings.Get("DesignTypeEmpty"),
        SyntaxProblem.TooLong tooLong => Strings.Format("DesignTypeTooLong", tooLong.Max),
        SyntaxProblem.Comment => Strings.Get("DesignTypeComment"),
        SyntaxProblem.SessionDependentBackslash => Strings.Get("DesignBackslash"),
        _ => Strings.Get("DesignTypeInvalid"),
    };

    public static string DefaultProblem(SyntaxProblem problem) => problem switch
    {
        SyntaxProblem.Empty => Strings.Get("DesignDefaultEmpty"),
        SyntaxProblem.TooLong tooLong => Strings.Format("DesignDefaultTooLong", tooLong.Max),
        SyntaxProblem.Comment => Strings.Get("DesignDefaultComment"),
        SyntaxProblem.SessionDependentBackslash => Strings.Get("DesignBackslash"),
        _ => Strings.Get("DesignDefaultInvalid"),
    };

    public static string ExpressionProblem(SyntaxProblem problem) => problem switch
    {
        SyntaxProblem.Empty => Strings.Get("DesignExpressionEmpty"),
        SyntaxProblem.TooLong tooLong => Strings.Format("DesignExpressionTooLong", tooLong.Max),
        SyntaxProblem.Comment => Strings.Get("DesignExpressionComment"),
        SyntaxProblem.SessionDependentBackslash => Strings.Get("DesignBackslash"),
        _ => Strings.Get("DesignExpressionInvalid"),
    };

    // Each draft problem by its code; a code this build has no words for falls back to a general sentence.
    public static string Blocker(SaveBlocker blocker) => blocker switch
    {
        SaveBlocker.Draft draft => Draft(draft),
        SaveBlocker.UnparsedDefault unparsed => Strings.Format("DesignBlockedDefault", unparsed.Column),
        SaveBlocker.InvalidNextAutoIncrement next => Strings.Format("DesignNextAutoIncrementRange", next.Maximum),
        SaveBlocker.Unsupported unsupported => Strings.Format("DesignBlockedUnsupported", Operation(unsupported.Operation)),
        SaveBlocker.Refused refused => Strings.Format(
            "DesignBlockedRefused", refused.Column, Operation(refused.Operation), Refusal(refused.Reason)),
        SaveBlocker.InvalidType type => Strings.Format("DesignBlockedType", type.Column, TypeProblem(type.Problem)),
        SaveBlocker.InvalidIndexExpression expression =>
            Strings.Format("DesignBlockedIndexExpression", expression.Index, ExpressionProblem(expression.Problem)),
        SaveBlocker.UnwritableDefault unwritable => Strings.Format("DesignBlockedUnwritableDefault", unwritable.Column),
        SaveBlocker.MissingCatalogDeclaration missing => Strings.Format("DesignBlockedNoDeclaration", missing.Column),
        SaveBlocker.UnsupportedReferentialAction action =>
            Strings.Format("DesignBlockedAction", Action(action.Action)),
        SaveBlocker.NoTableSource => Strings.Get("DesignBlockedNoSource"),
        SaveBlocker.UnreplayableDependent dependent => Strings.Format("DesignBlockedDependent", dependent.Dependent),
        _ => Strings.Get("DesignBlockedOther"),
    };

    public static string Destructive(DestructiveChange change) => change switch
    {
        DestructiveChange.DropTable drop => Strings.Format("DesignLosesTable", drop.Table),
        DestructiveChange.RebuildTable rebuild => Rebuild(rebuild),
        DestructiveChange.DropColumn drop => Strings.Format("DesignLosesColumn", drop.Column),
        DestructiveChange.ChangeColumnType type => Strings.Format("DesignLosesType", type.Column, type.From, type.To),
        DestructiveChange.SetNotNull notNull => Strings.Format("DesignLosesNull", notNull.Column),
        DestructiveChange.ConvertCharacterSet => Strings.Get("DesignLosesConvert"),
        DestructiveChange.ChangeColumnCharacterSet set => Strings.Format("DesignLosesColumnSet", set.Column),
        DestructiveChange.DropIndex drop => Strings.Format("DesignLosesIndex", drop.Index),
        DestructiveChange.DropForeignKey drop => Strings.Format("DesignLosesForeignKey", drop.Key),
        _ => string.Empty,
    };

    public static string Action(ReferentialAction action) => Strings.Get(action switch
    {
        ReferentialAction.Restrict => "DesignActionRestrict",
        ReferentialAction.Cascade => "DesignActionCascade",
        ReferentialAction.SetNull => "DesignActionSetNull",
        ReferentialAction.SetDefault => "DesignActionSetDefault",
        _ => "DesignActionNoAction",
    });

    public static string Mark(DesignMark mark) => mark switch
    {
        DesignMark.Added => Strings.Get("DesignMarkAdded"),
        DesignMark.Changed => Strings.Get("DesignMarkChanged"),
        DesignMark.Removed => Strings.Get("DesignMarkRemoved"),
        _ => string.Empty,
    };

    // The core's DdlOperation code, worded as what the engine cannot do; an unknown code stays a general phrase.
    public static string Operation(string code)
    {
        var text = Strings.Get("DesignOperation_" + code);
        return string.IsNullOrEmpty(text) ? Strings.Get("DesignOperation_alter_table") : text;
    }

    private static string Draft(SaveBlocker.Draft draft)
    {
        var subject = draft.Subject ?? string.Empty;
        return draft.Code switch
        {
            "draft.empty_table_name" => Strings.Get("DesignDraftEmptyTableName"),
            "draft.no_columns" => Strings.Get("DesignDraftNoColumns"),
            "draft.empty_column_name" => Strings.Get("DesignDraftEmptyColumnName"),
            "draft.duplicate_column_name" => Strings.Format("DesignDraftDuplicateColumn", subject),
            "draft.empty_column_type" => Strings.Format("DesignDraftEmptyType", subject),
            "draft.nullable_primary_key" => Strings.Format("DesignDraftNullableKey", subject),
            "draft.no_primary_key" => Strings.Get("DesignDraftNoPrimaryKey"),
            "draft.column_in_use" => Strings.Format("DesignDraftColumnInUse", subject, Strings.ListAnd(draft.UsedBy)),
            "draft.empty_index_name" => Strings.Get("DesignDraftEmptyIndexName"),
            "draft.index_without_keys" => Strings.Format("DesignDraftIndexWithoutKeys", subject),
            "draft.empty_foreign_key_name" => Strings.Get("DesignDraftEmptyForeignKeyName"),
            "draft.foreign_key_column_mismatch" => Strings.Format("DesignDraftForeignKeyMismatch", subject),
            "draft.name_too_long" => Strings.Format("DesignDraftNameTooLong", subject),
            "ddl.invalid_auto_increment" => Strings.Get("DesignNextAutoIncrementInvalid"),
            _ => Strings.Get("DesignBlockedOther"),
        };
    }

    private static string Rebuild(DestructiveChange.RebuildTable rebuild)
    {
        var text = Strings.Get("DesignLosesRebuild");
        if (rebuild.Recreated.Count > 0)
        {
            text = Strings.Sentences(text, Strings.Format("DesignLosesRebuildRecreates", Strings.ListAnd(rebuild.Recreated)));
        }

        return rebuild.RenumbersRowids ? Strings.Sentences(text, Strings.Get("DesignLosesRebuildRowids")) : text;
    }
}
