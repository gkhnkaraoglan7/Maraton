/// Crate dışından üretilemeyen kanıt kökeni. Collector kimliği string'i tek başına güven vermez.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum EvidenceProvenance {
    #[default]
    Untrusted,
    FileCollector,
    StoredCommandCollector,
    StoredBrowserCollector,
    StoredGuiCollector,
}

impl EvidenceProvenance {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Untrusted => "untrusted",
            Self::FileCollector => "file-collector",
            Self::StoredCommandCollector => "stored-command-collector",
            Self::StoredBrowserCollector => "stored-browser-collector",
            Self::StoredGuiCollector => "stored-gui-collector",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "file-collector" => Self::FileCollector,
            "stored-command-collector" => Self::StoredCommandCollector,
            "stored-browser-collector" => Self::StoredBrowserCollector,
            "stored-gui-collector" => Self::StoredGuiCollector,
            _ => Self::Untrusted,
        }
    }

    pub(crate) fn expected_collector_id(self) -> Option<&'static str> {
        match self {
            Self::Untrusted => None,
            Self::FileCollector => Some("file-evidence-collector"),
            Self::StoredCommandCollector => Some("stored-command-evidence"),
            Self::StoredBrowserCollector => Some("stored-browser-evidence"),
            Self::StoredGuiCollector => Some("stored-gui-evidence"),
        }
    }

    pub(crate) fn is_trusted(self) -> bool {
        !matches!(self, Self::Untrusted)
    }
}
