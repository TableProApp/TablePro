use std::path::PathBuf;

use tablepro_terminal::{
    CellPoint, CliClient, CliEngine, CliField, CliFlavour, CliGate, CliHost, CliMongo, CliMongoOption, CliOracle,
    CliOracleEncryption, CliOracleRole, CliRoute, CliScript, CliTarget, CliTls, KeyAction, MouseAction, MouseButton,
    OptionAsAlt, Rgb, ScrollTarget, SearchMatch, SearchState, SessionEvent, SurfaceSize, TermSize, TextRange, Theme,
};

use super::super::{
    TerminalCellPoint, TerminalCliClient, TerminalCliEngine, TerminalCliField, TerminalCliFlavour, TerminalCliGate,
    TerminalCliMongo, TerminalCliOracle, TerminalCliOracleEncryption, TerminalCliOracleRole, TerminalCliRoute,
    TerminalCliScript, TerminalCliTarget, TerminalCliTls, TerminalColor, TerminalEvent, TerminalKeyAction,
    TerminalMouseAction, TerminalMouseButton, TerminalOptionAsAlt, TerminalScroll, TerminalSearchMatch,
    TerminalSearchState, TerminalSize, TerminalSurface, TerminalTextRange, TerminalTheme,
};
use super::view::PALETTE_LEN;
use crate::error::CoreError;

pub(super) fn theme(colors: &TerminalTheme) -> Result<Theme, CoreError> {
    if colors.palette.len() > PALETTE_LEN {
        return Err(CoreError::failed(
            "terminal.invalid_theme",
            format!("a palette holds {PALETTE_LEN} colors, not {}", colors.palette.len()),
        ));
    }
    let mut theme = Theme {
        foreground: colors.foreground.into(),
        background: colors.background.into(),
        cursor: colors.cursor.map(Rgb::from),
        ..Theme::default()
    };
    for (slot, color) in theme.palette.iter_mut().zip(&colors.palette) {
        *slot = (*color).into();
    }
    Ok(theme)
}

pub(super) fn given_path(path: Option<String>) -> Option<PathBuf> {
    path.filter(|path| !path.is_empty()).map(PathBuf::from)
}

impl From<SessionEvent> for TerminalEvent {
    fn from(event: SessionEvent) -> Self {
        match event {
            SessionEvent::Redraw => Self::Redraw,
            SessionEvent::TitleChanged { title } => Self::TitleChanged { title },
            SessionEvent::WorkingDirectory { uri } => Self::WorkingDirectory { uri },
            SessionEvent::Bell => Self::Bell,
            SessionEvent::ClipboardWrite { text, primary } => Self::ClipboardWrite { text, primary },
            SessionEvent::Notification { title, body } => Self::Notification { title, body },
            SessionEvent::Exited { code, signal } => Self::Exited {
                exit_code: code,
                exit_signal: signal,
            },
        }
    }
}

impl From<TerminalSize> for TermSize {
    fn from(size: TerminalSize) -> Self {
        Self {
            cols: size.cols,
            rows: size.rows,
            cell_width_px: size.cell_width_px,
            cell_height_px: size.cell_height_px,
        }
    }
}

impl From<TerminalColor> for Rgb {
    fn from(color: TerminalColor) -> Self {
        Self::new(color.red, color.green, color.blue)
    }
}

impl From<TerminalOptionAsAlt> for OptionAsAlt {
    fn from(option: TerminalOptionAsAlt) -> Self {
        match option {
            TerminalOptionAsAlt::Off => Self::None,
            TerminalOptionAsAlt::Left => Self::Left,
            TerminalOptionAsAlt::Right => Self::Right,
            TerminalOptionAsAlt::Both => Self::Both,
        }
    }
}

impl From<TerminalKeyAction> for KeyAction {
    fn from(action: TerminalKeyAction) -> Self {
        match action {
            TerminalKeyAction::Press => Self::Press,
            TerminalKeyAction::Repeat => Self::Repeat,
            TerminalKeyAction::Release => Self::Release,
        }
    }
}

impl From<TerminalMouseAction> for MouseAction {
    fn from(action: TerminalMouseAction) -> Self {
        match action {
            TerminalMouseAction::Press => Self::Press,
            TerminalMouseAction::Release => Self::Release,
            TerminalMouseAction::Motion => Self::Motion,
        }
    }
}

impl From<TerminalMouseButton> for MouseButton {
    fn from(button: TerminalMouseButton) -> Self {
        match button {
            TerminalMouseButton::Left => Self::Left,
            TerminalMouseButton::Right => Self::Right,
            TerminalMouseButton::Middle => Self::Middle,
            TerminalMouseButton::Four => Self::Four,
            TerminalMouseButton::Five => Self::Five,
            TerminalMouseButton::Six => Self::Six,
            TerminalMouseButton::Seven => Self::Seven,
            TerminalMouseButton::Eight => Self::Eight,
            TerminalMouseButton::Nine => Self::Nine,
            TerminalMouseButton::Ten => Self::Ten,
            TerminalMouseButton::Eleven => Self::Eleven,
        }
    }
}

