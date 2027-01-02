// Foreign code is called only from a runtime thread, never under a lock (core/ARCHITECTURE.md, Bindings).

mod account;
mod ai;
#[cfg(target_os = "android")]
mod android;
mod app_link;
mod app_ssh_key;
mod backup;
pub mod batch_sink;
mod cancel_token;
mod catalog;
mod catalog_change;
mod cloud;
pub mod command_line;
mod completion;
mod connection_url;
mod core_handle;
mod core_log;
#[cfg(windows)]
mod credential_manager;
#[cfg(any(windows, test))]
mod credential_parts;
mod definition;
mod designer;
mod diagram;
mod display_as;
mod drivers;
mod dump;
mod editor;
mod editor_drafts;
mod engine;
mod error;
mod export;
mod favourites;
mod field_trust;
mod filter;
mod filter_presets;
mod foreign_import;
mod highlight;
mod history;
mod history_filter;
mod host;
mod host_env;
mod host_key;
mod host_result;
mod host_stores;
mod hosted_server;
mod import;
mod install_scope;
mod key_read;
mod keymap;
mod library;
mod library_contents;
mod library_details;
mod library_writes;
mod login_answers;
mod maintenance;
mod masking;
mod mcp;
mod plan;
mod processes;
#[cfg(any(windows, test))]
mod profile_secrets;
mod prompter;
mod quick_open;
mod reference_lookup;
mod references;
mod results;
mod row_edits;
mod run;
mod runtime;
mod safe_mode_gate;
mod saved_queries;
mod saved_query_database;
mod schema_diff;
mod script;
mod server_settings;
mod session;
mod session_loss;
mod snippet;
mod sql_import;
mod statement_at;
mod structure;
mod sync;
mod syntax;
mod table_folders;
mod terminal;
pub mod terminal_abi;
#[cfg(test)]
mod test_session;
mod ui_model;
pub mod window_abi;

