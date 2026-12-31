use tablepro_core::ServerInfo;

// A broker does not report its Kafka release, only the cluster it is part
// of, so the connection shows the product name without a version.
pub(crate) fn server_info() -> ServerInfo {
    ServerInfo::new("Kafka", "", 0, 0, 0)
}