impl From<TerminalSurface> for SurfaceSize {
    fn from(surface: TerminalSurface) -> Self {
        Self {
            width_px: surface.width_px,
            height_px: surface.height_px,
            cell_width_px: surface.cell_width_px,
            cell_height_px: surface.cell_height_px,
            padding_top_px: surface.padding_top_px,
            padding_bottom_px: surface.padding_bottom_px,
            padding_left_px: surface.padding_left_px,
            padding_right_px: surface.padding_right_px,
        }
    }
}

impl From<TerminalScroll> for ScrollTarget {
    fn from(target: TerminalScroll) -> Self {
        match target {
            TerminalScroll::Top => Self::Top,
            TerminalScroll::Bottom => Self::Bottom,
            TerminalScroll::Delta { rows } => Self::Delta(rows),
            TerminalScroll::Row { index } => Self::Row(index),
            TerminalScroll::Prompt { count } => Self::Prompt(count),
        }
    }
}

impl From<TerminalCellPoint> for CellPoint {
    fn from(point: TerminalCellPoint) -> Self {
        Self { x: point.x, y: point.y }
    }
}

impl From<CellPoint> for TerminalCellPoint {
    fn from(point: CellPoint) -> Self {
        Self { x: point.x, y: point.y }
    }
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

impl From<SearchState> for TerminalSearchState {
    fn from(state: SearchState) -> Self {
        Self {
            total: count(state.total),
            selected: state.selected.map(count),
            pending: false,
        }
    }
}

impl From<SearchMatch> for TerminalSearchMatch {
    fn from(found: SearchMatch) -> Self {
        Self {
            index: count(found.index),
            total: count(found.total),
            start: found.start.map(TerminalCellPoint::from),
            end: found.end.map(TerminalCellPoint::from),
        }
    }
}

impl From<TerminalTextRange> for TextRange {
    fn from(range: TerminalTextRange) -> Self {
        match range {
            TerminalTextRange::Viewport => Self::Viewport,
            TerminalTextRange::Scrollback => Self::Scrollback,
            TerminalTextRange::Selection => Self::Selection,
        }
    }
}

impl From<TerminalCliTarget> for CliTarget {
    fn from(target: TerminalCliTarget) -> Self {
        Self {
            engine: target.engine.into(),
            host: target.host,
            port: target.port,
            database: target.database,
            user: target.user,
            tls: target.tls.into(),
            redis_database: target.redis_database,
            relay_port: target.relay_port,
            mongo: target.mongo.map(Into::into).unwrap_or_default(),
            oracle: target.oracle.map(Into::into).unwrap_or_default(),
        }
    }
}

impl From<TerminalCliScript> for CliScript {
    fn from(script: TerminalCliScript) -> Self {
        Self {
            sql: script.sql,
            database: script.database,
            schema: script.schema,
        }
    }
}

impl From<TerminalCliMongo> for CliMongo {
    fn from(mongo: TerminalCliMongo) -> Self {
        let named = |name: Option<String>| name.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty());
        Self {
            auth_database: named(mongo.auth_database),
            seed_list: mongo.seed_list,
            replica_set: named(mongo.replica_set),
            more_hosts: mongo
                .more_hosts
                .into_iter()
                .map(|member| CliHost {
                    host: member.host,
                    port: member.port,
                })
                .collect(),
            options: mongo
                .options
                .into_iter()
                .map(|option| CliMongoOption {
                    name: option.name,
                    value: option.value,
                })
                .collect(),
        }
    }
}

impl From<TerminalCliOracle> for CliOracle {
    fn from(oracle: TerminalCliOracle) -> Self {
        Self {
            sid: oracle.sid,
            role: match oracle.role {
                TerminalCliOracleRole::Normal => CliOracleRole::Normal,
                TerminalCliOracleRole::SysDba => CliOracleRole::SysDba,
                TerminalCliOracleRole::SysOper => CliOracleRole::SysOper,
            },
            encryption: match oracle.encryption {
                TerminalCliOracleEncryption::Rejected => CliOracleEncryption::Rejected,
                TerminalCliOracleEncryption::Accepted => CliOracleEncryption::Accepted,
                TerminalCliOracleEncryption::Requested => CliOracleEncryption::Requested,
                TerminalCliOracleEncryption::Required => CliOracleEncryption::Required,
            },
        }
    }
}

impl From<TerminalCliTls> for CliTls {
    fn from(tls: TerminalCliTls) -> Self {
        Self {
            mode: tls.mode.into(),
            ca_file: given_path(tls.ca_file),
            client_cert: given_path(tls.client_cert),
            client_key: given_path(tls.client_key),
            server_name: tls.server_name.filter(|name| !name.is_empty()),
            // The macOS app's sessions are its own, and its target has no field for either.
            channel_binding: false,
            certificate_login: false,
        }
    }
}

