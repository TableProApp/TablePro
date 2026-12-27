use tablepro_core::{
    Credentials, FileEndpoint, NetworkEndpoint, NetworkOptions, TlsConfig, TransportClass, host_suspends_when_idle,
    is_local_socket_host, is_supabase_direct_host,
};
use tablepro_ssh::SshConfig;

/// Where a connect request goes and how it logs in.
#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "one per connect request; inline fields keep every match on the network target direct"
)]
pub enum RequestTarget {
    Network {
        endpoint: NetworkEndpoint,
        ssh: Option<SshConfig>,
        credentials: Credentials,
        database: Option<String>,
        tls: TlsConfig,
        options: NetworkOptions,
    },
    File(FileEndpoint),
}

impl RequestTarget {
    /// The same target as a reconnect must reach it. A file that was
    /// created on the first connect is opened, not created again.
    pub fn for_reconnect(&self) -> Self {
        match self {
            Self::File(endpoint) => Self::File(endpoint.for_reopen()),
            network @ Self::Network { .. } => network.clone(),
        }
    }

    /// Whether the server is suspended while nobody uses it.
    pub fn suspends_when_idle(&self) -> bool {
        matches!(self, Self::Network { endpoint, .. } if host_suspends_when_idle(endpoint.host()))
    }

    /// The Supabase direct host this dials from here. One behind SSH is
    /// dialled from the SSH server, on a network of its own.
    pub fn supabase_direct_host(&self) -> Option<&str> {
        match self {
            Self::Network {
                endpoint, ssh: None, ..
            } if is_supabase_direct_host(endpoint.host()) => Some(endpoint.host()),
            _ => None,
        }
    }

    pub fn transport_class(&self) -> Option<TransportClass> {
        match self {
            Self::Network { ssh: Some(_), .. } => Some(TransportClass::SshForward),
            Self::Network { endpoint, .. } if is_local_socket_host(endpoint.host()) => {
                Some(TransportClass::LocalSocket)
            }
            Self::Network { ssh: None, .. } => Some(TransportClass::DirectTcp),
            Self::File(_) => None,
        }
    }
}
