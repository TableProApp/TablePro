use tablepro_core::SafeModeLevel;
use tablepro_process::ToolFamily;
use tablepro_session::{ConnectRequest, RequestTarget, Session};
use tablepro_terminal::{
    CliEngine, CliFlavour, CliGate, CliRoute, CliSource, CliTarget, check_cli, cli_gate, target_from_request,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClientOffer {
    pub engine: CliEngine,
    // In the order an open tries them; the first is the one Open in names.
    pub clients: Vec<&'static str>,
    pub family: ToolFamily,
    pub route: CliRoute,
    pub gate: CliGate,
}

// None for a closed session or an engine with no client the plan takes; reads no secret, so it runs on the GTK thread.
pub(crate) fn offer(session: &Session) -> Option<ClientOffer> {
    if session.is_shut_down() {
        return None;
    }
    let engine = client_engine(
        &session.metadata().driver_id,
        session.server_info().map(|info| info.product),
    )?;
    let (mut target, _) = client_target(&session.current_request())?;
    target.engine = engine;
    let (clients, family) = client_names(&target);
    if clients.is_empty() {
        return None;
    }
    Some(ClientOffer {
        engine,
        clients,
        family,
        route: session_route(session.ssh_config().is_some()),
        gate: gate_of(session.safe_mode()),
    })
}

// The client an Open in item names: none where Safe Mode refuses one or the route is not direct.
pub(crate) fn openable_client(session: &Session) -> Option<&'static str> {
    offer(session)
        .filter(|offer| offer.gate != CliGate::Refuse && offer.route == CliRoute::Direct)
        .and_then(|offer| offer.clients.first().copied())
}

pub(crate) fn gate_of(level: SafeModeLevel) -> CliGate {
    cli_gate(level)
}

// MySQL's driver serves MariaDB too, and only the server's own name tells them apart.
pub(crate) fn client_engine(driver_id: &str, server_product: Option<String>) -> Option<CliEngine> {
    match CliEngine::from_driver_id(driver_id)? {
        CliEngine::MySql if server_product.is_some_and(|product| product.eq_ignore_ascii_case("MariaDB")) => {
            Some(CliEngine::MariaDb)
        }
        engine => Some(engine),
    }
}

// Only a client whose plan takes the session's target: a refusing one listed at all could be found first.
pub(crate) fn client_names(target: &CliTarget) -> (Vec<&'static str>, ToolFamily) {
    let (clients, family): (&[(&'static str, CliFlavour)], _) = match target.engine {
        CliEngine::Postgres => (&[("psql", CliFlavour::Unidentified)], ToolFamily::Postgres),
        CliEngine::MySql => (
            &[("mysql", CliFlavour::MySql), ("mariadb", CliFlavour::MariaDb)],
            ToolFamily::MySql,
        ),
        CliEngine::MariaDb => (
            &[("mariadb", CliFlavour::MariaDb), ("mysql", CliFlavour::MySql)],
            ToolFamily::MySql,
        ),
        CliEngine::Sqlite => (&[("sqlite3", CliFlavour::Unidentified)], ToolFamily::Sqlite),
        CliEngine::Redis => (&[("redis-cli", CliFlavour::Unidentified)], ToolFamily::Other),
    };
    let names = clients
        .iter()
        .filter(|(_, flavour)| check_cli(target, *flavour).is_ok())
        .map(|(name, _)| *name)
        .collect();
    (names, family)
}

pub(crate) fn flavour_of(name: &str) -> CliFlavour {
    match name {
        "mysql" => CliFlavour::MySql,
        "mariadb" => CliFlavour::MariaDb,
        _ => CliFlavour::Unidentified,
    }
}

pub(crate) fn session_route(ssh: bool) -> CliRoute {
    match ssh {
        true => CliRoute::SshTunnel,
        false => CliRoute::Direct,
    }
}

pub(crate) fn client_target(request: &ConnectRequest) -> Option<(CliTarget, CliRoute)> {
    let source = match &request.target {
        RequestTarget::Network {
            endpoint,
            ssh,
            credentials,
            database,
            tls,
            options,
        } => CliSource::Network {
            endpoint,
            ssh_tunnel: ssh.is_some(),
            credentials,
            database: database.as_deref(),
            tls,
            channel_binding: options.channel_binding,
        },
        RequestTarget::File(file) => CliSource::File(file),
    };
    target_from_request(&request.metadata.driver_id, source)
}

#[cfg(test)]
mod tests {
    use tablepro_core::TlsMode;
    use tablepro_terminal::CliTls;

    use super::*;

    fn target(engine: CliEngine, mode: TlsMode) -> CliTarget {
        CliTarget {
            engine,
            host: "db.example.com".to_owned(),
            port: 5432,
            database: "app".to_owned(),
            user: "me".to_owned(),
            tls: CliTls {
                mode,
                ..CliTls::disabled()
            },
            redis_database: None,
            relay_port: None,
        }
    }

    #[test]
    fn a_mysql_server_that_names_itself_mariadb_takes_mariadb_first() {
        assert_eq!(
            client_engine("mysql", Some("MariaDB".to_owned())),
            Some(CliEngine::MariaDb)
        );
        assert_eq!(client_engine("mysql", Some("MySQL".to_owned())), Some(CliEngine::MySql));
        assert_eq!(client_engine("mysql", None), Some(CliEngine::MySql));
        assert_eq!(client_engine("mongodb", None), None);

        let (names, family) = client_names(&target(CliEngine::MariaDb, TlsMode::Disable));

        assert_eq!(names, ["mariadb", "mysql"]);
        assert_eq!(family, ToolFamily::MySql);
    }

    #[test]
    fn client_names_drop_a_client_the_target_refuses() {
        let (redis, _) = client_names(&target(CliEngine::Redis, TlsMode::VerifyFull));
        let (psql, _) = client_names(&target(CliEngine::Postgres, TlsMode::Disable));

        assert!(redis.is_empty(), "redis-cli cannot keep Verify Full");
        assert_eq!(psql, ["psql"]);
    }

    #[test]
    fn an_ssh_tunnel_is_its_own_route() {
        assert_eq!(session_route(true), CliRoute::SshTunnel);
        assert_eq!(session_route(false), CliRoute::Direct);
    }

    #[test]
    fn a_name_carries_its_flavour() {
        assert_eq!(flavour_of("mysql"), CliFlavour::MySql);
        assert_eq!(flavour_of("mariadb"), CliFlavour::MariaDb);
        assert_eq!(flavour_of("psql"), CliFlavour::Unidentified);
    }
}
