// What the core knows from a server's host name, for the Mac app, whose engines are its own plugins (ADR 0010).

#[uniffi::export]
pub fn host_suspends_when_idle(host: String) -> bool {
    tablepro_core::host_suspends_when_idle(&host)
}

#[uniffi::export]
pub fn is_supabase_direct_host(host: String) -> bool {
    tablepro_core::is_supabase_direct_host(&host)
}
