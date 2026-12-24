use serde::Serialize;
use uuid::Uuid;

pub(crate) const SESSION_HEADER: &str = "x-manager-vault-session";
pub(crate) const SESSION_STATUS_HEADER: &str = "x-manager-vault-session-status";

#[derive(Clone, Copy, Debug)]
pub(crate) enum SshRefusal {
    #[cfg(not(feature = "vault"))]
    Disabled,
    #[cfg(feature = "vault")]
    Locked,
    #[cfg(feature = "vault")]
    Unapproved,
    #[cfg(feature = "vault")]
    Unavailable,
    #[cfg(feature = "vault")]
    Cancelled,
}

impl SshRefusal {
    pub fn before_dispatch(&self) -> bool {
        #[cfg(feature = "vault")]
        return !matches!(self, Self::Cancelled);
        #[cfg(not(feature = "vault"))]
        true
    }
}

impl std::fmt::Display for SshRefusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("vault SSH authorization unavailable")
    }
}

impl std::error::Error for SshRefusal {}

#[cfg(feature = "vault")]
impl From<Error> for SshRefusal {
    fn from(error: Error) -> Self {
        match error {
            Error::Locked => Self::Locked,
            Error::Missing => Self::Unapproved,
            _ => Self::Unavailable,
        }
    }
}

#[cfg(feature = "vault")]
mod enabled;
#[cfg(feature = "vault")]
mod provider;
#[cfg(feature = "vault")]
mod ssh;
#[cfg(feature = "vault")]
pub(crate) use enabled::{Command, Error, Kind, Vault};
#[cfg(feature = "vault")]
pub(crate) use ssh::exchange as ssh_exchange;

#[cfg(not(feature = "vault"))]
pub(crate) struct Vault;

#[derive(Clone, Copy)]
pub(crate) struct Access<'a> {
    #[cfg(feature = "vault")]
    pub vault: &'a Vault,
    #[cfg(feature = "vault")]
    pub session: Option<Uuid>,
    #[cfg(not(feature = "vault"))]
    _vault: &'a Vault,
}

impl<'a> Access<'a> {
    pub fn new(vault: &'a Vault, session: Option<Uuid>) -> Self {
        #[cfg(feature = "vault")]
        return Self { vault, session };
        #[cfg(not(feature = "vault"))]
        {
            let _ = session;
            Self { _vault: vault }
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    #[cfg(not(feature = "vault"))]
    Disabled,
    #[cfg(feature = "vault")]
    Uninitialized,
    #[cfg(feature = "vault")]
    Locked,
    #[cfg(feature = "vault")]
    Unlocked,
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    pub status: Status,
    pub expires_in_seconds: Option<u64>,
    #[cfg(feature = "vault")]
    pub records: Vec<enabled::Record>,
    #[cfg(feature = "vault")]
    pub targets: Vec<enabled::Target>,
    #[cfg(feature = "vault")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dashboard_sign_ins: Vec<DashboardSignIn>,
    #[cfg(feature = "vault")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<enabled::ProviderCard>,
    #[cfg(feature = "vault")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<enabled::ProviderReview>,
    #[cfg(not(feature = "vault"))]
    pub records: [(); 0],
    #[cfg(not(feature = "vault"))]
    pub targets: [(); 0],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<Uuid>,
}

#[cfg(feature = "vault")]
#[derive(Serialize)]
pub(crate) struct DashboardSignIn {
    pub machine: String,
    pub name: String,
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_label: Option<String>,
}

#[cfg(not(feature = "vault"))]
impl Vault {
    pub fn configured(_: &std::path::Path) -> anyhow::Result<Self> {
        Ok(Self)
    }

    pub fn check(_: &std::path::Path) -> anyhow::Result<()> {
        Ok(())
    }

    pub fn snapshot(&self, _: Option<Uuid>, _: &crate::transport::Fleet) -> Snapshot {
        Snapshot {
            status: Status::Disabled,
            expires_in_seconds: None,
            records: [],
            targets: [],
            session: None,
        }
    }

    pub fn session_active(&self, _: Uuid) -> bool {
        false
    }
}
