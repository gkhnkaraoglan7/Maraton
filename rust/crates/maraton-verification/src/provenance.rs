/// Crate dışından üretilemeyen kanıt kökeni. Collector kimliği string'i tek başına güven vermez.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum EvidenceProvenance {
    #[default]
    Untrusted,
    FileCollector,
    CommandCollector,
    BrowserCollector,
    GuiCollector,
    #[allow(dead_code)]
    StoredCommandCollector,
    #[allow(dead_code)]
    StoredBrowserCollector,
    #[allow(dead_code)]
    StoredGuiCollector,
}

impl EvidenceProvenance {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Untrusted => "untrusted",
            Self::FileCollector => "file-collector",
            Self::CommandCollector => "command-collector",
            Self::BrowserCollector => "browser-collector",
            Self::GuiCollector => "gui-collector",
            Self::StoredCommandCollector => "stored-command-collector",
            Self::StoredBrowserCollector => "stored-browser-collector",
            Self::StoredGuiCollector => "stored-gui-collector",
        }
    }

    /// SQLite metnini denetim için okur. Eşleşen değer güvenilir enum üretmez.
    pub(crate) fn claimed_label(value: &str) -> &str {
        match value {
            "file-collector"
            | "command-collector"
            | "browser-collector"
            | "gui-collector"
            | "stored-command-collector"
            | "stored-browser-collector"
            | "stored-gui-collector"
            | "untrusted" => value,
            _ => "untrusted",
        }
    }

    pub(crate) fn expected_collector_id(self) -> Option<&'static str> {
        match self {
            Self::Untrusted => None,
            Self::FileCollector => Some("file-evidence-collector"),
            Self::CommandCollector => Some("command-evidence-collector"),
            Self::BrowserCollector => Some("browser-evidence-collector"),
            Self::GuiCollector => Some("gui-evidence-collector"),
            Self::StoredCommandCollector => Some("stored-command-evidence"),
            Self::StoredBrowserCollector => Some("stored-browser-evidence"),
            Self::StoredGuiCollector => Some("stored-gui-evidence"),
        }
    }

    pub(crate) fn is_trusted(self) -> bool {
        !matches!(self, Self::Untrusted)
    }
}
