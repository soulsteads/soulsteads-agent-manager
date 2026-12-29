//! Substituted only within the explicitly staged Linux GUI build.
use anyhow::Result;
use std::path::Path;

pub(crate) const HELP_FOOTER: &str = "Desktop mode: integrated";

pub(crate) fn launch(port: u16, setup: Option<&Path>, _root: &Path) -> Result<()> {
    soulsteads_platform_desktop_preview::run_product_app("manager", Some(port), setup).map_err(
        |_| anyhow::anyhow!("Could not open native Manager. Check your Linux graphical session and running Manager console."),
    )
}