pub use account::{
    AccessTokenInfo, AccountConfig, AccountListener, AccountService, AccountStateTag, AccountStatusInfo, AppClientTag,
    CalendarDay, CreatedShareInfo, DeviceInfo, EntitlementProblemTag, FeatureAccessTag, HostBrowser, HostBrowserError,
    HostWebAuthenticator, LicenseInfo, LicenseStateTag, ManagedPolicyArg, ManagedPolicyValues, MembershipInfo,
    PersonalSyncChoices, ProfileInfo, PurchaseInfo, PurchasePageTag, SecretHitInfo, SecretHitKindTag, ServerInfo,
    ServerLicenseInfo, ShareExpiryTag, ShareInfo, ShareKindTag, ShareLimitsInfo, SharePageInfo, ShareRequestArg,
    ShareTeamInfo, SharedLinkInfo, SignOutCauseTag, SupportAskAnswerTag, SupportAskStateInfo, SupportAskTimingInfo,
    SupportPageTag, SupportReferrerArg, SyncProviderTag, TeamInfo, licensing_guide_url, personal_sync_choices,
    scan_columns_for_secrets, scan_sql_for_secrets, settled_sync_provider, share_token_from_link,
    support_ask_answer_code, support_ask_is_due, support_ask_is_quiet, support_ask_recorded_ask,
    support_ask_recorded_query, support_ask_recorded_use, support_ask_timing, support_page_url,
    support_purchase_signed_out, support_referrer_code,
};
pub use ai::{
    AiActionTag, AiApprover, AiAssistant, AiChatArg, AiConnectionRequest, AiConversationArg, AiConversationStart,
    AiFailureInfo, AiMessageArg, AiModelInfo, AiProviderInfo, AiProviderTag, AiReply, AiReplyEvent, AiReplyListener,
    AiRoleTag, AiSettingsArg, AiStopTag, AiWriteRequest, ai_action_message, ai_address_is_valid, ai_host_of,
    ai_providers,
};
pub use app_link::{AppLinkInfo, parse_app_link};
pub use app_ssh_key::{AppSshKey, app_ssh_key};
pub use cancel_token::CancelToken;
pub use catalog::{ColumnEntry, ObjectEntry, ObjectKindTag, ObjectScopeArg, SchemaEntry, TableName};
pub use catalog_change::{
    CatalogAbilities, CatalogChange, CatalogChangeOutcome, CatalogOperation, CharacterSetInfo, DataCenterReplicas,
    DatabaseChoicesInfo, DatabaseDraftArg, DatabaseFieldsInfo, DroppableObjectTag, ReplicationArg,
};
pub use cloud::{CloudConnectionFields, CloudGroupFields, CloudLibraryPull, CloudLibraryRecords};
pub use completion::{
    CompletionItem, CompletionKindTag, CompletionList, CompletionPage, FormattedSql, MatchedSpan, format_sql,
    format_sql_selection,
};
pub use connection_url::{ParsedConnectionUrl, parse_connection_url};
pub use core_handle::{Core, FileOpenRequest};
pub use core_log::{CoreLogField, CoreLogLevel, CoreLogLine, CoreLogSink, set_core_log_sink};
pub use definition::{EditorRefusalTag, ObjectSource};
pub use designer::{
    CharacterSetRecord, ColumnAbilities, DesignerAbilities, DestructiveChangeTag, DraftColumnInput, ForeignKeyInput,
    IndexInput, IndexKeyInput, ReferentialActionTag, RefusalTag, SaveBlockerTag, SyntaxProblemTag, TableDesigner,
    TableDesignerPlan, TableDraftInput, TableOptionsInput, TableSaveOutcome,
};
pub use diagram::{
    DiagramCard, DiagramCardLayout, DiagramCardMetrics, DiagramCardShape, DiagramColumnInfo, DiagramEdge,
    DiagramKeyRow, DiagramNeighbours, DiagramOpening, DiagramPlace, DiagramPoint, DiagramProgress, DiagramRect,
    DiagramRelationInfo, DiagramRoutedEdge, DiagramRowText, DiagramTableInfo, DiagramTextSize, DiagramZoomLevels,
    ErDiagram, ErDiagramLayout, diagram_file_name, diagram_lay_out_card, diagram_png_scale, diagram_text_metrics,
    diagram_zoom_clamp, diagram_zoom_fit, diagram_zoom_in, diagram_zoom_opening, diagram_zoom_out,
    diagram_zoom_percent, diagram_zoom_range,
};
pub use display_as::{
    DisplayAsEntryRecord, TimestampUnitTag, display_as_detect_timestamp_unit, display_as_embedded_json,
    display_as_unix_timestamp, display_as_uuid_bytes, display_as_uuid_text,
};
pub use drivers::{AuthModeTag, DataModelTag, DriverInfo, EndpointInfo, EngineCategoryTag, ServerNameOverrideTag};
pub use dump::{
    DumpObjectKindTag, DumpOmittedRecord, DumpProgress, DumpReportRecord, DumpScopeArg, DumpSkipReasonTag,
    DumpSkipRecord,
};
pub use editor::{QueryEditor, RunSettings};
pub use editor_drafts::{EditorDraftInfo, EditorDraftStore};
pub use engine::{
    EngineBrowse, EngineCell, EngineCellEdit, EngineColumn, EngineColumnDefinition, EngineColumnKind,
    EngineColumnReorder, EngineConnectBackFailure, EngineDebugArgument, EngineDebugArgumentValue,
    EngineDebugBreakpoint, EngineDebugCommand, EngineDebugEntryPoint, EngineDebugError, EngineDebugFailure,
    EngineDebugFrame, EngineDebugLocation, EngineDebugMechanism, EngineDebugMechanismReason, EngineDebugMember,
    EngineDebugNotice, EngineDebugOption, EngineDebugOptionRule, EngineDebugParameter, EngineDebugParameterMode,
    EngineDebugPlan, EngineDebugPreparation, EngineDebugPreparationReason, EngineDebugRequest, EngineDebugResultValue,
    EngineDebugServerSession, EngineDebugSession, EngineDebugStop, EngineDebugStopOutcome, EngineDebugUnit,
    EngineDebugUnitKind, EngineDebugValue, EngineDebugVariable, EngineDebugVariableKind, EngineDefaultOnNull,
    EngineFilterOp, EngineFilterRule, EngineForwardReply, EngineForwarder, EngineGrant, EngineGrantsOf,
    EngineHeldState, EngineIdentity, EngineIndex, EngineOptions, EngineParameter, EnginePartition, EnginePlan,
    EnginePrincipal, EnginePrincipalChange, EnginePrincipalDatabase, EnginePrincipalPlan, EnginePrincipalRef,
    EnginePrincipalRefusal, EnginePrincipalStatement, EnginePrivilege, EnginePrivilegeCatalog, EnginePrivilegeCategory,
    EnginePrivilegeScope, EngineProgramKind, EngineRelationKind, EngineRoleMembership, EngineRoutineSummary,
    EngineRowChange, EngineRowRefusal, EngineRowStream, EngineRowWrite, EngineSchemaSummary, EngineScript,
    EngineScriptStatement, EngineSession, EngineSort, EngineStreamPart, EngineTableChange, EngineTableColumns,
    EngineTableForeignKeys, EngineTableScript, EngineTableSummary, EngineTriggerScope, EngineTriggerSummary,
    EngineTriggerTarget, EngineTriggerTiming, EngineValue, EngineValueKind, connect_engine,
};
pub use error::{
    CertificateFileInfo, CoreError, ErrorCategoryTag, ErrorInfo, FileIoErrorTag, HostKeyFailure, NetworkAddress,
    RecoveryTag, ServerMessage, TimeoutPhaseTag, TlsFailureTag,
};
pub use export::{
    CsvExportDecimal, CsvExportDelimiter, CsvExportLineBreak, CsvExportOptions, CsvExportQuote, ExportFormatTag,
    ExportProgress,
};
pub use favourites::{DatabaseEnvironmentTag, FavouriteDatabaseInfo, FavouriteStore, FavouriteTableInfo};
pub use filter::{
    CombinatorTag, FilterChoices, FilterColumn, FilterOpTag, FilterRuleArg, FilterValueArg, TableFilterArg,
};
pub use filter_presets::{FilterPresetRecord, FilterPresetStore};
pub use foreign_import::{
    ExistingConnectionInfo, ForeignAppDirsArg, ForeignAppTag, ForeignConnectionChoice, ForeignConnectionRow,
    ForeignImportChoices, ForeignImportOutcome, ForeignImportRequest, ForeignImportReview, ForeignQueryChoice,
    ForeignQueryRow, ForeignSourceInfo, ForeignSslModeTag, PasswordOfferTag, PasswordOutcomeTag, PasswordSourceTag,
    QueryAvailabilityTag, ResolutionTag, RowNoteInfo, SavedQuerySupportTag, ScanDepthTag, SourceAvailabilityTag,
    TlsFileReasonTag,
};
pub use highlight::{
    HighlightColorTag, HighlightRuleRecord, HighlightRuleStore, HighlightTargetTag, highlight_rule_is_valid,
    highlight_rule_new,
};
pub use history::{
    HistoryCursorArg, HistoryEntryInfo, HistoryExportFormat, HistoryFilterArg, HistoryFingerprintArg,
    HistoryOutcomeTag, HistoryPageInfo, HistoryRun, HistoryRunDetails, HistorySourceTag, HistoryStatusTag,
    PastQueryInfo, PlanSnapshotArg, PlanSnapshotQueryArg, PlanSnapshotSummaryInfo, QueryHistoryStore, StatementTypeTag,
};
pub use history_filter::{
    HistoryPaneFilter, HistoryRangeTag, history_pane_filter_default, history_pane_filter_is_default,
    history_pane_search,
};
pub use host::{
    HostConfig, HostSecretError, HostSecretStore, HostSecrets, ProfileKindTag, SecretDeletionTag, SecretItemTag,
    SecretKindTag,
};
pub use host_env::{
    LocatedTool, ShellEnvironmentState, ToolEnvironmentInfo, ToolFamilyKind, ToolLookup, ToolSource, ToolchainVariable,
    locate_tool, locate_tools, refresh_tool_environment, tool_environment,
};
pub use host_stores::{
    FavouriteDatabaseKey, FavouriteDatabaseRecord, FavouriteDigestsRecord, FavouriteRecordWrite,
    FavouriteStoreContents, FavouriteTableRecord, HistoryDetailsRecord, HistoryEntryRecord, HistoryIdentityInfo,
    SavedQueryFolderRecord, SavedQueryRecord, SavedQueryRecordWrite, SavedQueryStoreContents, SavedQueryWriteOutcome,
    TableFolderRecordWrite, TableFolderStoreContents, TableKeyRecord, TablePlacementRecord,
};
pub use import::{
    CsvDelimiterTag, CsvImport, CsvImportCheck, CsvImportOutcome, CsvPreview, CsvReadOptions, CsvRowFault,
    ImportColumnInfo, LineSpan,
};
pub use key_read::{KeyKindTag, KeyReader, KeyTtlTag, KeyWindowInfo};
pub use keymap::{
    KeymapBindingInfo, KeymapConflictInfo, KeymapContextTag, KeymapPlatformTag, KeymapPresetInfo,
    keymap_action_context, keymap_conflicts, keymap_preset, keymap_presets,
};
pub use library::{
    AiPolicyTag, ConnectionLibrary, ConnectionRecord, ConnectionSecrets, ExternalAccessTag, GroupRecord, ImportSummary,
    LibraryIconRecord, LibrarySnapshot, OracleEncryptionTag, OracleLoginRecord, OracleRoleTag, ProjectRecord,
    RemoteFileAccessTag, SafeModeTag, SshAuthTag, SshJumpAuthTag, SshJumpHostRecord, SshOptionsRecord, SshSettings,
    SshTotpAlgorithmTag, SshTotpModeTag, SshTotpRecord, TagRecord, TlsModeTag, TlsSettings, check_jump_hosts,
    jump_hosts_text, parse_jump_hosts,
};
pub use library_contents::{
    LibraryConnectionRecord, LibraryContents, LibraryWriteRecord, library_connection_form,
    library_connection_with_auth_mode, library_icon_for_symbol, library_icon_symbol,
};
pub use library_details::{
    AwsTargetKindTag, CloudSqlAuthTag, CloudSqlProxyRecord, CloudflareAuthTag, CloudflareTunnelRecord,
    ConnectionDetailsRecord, CredentialPasswordRecord, CredentialProfileRecord, CredentialReferenceRecord,
    DeviceSettingsRecord, LocalPasswordSourceRecord, RecordedServerRecord, SocksProxyRecord, SshProfileRecord,
    SshRouteHopRecord, SshRouteRecord, SshRouteTargetRecord, TunnelCommandMethodTag, TunnelCommandRecord,
    VaultAuthRecord, connection_details_with_connect_timeout,
};
pub use library_writes::LibraryWriteReport;
pub use maintenance::{
    MaintenanceOpInfo, MaintenanceOperationTag, MaintenanceOptionInfo, MaintenanceOutcome, MaintenancePlan,
    MaintenanceScopeTag, MaintenanceTargetArg,
};
pub use masking::{
    MaskReason, MaskStyleTag, MaskSuggestionInfo, PersonalDataHitInfo, SensitiveKindTag, ShareColumnChoice,
    ShareColumnMasking, ShareRefusal, ShareSummary,
};
pub use mcp::{
    McpAppHost, McpListener, McpService, McpStatusTag, McpWriteRequest, SeenClientInfo, mcp_address, mcp_default_port,
};
pub use plan::{
    ExplainVariantInfo, PlanFieldChangeInfo, PlanFieldTag, PlanFieldValueTag, PlanNodeChangeInfo,
    PlanNodeChangeKindTag, PlanNodeMetricTag, PlanSummaryMetricTag, PlanUnitTag, PlanVerdictTag, QueryPlanDiffInfo,
    QueryPlanInfo, QueryPlanMissingIndexInfo, QueryPlanNodeInfo, compare_query_plans, parse_query_plan,
};
pub use processes::{
    ProcessActionPlan, ProcessActionTag, ProcessActivityTag, ProcessColumnTag, ProcessOutcome, ServerProcessInfo,
    ServerProcessList,
};
pub use prompter::{HostPrompter, PromptAnswer, PromptFieldInfo, PromptPurposeTag, PromptReasonTag, PromptRequest};
pub use reference_lookup::{ForeignKeyLookupColumnInfo, ForeignKeyLookupResult, ForeignKeyLookupRow};
pub use references::{
    FollowedReference, ForeignKeyTarget, ReferenceRefusal, RowReferenceChoice, RowReferences, TableKeys,
};
#[doc(hidden)]
pub use results::bench;
pub use results::{
    CellBytes, CellTextHead, CellTint, FoundCell, GridCopy, GridCopyFormat, GridDateFormat, GridFind, GridHighlighter,
    ResultColumnInfo, ResultSet, RowTint, ValueKind, grid_cells_format,
};
pub use row_edits::{
    CellEdit, EditColumnInfo, EditLock, EditStart, GridOverlay, OverlayCell, OverlayRow, PasteRead, PasteSource,
    PastedRows, PendingCell, PendingKind, PendingSummary, PlannedStatement, RowSaveOutcome, SaveGate, SavePreview,
    StorageClass, TableEditor, paste_byte_limit,
};
pub use run::{CompiledUnit, QueryRun, RunEvent, RunListener, RunOutcome, TransactionStateTag, TruncationTag};
pub use safe_mode_gate::RunGate;
pub use saved_queries::{
    KeywordCheckTag, SavedQueriesInfo, SavedQueryDraft, SavedQueryFolderInfo, SavedQueryInfo, SavedQueryStore,
};
pub use saved_query_database::{SavedQueryDatabaseStore, StoreFilesInfo};
pub use schema_diff::{
    ColumnAttributeTag, ColumnFacetTag, RefusedTableInfo, SchemaComparisonResult, SchemaDiffNoteTag,
    SchemaDiffOptionsArg, SyncActionTag, SyncRefusalTag, SyncStepInfo, TableChangeTag, TableDiffStatusTag,
    TableDiffSummary, UnreadableSideTag,
};
pub use script::{
    BatchErrorPolicyTag, OpenConstructTag, PlannedScriptBatch, ScriptBatch, ScriptEntryInfo, ScriptPlanInfo, ScriptRun,
    ScriptRunEvent, ScriptRunSummary, ScriptWarning, VerdictTag,
};
pub use server_settings::{ServerSettingInfo, ServerSettingMeasureTag, ServerSettingText, ServerSettingsSupport};
pub use session::{
    ColumnSort, ConnectionWarningTag, DatabaseLayoutTag, DatabaseSession, FailureCauseTag, PageResume, RowEstimate,
    ServerIdentity, ServerKind, SessionHealthTag, TableInfoRecord, TablePageRead,
};
pub use session_loss::{SessionLoss, SessionStateTag};
pub use snippet::{SnippetFieldInfo, SnippetRange, SnippetText, read_snippet};
pub use sql_import::{
    SqlImportEndTag, SqlImportErrorPolicyTag, SqlImportFailureRecord, SqlImportFaultTag, SqlImportOptionsArg,
    SqlImportProgress, SqlImportReportRecord, SqlTransferInfo, TransactionOutcomeTag,
};
pub use statement_at::StatementSpan;
pub use structure::{
    StructureColumn, StructureForeignKey, StructureIndex, StructureUnseenPart, TableStructure, UnseenPartTag,
};
pub use sync::{
    AccountDeviceInfo, ApprovalRequestInfo, ApprovalSessionInfo, CloudKitAccount, CloudKitChanges, CloudKitDeletion,
    CloudKitFailure, CloudKitFetched, CloudKitField, CloudKitOutcome, CloudKitRecord, CloudKitTransport, CloudKitValue,
    ConflictChoiceTag, CredentialToRotateInfo, DeviceItemClassTag, DeviceItemTag, FieldApprovalInfo, FingerprintInfo,
    FinishOutcomeTag, GenesisOutcomeTag, HeldReasonTag, HeldRecordInfo, HeldRestartInfo, HostDeviceStore,
    HostLegacyMirror, HostSettings, HostSyncedSecrets, KeyChangeInfo, KeyNoticeInfo, KeyNoticeKindTag, KeyStateInfo,
    KeyVersionStateTag, LegacyMetadataArg, LegacyRecordArg, LegacyStandingArg, LegacyStandingTag, LegacyTombstoneArg,
    LockCauseTag, MemberKeyStatusTag, MemberKeysInfo, MoveBackPlanInfo, MovePlanInfo, NewIdentityChoiceTag,
    NewIdentityPlanInfo, NextVersionWaitInfo, PassReasonTag, PendingResetInfo, QrModulesInfo, RecordApprovalInfo,
    RecoveryKeyDraftInfo, RemovalReviewInfo, ResetActivatedInfo, ResetKindTag, ResetStateTag, ReviewedDeviceInfo,
    ReviewedMemberInfo, RotationDraftInfo, ScopeStatusInfo, SessionEndTag, SessionPhaseTag, SessionRoleTag,
    SettingsCategoryArg, ShownAsInfo, SignOutOutcomeTag, StopCauseTag, StoppedDeviceInfo, SyncCategoriesArg,
    SyncConfig, SyncFailureInfo, SyncListener, SyncPhaseTag, SyncPlatformTag, SyncRecordRef, SyncService,
    SyncStatusInfo, SyncedSecretParentTag, SyncedSecretRef, TeamConflictInfo, TeamKeysInfo, TeamNameInfo, TeamRoleTag,
    TeamWaitingInfo, device_item_class, fingerprint_qr_modules,
};
pub use sync::{
    LiveEditInfo, LivePersonInfo, LivePhaseInfo, LiveQueryListener, LiveRangeInfo, LiveSelectionInfo, LiveStateInfo,
    LiveStepInfo, LiveTakenInfo, LiveTextBlockInfo, LiveUndoStepTag, UnsentLiveTextInfo, VaultLiveQuery,
};
pub use sync::{
    LocalUseInfo, TeamCopyServerInfo, TeamDeclinedArg, TeamFolderArg, TeamImportedEditArg, TeamLibraryImportArg,
    TeamLibraryItemInfo, TeamLibraryItemRef, TeamLibraryKindTag, TeamLibraryOwnerArg, TeamLibraryTeamInfo,
    TeamPublishInfo, TeamQueryArg, TeamScopeStatusInfo, UnsentTeamEditInfo, UnsentTeamEditTag,
};
pub use sync::{
    QueryCopyInfo, QueryMoveInfo, QueryMoveKeepTag, QueryMoveSeenArg, QueryMoveStateTag, QueryMoveStatusInfo,
    QueryPlaceTag, RefusedQueryMoveInfo, TeamFolderEditArg, TeamQueryEditArg,
};
pub use sync::{
    TeamAccessTag, TeamConnectionShownInfo, TeamConversionInfo, TeamConversionPhaseTag, TeamEncryptionBlockerTag,
    TeamEncryptionReadinessInfo, TeamEncryptionTag, TeamItemDecisionArg, TeamMemberShownInfo, TeamNamedItemInfo,
    TeamPersonAtRiskInfo, TeamRestartPreviewInfo, TeamRiskDeviceInfo, TeamRiskReasonTag, TeamUndecidedItemInfo,
    TeamUndecidedReasonTag,
};
pub use syntax::SqlGrammarTag;
pub use table_folders::{TableFolderItemRecord, TableFolderRecord, TableFolderStore, TableRefRecord};
pub use terminal::{
    TerminalAppShell, TerminalAppShellDevice, TerminalAppShellOpen, TerminalCellPoint, TerminalCliClient,
    TerminalCliEngine, TerminalCliField, TerminalCliFlavour, TerminalCliGate, TerminalCliOffer, TerminalCliOpen,
    TerminalCliRoute, TerminalCliTarget, TerminalCliTls, TerminalColor, TerminalCommand, TerminalEnvVar, TerminalEvent,
    TerminalFailureInfo, TerminalKeyAction, TerminalKeyEvent, TerminalListener, TerminalMouseAction,
    TerminalMouseButton, TerminalMouseEvent, TerminalOptionAsAlt, TerminalRequest, TerminalScroll, TerminalSearchMatch,
    TerminalSearchState, TerminalSession, TerminalSize, TerminalSshShellOffer, TerminalSshShellOpen, TerminalSurface,
    TerminalTextRange, TerminalTheme, TerminalWin32Key, open_terminal, terminal_cli_flavour, terminal_cli_gate,
    terminal_cli_route, terminal_sweep_credentials,
};
pub use ui_model::{
    ChangeSummaryInfo, DurationDisplayInfo, PaneReadArg, PaneStateInfo, PaneUnavailableTag, RunEndTag,
    RunOutcomeSummaryInfo, SafeModeAxes, SafeModeTileTag, TableAutoRefreshDecisionInfo, TableAutoRefreshGateArg,
    TableAutoRefreshIntervalTag, TableAutoRefreshPauseTag, TransferItemStateArg, TransferOutcomeInfo,
    TransferOverallTag, duration_display, evaluate_table_auto_refresh, hex_dump, resolve_pane_state, safe_mode_axes,
    safe_mode_for_tile, table_auto_refresh_interval_from_seconds, table_auto_refresh_interval_is_on,
    table_auto_refresh_interval_seconds, table_auto_refresh_intervals, table_auto_refresh_pause_has_note,
    transfer_outcome,
};

use secrecy::{ExposeSecret, SecretString};

uniffi::setup_scaffolding!();

// The app sees a String; here a lifted secret is wiped on drop. core/ARCHITECTURE.md, Bindings, lists what is not.
uniffi::custom_type!(SecretString, String, {
    remote,
    lower: |secret| secret.expose_secret().to_owned(),
    try_lift: |text| Ok(SecretString::from(text)),
});
