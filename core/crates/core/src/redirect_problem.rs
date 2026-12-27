/// Why a login could not go where the server's listener sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RedirectProblem {
    /// The listener named no address that can be read.
    Unreadable,
    /// The route carries one address, and this is another.
    NotForwarded,
    /// The address takes only TLS, which the connection leaves off.
    NeedsTls,
    TooMany,
}

impl RedirectProblem {
    /// A name for the variant that stays the same across releases.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreadable => "redirect.unreadable",
            Self::NotForwarded => "redirect.not_forwarded",
            Self::NeedsTls => "redirect.needs_tls",
            Self::TooMany => "redirect.too_many",
        }
    }
}

impl std::fmt::Display for RedirectProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unreadable => "the listener named no readable address",
            Self::NotForwarded => "the route does not carry that address",
            Self::NeedsTls => "that address needs TLS",
            Self::TooMany => "there were too many redirects",
        })
    }
}