impl From<TerminalCliEngine> for CliEngine {
    fn from(engine: TerminalCliEngine) -> Self {
        match engine {
            TerminalCliEngine::Postgres => Self::Postgres,
            TerminalCliEngine::MySql => Self::MySql,
            TerminalCliEngine::MariaDb => Self::MariaDb,
            TerminalCliEngine::Sqlite => Self::Sqlite,
            TerminalCliEngine::Redis => Self::Redis,
            TerminalCliEngine::MongoDb => Self::MongoDb,
            TerminalCliEngine::ClickHouse => Self::ClickHouse,
            TerminalCliEngine::SqlServer => Self::SqlServer,
            TerminalCliEngine::Oracle => Self::Oracle,
        }
    }
}

impl From<TerminalCliRoute> for CliRoute {
    fn from(route: TerminalCliRoute) -> Self {
        match route {
            TerminalCliRoute::Direct => Self::Direct,
            TerminalCliRoute::SshTunnel => Self::SshTunnel,
            TerminalCliRoute::Socks => Self::Socks,
            TerminalCliRoute::CloudSql => Self::CloudSql,
            TerminalCliRoute::Cloudflare => Self::Cloudflare,
            TerminalCliRoute::TunnelCommand => Self::TunnelCommand,
            TerminalCliRoute::RemoteFile => Self::RemoteFile,
        }
    }
}

impl From<CliEngine> for TerminalCliEngine {
    fn from(engine: CliEngine) -> Self {
        match engine {
            CliEngine::Postgres => Self::Postgres,
            CliEngine::MySql => Self::MySql,
            CliEngine::MariaDb => Self::MariaDb,
            CliEngine::Sqlite => Self::Sqlite,
            CliEngine::Redis => Self::Redis,
            CliEngine::MongoDb => Self::MongoDb,
            CliEngine::ClickHouse => Self::ClickHouse,
            CliEngine::SqlServer => Self::SqlServer,
            CliEngine::Oracle => Self::Oracle,
        }
    }
}

impl From<CliRoute> for TerminalCliRoute {
    fn from(route: CliRoute) -> Self {
        match route {
            CliRoute::Direct => Self::Direct,
            CliRoute::SshTunnel => Self::SshTunnel,
            CliRoute::Socks => Self::Socks,
            CliRoute::CloudSql => Self::CloudSql,
            CliRoute::Cloudflare => Self::Cloudflare,
            CliRoute::TunnelCommand => Self::TunnelCommand,
            CliRoute::RemoteFile => Self::RemoteFile,
        }
    }
}

impl From<CliGate> for TerminalCliGate {
    fn from(gate: CliGate) -> Self {
        match gate {
            CliGate::Run => Self::Run,
            CliGate::Confirm { asks_for_proof } => Self::Confirm { asks_for_proof },
            CliGate::Refuse => Self::Refuse,
        }
    }
}

impl From<TerminalCliFlavour> for CliFlavour {
    fn from(flavour: TerminalCliFlavour) -> Self {
        match flavour {
            TerminalCliFlavour::MySql => Self::MySql,
            TerminalCliFlavour::MariaDb => Self::MariaDb,
            TerminalCliFlavour::GoSqlcmd => Self::GoSqlcmd,
            TerminalCliFlavour::OdbcSqlcmd => Self::OdbcSqlcmd,
            TerminalCliFlavour::Unidentified => Self::Unidentified,
        }
    }
}

impl From<CliFlavour> for TerminalCliFlavour {
    fn from(flavour: CliFlavour) -> Self {
        match flavour {
            CliFlavour::MySql => Self::MySql,
            CliFlavour::MariaDb => Self::MariaDb,
            CliFlavour::GoSqlcmd => Self::GoSqlcmd,
            CliFlavour::OdbcSqlcmd => Self::OdbcSqlcmd,
            CliFlavour::Unidentified => Self::Unidentified,
        }
    }
}

impl From<CliField> for TerminalCliField {
    fn from(field: CliField) -> Self {
        match field {
            CliField::Host => Self::Host,
            CliField::User => Self::User,
            CliField::Database => Self::Database,
            CliField::Password => Self::Password,
            CliField::ServerName => Self::ServerName,
            CliField::CaFile => Self::CaFile,
            CliField::ClientCert => Self::ClientCert,
            CliField::ClientKey => Self::ClientKey,
            CliField::RootsFile => Self::RootsFile,
            CliField::CredentialDir => Self::CredentialDir,
        }
    }
}

impl From<CliClient> for TerminalCliClient {
    fn from(client: CliClient) -> Self {
        match client {
            CliClient::Psql => Self::Psql,
            CliClient::MySql => Self::MySql,
            CliClient::MariaDb => Self::MariaDb,
            CliClient::MySqlUnidentified => Self::MySqlUnidentified,
            CliClient::RedisCli => Self::RedisCli,
            CliClient::Sqlite3 => Self::Sqlite3,
            CliClient::Mongosh => Self::Mongosh,
            CliClient::ClickHouseClient => Self::ClickHouseClient,
            CliClient::Sqlcmd => Self::Sqlcmd,
            CliClient::SqlcmdUnidentified => Self::SqlcmdUnidentified,
            CliClient::Sqlplus => Self::Sqlplus,
        }
    }
}
