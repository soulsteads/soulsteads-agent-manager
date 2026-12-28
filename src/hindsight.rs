//! Host-owner CLI for a separately installed Hindsight API. No browser input,
//! remote shell, package indexes, system services, or memory data pass here.
#[cfg(target_os = "linux")]
mod linux;

use anyhow::Result;
use clap::{Args, Subcommand};

#[derive(Subcommand)]
pub(crate) enum Action {
    /// Preview or confirm a fresh install from a private, hash-locked wheel bundle.
    Install(Install),
    /// Preview or confirm a settings change while preserving database and embedding identity.
    Configure {
        #[arg(long)]
        settings: String,
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Inspect the managed installation, user unit, and independent loopback health.
    Status,
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
    /// Remove the owned service definition, preserving the runtime, settings and data.
    Uninstall {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Args)]
pub(crate) struct Install {
    /// Absolute path to a private directory containing requirements.txt and wheels.
    #[arg(long)]
    bundle: String,
    /// Absolute path to owner-private Hindsight settings (TOML).
    #[arg(long)]
    settings: String,
    /// Absolute physical path to the host-approved uv executable.
    #[arg(long)]
    uv: String,
    /// Absolute physical path to the host-approved Python 3.11+ executable.
    #[arg(long)]
    python: String,
    #[arg(long, default_value_t = 8888, value_parser = clap::value_parser!(u16).range(1024..))]
    port: u16,
    /// Confirm the exact token returned by a fresh preview.
    #[arg(long)]
    confirm: Option<String>,
}

pub(crate) async fn run(action: Action) -> Result<()> {
    #[cfg(target_os = "linux")]
    return linux::run(action).await;
    #[cfg(not(target_os = "linux"))]
    {
        let _ = action;
        anyhow::bail!("managed Hindsight installation requires Linux user systemd")
    }
}
