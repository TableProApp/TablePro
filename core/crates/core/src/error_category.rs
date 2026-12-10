#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCategory {
    Configuration,
    Network,
    Tls,
    Authentication,
    ReadOnly,
    Server,
    Interrupted,
    Timeout,
    ConnectionLost,
    WriteOutcome,
    File,
    Busy,
    Internal,
}

// A step that can get past a failure. Each app words it and adds its own platform steps, such as installing a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Recovery {
    Retry,
    EditConnection,
    ShowDetails,
}

impl ErrorCategory {
    pub const ALL: [Self; 13] = [
        Self::Configuration,
        Self::Network,
        Self::Tls,
        Self::Authentication,
        Self::ReadOnly,
        Self::Server,
        Self::Interrupted,
        Self::Timeout,
        Self::ConnectionLost,
        Self::WriteOutcome,
        Self::File,
        Self::Busy,
        Self::Internal,
    ];

    // The first step is the one a failed pane offers as its main action. Retry only where trying again can work: a
    // setting, a login or a file has to change first, and a write whose outcome is in doubt could land twice.
    pub fn recovery(self) -> &'static [Recovery] {
        match self {
            Self::Network => &[Recovery::Retry, Recovery::EditConnection, Recovery::ShowDetails],
            Self::Timeout | Self::ConnectionLost | Self::Busy => &[Recovery::Retry, Recovery::ShowDetails],
            Self::Interrupted => &[Recovery::Retry],
            Self::Configuration | Self::Tls | Self::Authentication | Self::File => {
                &[Recovery::EditConnection, Recovery::ShowDetails]
            }
            Self::ReadOnly | Self::Server | Self::WriteOutcome | Self::Internal => &[Recovery::ShowDetails],
        }
    }

    pub fn retry_can_fix(self) -> bool {
        self.recovery().contains(&Recovery::Retry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_offers_a_step() {
        for category in ErrorCategory::ALL {
            assert!(!category.recovery().is_empty(), "{category:?}");
        }
    }

    #[test]
    fn retry_is_never_offered_where_something_has_to_change_first() {
        let retried: Vec<ErrorCategory> = ErrorCategory::ALL
            .into_iter()
            .filter(|category| category.retry_can_fix())
            .collect();

        assert_eq!(
            retried,
            [
                ErrorCategory::Network,
                ErrorCategory::Interrupted,
                ErrorCategory::Timeout,
                ErrorCategory::ConnectionLost,
                ErrorCategory::Busy,
            ]
        );
    }

    #[test]
    fn retry_leads_where_it_is_offered() {
        for category in ErrorCategory::ALL
            .into_iter()
            .filter(|category| category.retry_can_fix())
        {
            assert_eq!(category.recovery().first(), Some(&Recovery::Retry), "{category:?}");
        }
    }

    #[test]
    fn a_setting_a_login_or_a_file_leads_to_the_connection() {
        for category in [
            ErrorCategory::Configuration,
            ErrorCategory::Tls,
            ErrorCategory::Authentication,
            ErrorCategory::File,
        ] {
            assert_eq!(
                category.recovery(),
                [Recovery::EditConnection, Recovery::ShowDetails],
                "{category:?}"
            );
        }
    }

    #[test]
    fn a_write_in_doubt_is_never_retried() {
        assert_eq!(ErrorCategory::WriteOutcome.recovery(), [Recovery::ShowDetails]);
    }
}
