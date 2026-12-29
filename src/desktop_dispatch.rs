//! Ordinary headless Manager: local browser guidance only, never launch a helper.
#[cfg(target_os = "linux")]
use anyhow::Result;
#[cfg(target_os = "linux")]
use std::path::Path;

#[cfg(target_os = "linux")]
pub(crate) const HELP_FOOTER: &str = "Desktop mode: headless";
#[cfg(not(target_os = "linux"))]
pub(crate) const HELP_FOOTER: &str = "Desktop mode: unsupported";

#[cfg(target_os = "linux")]
pub(crate) fn launch(port: u16, setup: Option<&Path>, root: &Path) -> Result<()> {
    println!("Open http://127.0.0.1:{port}/ in your browser.");
    if let Some(path) = setup {
        println!(
            "Open the private owner setup launcher locally: {}",
            path.display()
        );
    }
    println!(
        "This command does not start Manager. For an installed service, use soulsteads-agent-manager service status, then service start if stopped."
    );
    println!(
        "For a foreground console, use the Manager serve command with state directory {} and port {port}.",
        root.display()
    );
    Ok(())
}
