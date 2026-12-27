// Internal system-policy prerequisite. No CLI or live service route may
// consume it until all system-scope policy consumers have been qualified.
#[cfg_attr(not(test), allow(dead_code))]
mod admin_static;
mod disk;
mod docker;
mod enrollment;
mod hermes;
mod hermes_plugins;
mod hermes_skillstore_plugin;
mod journal;
mod messaging_artifact;
mod node;
mod owner;
mod paths;
mod policy_edit;
#[cfg(all(test, feature = "readiness-projection-pilot"))]
mod readiness_projection;
mod recovery;
mod skillstore_backup;
mod skillstore_install;
mod transport;
mod vault;
mod web;
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use std::{io::Read, path::PathBuf};

#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Print a local, observation-only node policy from Hermes config markers.
    HermesPlan {
        node: String,
        root: PathBuf,
        /// Exact systemd user gateway unit. No gateway is inferred.
        #[arg(long)]
        gateway: Option<String>,
        /// Verified profile served by that gateway. Repeat for shared gateways.
        #[arg(long)]
        linked: Vec<String>,
    },
    /// Save a clean Agent Home's current commit and its history in a private Git bundle.
    Backup {
        home: PathBuf,
        archive: PathBuf,
        #[arg(long)]
        cli: PathBuf,
    },
    /// Verify a trusted snapshot, then recover into a new directory without activation.
    Restore {
        archive: PathBuf,
        home: PathBuf,
        #[arg(long)]
        sha256: String,
        #[arg(long)]
        cli: PathBuf,
    },
    /// Read a single request on stdin, using only local grants.
    Node { config: PathBuf },
    /// Validate an existing machine policy without starting or controlling a service.
    CheckPolicy { node: String, config: PathBuf },
    /// Read the exact owner policy hash and check eligibility for offline editing.
    InspectHermesRegistration {
        node: String,
        policy: PathBuf,
        resource: String,
    },
    /// Prepare a separate, private policy file for owner review.
    StageHermesRegistration {
        node: String,
        policy: PathBuf,
        resource: String,
        #[arg(long)]
        expected_sha256: String,
        #[arg(long)]
        output: PathBuf,
        #[command(flatten)]
        edit: policy_edit::Edit,
    },
    /// Verify an official local Messaging archive without unpacking, executing, or activating it.
    InspectMessagingArtifact { archive: PathBuf },
    /// Install a reviewed local Messaging archive into an unused private directory; do not start it.
    InstallMessagingArtifact {
        archive: PathBuf,
        /// Existing canonical private directory owned by the host owner.
        root: PathBuf,
        /// Explicit reviewed release, currently v0.7.0.
        #[arg(long)]
        confirm_release: String,
    },
    /// Check the console configuration and local policies offline, without contacting SSH nodes.
    #[command(alias = "check-fleet")]
    CheckInventory {
        root: PathBuf,
        /// Intended console port, used to check app origins.
        #[arg(long, default_value_t = 7810, value_parser = clap::value_parser!(u16).range(1..))]
        port: u16,
    },
    /// Print a one-time owner enrollment code on the private host terminal.
    AccountEnrollment { root: PathBuf },
    /// Create the first console owner in an existing private Manager directory.
    AccountSetup {
        root: PathBuf,
        #[arg(long)]
        username: Option<String>,
        /// Generate a password and print it once on the local terminal.
        #[arg(long)]
        generate: bool,
    },
    /// Start a loopback-only management console for this private directory.
    Serve {
        root: PathBuf,
        #[arg(long, default_value_t = 7810)]
        port: u16,
    },
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::HermesPlan {
            node,
            root,
            gateway,
            linked,
        } => print!(
            "{}",
            hermes::plan(&node, &root, gateway.as_deref(), &linked)?
        ),
        Command::Backup { home, archive, cli } => recovery::backup(&home, &archive, &cli)?,
        Command::Restore {
            archive,
            home,
            sha256,
            cli,
        } => recovery::restore(&archive, &home, &sha256, &cli)?,
        Command::CheckInventory { root, port } => web::check_fleet(root, port)?,
        Command::InspectMessagingArtifact { archive } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&messaging_artifact::inspect(&archive)?)?
            );
        }
        Command::InstallMessagingArtifact {
            archive,
            root,
            confirm_release,
        } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&messaging_artifact::install(
                    &archive,
                    &root,
                    &confirm_release,
                )?)?
            );
        }
        Command::CheckPolicy { node, config } => {
            let ids = node::policy_ids(&config, &node)?;
            println!(
                "Policy valid for {node}. Registered resources: {}.",
                ids.len()
            );
        }
        Command::InspectHermesRegistration {
            node,
            policy,
            resource,
        } => policy_edit::inspect(&node, &policy, &resource)?,
        Command::StageHermesRegistration {
            node,
            policy,
            resource,
            expected_sha256,
            output,
            edit,
        } => policy_edit::stage(&node, &policy, &resource, &expected_sha256, &output, edit)?,
        Command::AccountEnrollment { root } => {
            use std::io::IsTerminal;
            ensure!(
                std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
                "issue enrollment only in a private terminal"
            );
            let code = owner::issue_enrollment(&root)?;
            println!("One-time enrollment code (valid for 30 minutes): {code}");
            println!("Enter the code in the Manager web console to create your owner account.");
        }
        Command::AccountSetup {
            root,
            username,
            generate,
        } => {
            owner::private_root(&root)?;
            ensure!(
                matches!(
                    owner::setup(&root)?,
                    owner::Setup::Legacy | owner::Setup::Required | owner::Setup::Enrollment
                ),
                "owner account already exists"
            );
            let username = match username {
                Some(value) => value,
                None => {
                    use std::io::{IsTerminal, Write};
                    ensure!(
                        std::io::stdin().is_terminal(),
                        "pass --username or use a terminal"
                    );
                    eprint!("Owner username: ");
                    std::io::stderr().flush()?;
                    let mut value = String::new();
                    std::io::stdin().read_line(&mut value)?;
                    value.trim().to_owned()
                }
            };
            use std::io::IsTerminal;
            ensure!(
                std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
                "run owner setup in a private terminal"
            );
            let password = if generate {
                None
            } else {
                let password = rpassword::prompt_password("Password (at least 15 characters): ")?;
                ensure!(
                    password == rpassword::prompt_password("Repeat password: ")?,
                    "passwords do not match"
                );
                Some(password)
            };
            let credentials = owner::Credentials {
                username,
                password,
                generate,
            };
            let fresh = owner::setup_account(&root, &credentials)?;
            println!("Owner account created. Use the username and password in the web console.");
            if let Some(fresh) = fresh {
                println!("Save this generated password now; it will not be shown again: {fresh}");
            }
        }
        Command::Serve { root, port } => web::serve(root, port).await?,
        Command::Node { config } => {
            let mut bytes = Vec::new();
            let limit = skillstore_backup::MAX_REQUEST;
            std::io::stdin()
                .take((limit + 1) as u64)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= limit, "request too large");
            let request =
                serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("invalid request"))?;
            ensure!(
                bytes.len() <= 4096 || matches!(request, node::Request::SkillstoreBackup { .. }),
                "request too large"
            );
            let json = match request {
                node::Request::DiscoverHermes { node, review } => {
                    serde_json::to_string(&node::discover_hermes(&config, &node, review.as_ref())?)?
                }
                node::Request::HermesPlugins {
                    node,
                    resource,
                    request,
                } => serde_json::to_string(
                    &node::hermes_plugins(&config, &node, &resource, request).await,
                )?,
                node::Request::Storage { node } => {
                    serde_json::to_string(&node::storage(&config, &node)?)?
                }
                node::Request::Docker { node, request } => {
                    serde_json::to_string(&node::containers(&config, &node, request).await)?
                }
                node::Request::SkillstoreInstall { node, request } => {
                    serde_json::to_string(&node::skillstore_install(&config, &node, request)?)?
                }
                node::Request::WorkboardInstall { node, request } => {
                    serde_json::to_string(&node::workboard_install::run(&config, &node, request)?)?
                }
                node::Request::HermesSkillstorePlugin {
                    node,
                    profile,
                    request,
                } => serde_json::to_string(&node::hermes_skillstore_plugin(
                    &config, &node, &profile, &request,
                ))?,
                node::Request::SkillstoreBackup { node, request } => {
                    serde_json::to_string(&node::skillstore_backup(&config, &node, request).await)?
                }
                request => serde_json::to_string(&node::dispatch(&config, request).await?)?,
            };
            println!("{json}");
        }
    }
    Ok(())
}
