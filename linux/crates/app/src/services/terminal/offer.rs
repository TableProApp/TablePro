use tablepro_core::SafeModeLevel;
use tablepro_process::ToolFamily;
use tablepro_session::{ConnectRequest, RequestTarget, Session};
use tablepro_terminal::{
    CliEngine, CliFlavour, CliGate, CliRoute, CliSource, CliTarget, cli_gate, flavour_named, offered_clients,
    target_from_request,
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
    let route = session_route(session.ssh_config().is_some());
    let (mut target, _) = client_target(session, &session.current_request())?;
    target.engine = engine;
    mark_relayed(&mut target, route);
    let (clients, family) = client_names(&target);
    if clients.is_empty() {
        return None;
    }
    Some(ClientOffer {
        engine,
        clients,
        family,
        route,
        gate: gate_of(session.safe_mode()),
    })
}

// None where Safe Mode refuses a client or it could not reach the tunnel.
fn openable(session: &Session) -> Option<ClientOffer> {
    offer(session).filter(|offer| offer.gate != CliGate::Refuse && relay_reachable(offer.route))
}

// The client an Open in item names.
pub(crate) fn openable_client(session: &Session) -> Option<&'static str> {
    openable(session).and_then(|offer| offer.clients.first().copied())
}

// Whether the session's client runs a file, which redis-cli does not.
pub(crate) fn runs_files(session: &Session) -> bool {
    openable(session).is_some_and(|offer| offer.engine.runs_files())
}

// Through an SSH tunnel a client dials a relay of its own on 127.0.0.1 (core ADR 0142).
pub(crate) fn relayed(route: CliRoute) -> bool {
    route != CliRoute::Direct
}

// A Flatpak's client runs on the host, which reaches the sandbox's 127.0.0.1 only when the sandbox shares the network.
pub(crate) fn relay_reachable(route: CliRoute) -> bool {
    !relayed(route) || tablepro_process::flatpak::shares_network()
}

// The checks read only whether a relay is there; its port exists once an open starts one.
const RELAY_NOT_OPEN: u16 = 0;

pub(crate) fn mark_relayed(target: &mut CliTarget, route: CliRoute) {
    if relayed(route) {
        target.relay_port = Some(RELAY_NOT_OPEN);
    }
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
    (offered_clients(target), target.engine.tool_family())
}

pub(crate) fn flavour_of(name: &str) -> CliFlavour {
    flavour_named(name)
}

pub(crate) fn session_route(ssh: bool) -> CliRoute {
    match ssh {
        true => CliRoute::SshTunnel,
        false => CliRoute::Direct,
    }
}

// The database the session's connection opened stands in for one the request leaves out.
pub(crate) fn client_target(session: &Session, request: &ConnectRequest) -> Option<(CliTarget, CliRoute)> {
    let default_database = session.default_database();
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
            default_database: default_database.as_deref(),
            tls,
            options,
        },
        RequestTarget::File(file) => CliSource::File(file),
    };
    target_from_request(&request.metadata.driver_id, source)
}

#[cfg(test)]
mod tests {
    use tablepro_core::TlsMode;
    use tablepro_session::fakes::FakeConnector;
    use tablepro_terminal::CliTls;
    use tablepro_test_support::ConnectionScript;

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
            mongo: Default::default(),
            oracle: Default::default(),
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
        assert_eq!(client_engine("mongodb", None), Some(CliEngine::MongoDb));
        assert_eq!(client_engine("cassandra", None), None);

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
    fn mongodb_clickhouse_and_sql_server_list_their_own_clients() {
        let on_port = |engine: CliEngine, port: u16| CliTarget {
            port,
            ..target(engine, TlsMode::Disable)
        };

        assert_eq!(
            client_names(&on_port(CliEngine::MongoDb, 27017)),
            (vec!["mongosh"], ToolFamily::Mongo)
        );
        assert_eq!(
            client_names(&on_port(CliEngine::ClickHouse, 8123)),
            (vec!["clickhouse-client", "clickhouse"], ToolFamily::Other)
        );
        assert!(client_names(&on_port(CliEngine::ClickHouse, 18123)).0.is_empty());
        assert_eq!(
            client_names(&on_port(CliEngine::SqlServer, 1433)),
            (vec!["sqlcmd"], ToolFamily::Other)
        );
    }

    #[test]
    fn a_session_that_names_no_database_opens_the_one_its_connection_opened() {
        let runtime = crate::test_support::test_runtime();
        let mut request = FakeConnector::network_request("db.example.com", 27017).expect("a request");
        request.metadata.driver_id = "mongodb".to_owned();
        let script = ConnectionScript {
            default_database: Some("sales".to_owned()),
            ..ConnectionScript::default()
        };
        let fake = crate::test_support::FakeSession::start_for(request.clone(), script, [], runtime.tasks());

        let (unnamed, _) = client_target(&fake.session, &request).expect("a target");
        let RequestTarget::Network { database, .. } = &mut request.target else {
            panic!("a network request");
        };
        *database = Some("shop".to_owned());
        let (named, _) = client_target(&fake.session, &request).expect("a target");

        assert_eq!(unnamed.database, "sales");
        assert_eq!(named.database, "shop");
        runtime.shutdown();
    }

    #[test]
    fn an_ssh_tunnel_is_its_own_route() {
        assert_eq!(session_route(true), CliRoute::SshTunnel);
        assert_eq!(session_route(false), CliRoute::Direct);
    }

    // Through a relay MySQL's client cannot check the server's name (core ADR 0136), so Verify Full offers none.
    #[test]
    fn a_tunnelled_target_is_checked_as_relayed() {
        let mut direct = target(CliEngine::MySql, TlsMode::VerifyFull);
        direct.port = 3306;
        let mut tunnelled = direct.clone();

        mark_relayed(&mut tunnelled, CliRoute::SshTunnel);
        let mut untouched = direct.clone();
        mark_relayed(&mut untouched, CliRoute::Direct);

        assert!(tunnelled.relay_port.is_some());
        assert_eq!(untouched.relay_port, None);
        assert_eq!(client_names(&direct).0, ["mysql", "mariadb"]);
        assert!(client_names(&tunnelled).0.is_empty());
        assert!(relayed(CliRoute::SshTunnel));
        assert!(!relayed(CliRoute::Direct));
        assert!(relay_reachable(CliRoute::Direct));
    }

    #[test]
    fn a_name_carries_its_flavour() {
        assert_eq!(flavour_of("mysql"), CliFlavour::MySql);
        assert_eq!(flavour_of("mariadb"), CliFlavour::MariaDb);
        assert_eq!(flavour_of("psql"), CliFlavour::Unidentified);
        assert_eq!(flavour_of("sqlcmd"), CliFlavour::GoSqlcmd);
    }
}
