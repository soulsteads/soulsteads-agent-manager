//! Ordinary headless Manager: local browser guidance only, never launch a helper.
use anyhow::Result;
use std::path::Path;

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
