// Internal system-policy prerequisite. No CLI or live service route may
// consume it until all system-scope policy consumers have been qualified.
mod activation_audit;
#[cfg_attr(not(test), allow(dead_code))]
mod admin_static;
#[rustfmt::skip]
#[path = "../vendor/soulsteads-platform/database.rs"]
mod database;
#[rustfmt::skip]
#[path = "../vendor/soulsteads-platform/desktop_session.rs"]
mod desktop_session;
#[rustfmt::skip]
#[path = "../vendor/soulsteads-platform/config_reviews.rs"]
mod config_reviews;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/config_store.rs"]
mod config_store;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/config_cli.rs"]
mod config_cli;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/config_postgres.rs"]
mod config_postgres;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/config_sqlite.rs"]
mod config_sqlite;
mod disk;
mod docker;
mod enrollment;
mod hermes;
mod hermes_plugins;
mod hermes_skillstore_plugin;
mod hindsight;
#[cfg(feature = "vault")]
mod host_setup;
mod identity;
mod journal;
mod manager_preferences;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/messaging_settings.rs"]
mod messaging_settings;
#[cfg(target_os = "linux")]
mod manager_app;
mod manager_service;
mod messaging_artifact;
mod native_candidate;
mod node;
mod owner;
mod product_grant;
#[cfg(target_os = "linux")]
#[rustfmt::skip]
#[path = "../vendor/soulsteads-platform/product_app.rs"]
mod product_app;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/user_service.rs"]
mod user_service;
#[rustfmt::skip]
#[path = "../vendor/soulsteads-platform/local_registration.rs"]
mod local_registration;
mod pairing;
mod paths;
mod policy_edit;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/product_adapter.rs"]
mod product_adapter;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/product_json_fields.rs"]
mod product_json_fields;
mod product_config;
mod product_config_audit;
mod product_storage_cli;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/strict_json.rs"]
mod strict_json;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../vendor/soulsteads-platform/product_settings.rs"]
mod product_settings;

#[cfg(all(test, feature = "readiness-projection-pilot"))]
mod readiness_projection;
mod recovery;
mod remote_audit;
mod settings;
mod skillstore_backup;
mod skillstore_install;
mod tailnet;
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
    /// Manage accounts and roles for an opt-in team installation.
    Team(identity::Args),
    /// Manage the local Tailscale client for Tailscale or Headscale.
    Tailnet(tailnet::Args),
    /// Inspect or replace required sign-in verification for the owner, roles and managed products.
    MfaPolicy(identity::mfa_policy::Args),
    /// Show owner factor counts or recover access from the private Manager host.
    OwnerFactors {
        root: PathBuf,
        #[arg(long)]
        reset: bool,
    },
    /// Open the optional native Manager desktop app.
    App {
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
        #[arg(long)]
        open_setup: Option<PathBuf>,
    },
    /// Install or control the current user's Manager service.
    Service {
        #[command(subcommand)]
        action: manager_service::Action,
    },
    /// Set up and manage a standalone Hindsight Linux user service on this host.
    Hindsight {
        #[command(subcommand)]
        action: hindsight::Action,
    },
    /// Identify the compile-time service shim in an explicitly enabled test build.
    #[cfg(feature = "activation-fixture")]
    #[command(hide = true)]
    ActivationFixturePath,
    /// Preview or explicitly apply a narrow host-local Messaging settings grant.
    GrantMessagingSettings {
        node: String,
        policy: PathBuf,
        settings: PathBuf,
        /// Also permit reviewed changes; by default only inspection is granted.
        #[arg(long)]
        edit: bool,
        /// Apply the exact review token printed by the preview.
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Preview or explicitly apply a host-local grant for a supported product.
    GrantProductSettings {
        product: product_settings::Product,
        node: String,
        policy: PathBuf,
        settings: PathBuf,
        /// Also permit reviewed changes; by default only inspection is granted.
        #[arg(long)]
        edit: bool,
        /// Apply the exact review token printed by the preview.
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Inspect and review host-granted product settings.
    ProductSettings {
        root: PathBuf,
        node: String,
        product: product_settings::Product,
        #[command(subcommand)]
        operation: ProductSettingsCommand,
    },
    /// Show recent product settings audit records.
    ProductSettingsAudit { root: PathBuf },
    /// Print copyable, non-executing steps for a new restricted remote helper.
    RemoteNodePlan {
        #[command(flatten)]
        input: pairing::Input,
    },
    /// Show recent remote installation confirmation audit records.
    RemoteInstallAudit { root: PathBuf },
    /// List the fixed official asset URLs and checksums for a supported product.
    RemoteInstallCatalog {
        product: messaging_artifact::NativeProduct,
    },
    /// Verify a supported Messaging executable against a fixed release pin.
    VerifyMessagingCandidate {
        version: native_candidate::MessagingVersion,
        binary: PathBuf,
    },
    /// Review or activate a host-granted Messaging release over restricted SSH.
    MessagingActivation {
        root: PathBuf,
        node: String,
        #[command(subcommand)]
        operation: MessagingActivationCommand,
    },
    /// Show recent Messaging activation audit records.
    MessagingActivationAudit { root: PathBuf },
    /// Print a reviewable host-side Messaging activation grant example.
    MessagingActivationPlan { root: PathBuf, unit: String },
    /// Verify an official archive and stage it exclusively in a private host directory.
    StageNativeArtifact {
        product: messaging_artifact::NativeProduct,
        archive: PathBuf,
        root: PathBuf,
    },
    /// Operate one host-approved, pinned native release over enrolled restricted SSH.
    RemoteInstall {
        /// Private Manager state directory containing the enrolled SSH machine.
        root: PathBuf,
        /// Machine ID from Manager inventory.
        node: String,
        /// Fixed reviewed product; the remote host chooses the staged archive and destination.
        product: messaging_artifact::NativeProduct,
        #[command(subcommand)]
        operation: RemoteInstallCommand,
    },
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
    /// Receive a verified SSH helper installation from Manager on stdin.
    #[cfg(feature = "vault")]
    InstallSshHelper,
    /// Validate an existing machine policy without starting or controlling a service.
    CheckPolicy {
        node: String,
        config: PathBuf,
        /// On this host, inspect a Messaging Workspace file and print a read-only grant example.
        #[arg(long, value_name = "FILE")]
        messaging_settings_example: Option<PathBuf>,
    },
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
    /// Prepare the private launcher for a newly installed local console.
    AccountLocalSetup {
        root: PathBuf,
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        port: u16,
    },
    /// Create the first console owner in an existing private Manager directory.
    AccountSetup {
        root: PathBuf,
        #[arg(long)]
        username: Option<String>,
        /// Generate a password and print it once on the local terminal.
        #[arg(long)]
        generate: bool,
    },
    /// Create or verify the first owner using a private JSON object on stdin.
    AccountSetupStdin { root: PathBuf },
    /// Change the owner account in a private terminal.
    AccountChange { root: PathBuf },
    /// Print a settings document and its revision as JSON (fleet or node:MACHINE).
    SettingsShow { root: PathBuf, name: String },
    /// Replace settings from a UTF-8 file after validation and revision check.
    SettingsSave {
        root: PathBuf,
        name: String,
        file: PathBuf,
        #[arg(long)]
        expected_revision: String,
        #[arg(long, default_value_t = 7810, value_parser = clap::value_parser!(u16).range(1..))]
        port: u16,
    },
    /// Register an observation-only local component without editing TOML.
    SettingsAddComponent {
        /// Private Manager state directory.
        root: PathBuf,
        #[command(flatten)]
        input: settings::ComponentInput,
        /// Current console port, used to check application origins.
        #[arg(long, default_value_t = 7810, value_parser = clap::value_parser!(u16).range(1..))]
        console_port: u16,
    },
    /// Bind an existing application to an enrolled resource.
    SettingsAddApplication {
        /// Private Manager state directory.
        root: PathBuf,
        #[command(flatten)]
        input: settings::ApplicationInput,
        /// Current console port, used to check application origins.
        #[arg(long, default_value_t = 7810, value_parser = clap::value_parser!(u16).range(1..))]
        console_port: u16,
    },
    /// Print a reviewed host-side checklist for changing the listener port.
    SettingsPortPlan {
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        port: u16,
    },
    /// Start the loopback console and any explicitly enabled tailnet listener.
    Serve {
        root: PathBuf,
        #[arg(long, default_value_t = 7810)]
        port: u16,
    },
}
#[derive(Subcommand)]
enum ProductSettingsCommand {
    /// Review and configure local or shared portable settings storage.
    Storage {
        #[command(flatten)]
        args: config_cli::StorageArgs,
    },
    Inspect,
    Preview {
        revision: String,
        changes: PathBuf,
    },
    Apply {
        review: String,
        changes: PathBuf,
    },
}
#[derive(Subcommand)]
enum MessagingActivationCommand {
    Status,
    Preview {
        target: native_candidate::MessagingVersion,
    },
    Confirm {
        target: native_candidate::MessagingVersion,
        revision: String,
        #[arg(long)]
        confirm_release: native_candidate::MessagingVersion,
    },
}

#[derive(Subcommand)]
enum RemoteInstallCommand {
    /// Read host grant and staged archive status without installation.
    Status,
    /// Review the exact pinned release, digest and host destination.
    Preview,
    /// Confirm a reviewed revision and exact release. Never automatically retry.
    Confirm {
        revision: String,
        #[arg(long)]
        confirm_release: String,
    },
    /// Check whether the exact reviewed destination has a matching receipt.
    Reconcile { revision: String },
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Team(args) => identity::run(args).await?,
        Command::Tailnet(args) => tailnet::run(args).await?,
        Command::MfaPolicy(args) => identity::mfa_policy::run(args).await?,
        Command::OwnerFactors { root, reset } => owner::owner_factors(&root, reset)?,
        Command::App { port, open_setup } => {
            #[cfg(target_os = "linux")]
            manager_app::launch(port, open_setup)?;
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (port, open_setup);
                anyhow::bail!("Soulsteads product desktop apps are currently available on Linux.");
            }
        }
        Command::Service { action } => manager_service::run(action)?,
        Command::Hindsight { action } => hindsight::run(action).await?,
        #[cfg(feature = "activation-fixture")]
        Command::ActivationFixturePath => println!("{}", node::systemctl_program()),
        Command::GrantMessagingSettings {
            node,
            policy,
            settings,
            edit,
            confirm,
        } => {
            product_grant::run(
                product_settings::Product::Messaging,
                true,
                &node,
                &policy,
                &settings,
                edit,
                confirm.as_deref(),
            )?;
        }
        Command::GrantProductSettings {
            product,
            node,
            policy,
            settings,
            edit,
            confirm,
        } => {
            product_grant::run(
                product,
                false,
                &node,
                &policy,
                &settings,
                edit,
                confirm.as_deref(),
            )?;
        }
        Command::ProductSettingsAudit { root } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&product_config_audit::read(&root.canonicalize()?)?)?
            );
        }
        Command::ProductSettings {
            root,
            node,
            product,
            operation,
        } => {
            let paths = paths::ManagerPaths::user(&root.canonicalize()?);
            owner::private_root(paths.state())?;
            let own = node == "@manager" && product == product_settings::Product::Manager;
            ensure!(
                node != "@manager" || own,
                "unknown product for this Manager"
            );
            let fleet = if own {
                None
            } else {
                Some(transport::Fleet::load(&paths)?)
            };
            let machine = if let Some(fleet) = &fleet {
                Some(
                    fleet
                        .machine
                        .iter()
                        .find(|m| m.id == node)
                        .ok_or_else(|| anyhow::anyhow!("unknown machine"))?,
                )
            } else {
                None
            };
            ensure!(
                machine.is_none_or(|m| m.vault_ssh.is_none()),
                "Vault-backed SSH requires an unlocked browser session; use Product settings in the web console"
            );
            let audit_node = if own { "manager-self" } else { &node };
            if let ProductSettingsCommand::Storage { args } = operation {
                product_storage_cli::run(&paths, machine, &node, product, &args).await?;
                return Ok(());
            }
            let read_changes = |path: PathBuf| -> Result<Vec<product_settings::Change>> {
                let text = settings::read_private(&path)?;
                ensure!(text.len() <= 16 * 1024, "changes file exceeds size limit");
                Ok(serde_json::from_str(&text)?)
            };
            let operation = match operation {
                ProductSettingsCommand::Storage { .. } => unreachable!(),
                ProductSettingsCommand::Inspect => node::product_config::Operation::Inspect,
                ProductSettingsCommand::Preview { revision, changes } => {
                    node::product_config::Operation::Preview {
                        revision,
                        changes: read_changes(changes)?,
                    }
                }
                ProductSettingsCommand::Apply { review, changes } => {
                    node::product_config::Operation::Apply {
                        review,
                        changes: read_changes(changes)?,
                    }
                }
            };
            let audit = if let node::product_config::Operation::Apply { review, .. } = &operation {
                let attempt = uuid::Uuid::new_v4();
                product_config_audit::record(
                    paths.state(),
                    attempt,
                    audit_node,
                    product,
                    review,
                    "cli",
                    "requested",
                )?;
                Some((attempt, review.clone()))
            } else {
                None
            };
            let vault = vault::Vault::configured(&paths)?;
            let result = if let Some(machine) = machine {
                machine
                    .product_config(&paths, vault::Access::new(&vault, None), product, operation)
                    .await
            } else {
                manager_preferences::run(paths.state(), operation)
            };
            if let Some((attempt, review)) = audit {
                let outcome =
                    if matches!(&result, Ok(node::product_config::Outcome::Applied { .. })) {
                        "applied"
                    } else {
                        "unconfirmed"
                    };
                product_config_audit::record(
                    paths.state(),
                    attempt,
                    audit_node,
                    product,
                    &review,
                    "cli",
                    outcome,
                )
                .map_err(|_| {
                    anyhow::anyhow!("audit completion failed; inspect host state before retrying")
                })?;
                if outcome == "unconfirmed" {
                    anyhow::bail!(
                        "settings outcome is unconfirmed; inspect host state before retrying"
                    );
                }
            }
            println!("{}", serde_json::to_string_pretty(&result?)?);
        }
        Command::RemoteNodePlan { input } => {
            println!("{}", pairing::plan(&input)?.text);
        }
        Command::RemoteInstallAudit { root } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&remote_audit::read(&root.canonicalize()?)?)?
            );
        }
        Command::RemoteInstallCatalog { product } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&messaging_artifact::catalog(product))?
            );
        }
        Command::VerifyMessagingCandidate { version, binary } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&native_candidate::verify_messaging(
                    &binary, version
                )?)?
            );
        }
        Command::MessagingActivationAudit { root } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&activation_audit::read(&root.canonicalize()?)?)?
            );
        }
        Command::MessagingActivationPlan { root, unit } => {
            print!("{}", node::messaging_activation::plan(root, unit)?);
        }
        Command::MessagingActivation {
            root,
            node,
            operation,
        } => {
            use node::messaging_activation::{Operation, Outcome};
            let paths = paths::ManagerPaths::user(&root.canonicalize()?);
            owner::private_root(paths.state())?;
            let fleet = transport::Fleet::load(&paths)?;
            let machine = fleet
                .machine
                .iter()
                .find(|m| m.id == node)
                .ok_or_else(|| anyhow::anyhow!("unknown machine"))?;
            ensure!(
                machine.vault_ssh.is_none(),
                "Vault-backed SSH requires an unlocked browser session; use Software in the web console"
            );
            let vault = vault::Vault::configured(&paths)?;
            let access = vault::Access::new(&vault, None);
            let result = match operation {
                MessagingActivationCommand::Status => {
                    machine
                        .messaging_activation(&paths, access, Operation::Status)
                        .await?
                }
                MessagingActivationCommand::Preview { target } => {
                    machine
                        .messaging_activation(&paths, access, Operation::Preview { target })
                        .await?
                }
                MessagingActivationCommand::Confirm {
                    target,
                    revision,
                    confirm_release,
                } => {
                    ensure!(
                        target == confirm_release,
                        "confirmation must name the exact target release"
                    );
                    let review = machine
                        .messaging_activation(&paths, access, Operation::Preview { target })
                        .await?;
                    let Outcome::Ready {
                        current,
                        unit,
                        revision: reviewed,
                        ..
                    } = review
                    else {
                        anyhow::bail!("activation review unavailable")
                    };
                    ensure!(
                        revision == reviewed,
                        "activation review is stale; make a new review"
                    );
                    let attempt = uuid::Uuid::new_v4();
                    activation_audit::record(
                        paths.state(),
                        attempt,
                        &node,
                        current,
                        target,
                        &unit,
                        &revision,
                        "cli",
                        "requested",
                    )?;
                    let result = machine
                        .messaging_activation(
                            &paths,
                            access,
                            Operation::Confirm {
                                target,
                                revision: revision.clone(),
                            },
                        )
                        .await;
                    let outcome = if matches!(result, Ok(Outcome::Activated { .. })) {
                        "activated"
                    } else {
                        "unconfirmed"
                    };
                    activation_audit::record(paths.state(), attempt, &node, current, target, &unit, &revision, "cli", outcome).map_err(|_| anyhow::anyhow!("audit completion failed; the switch may have occurred; inspect the enrolled host and service before another review"))?;
                    ensure!(
                        outcome == "activated",
                        "activation is unconfirmed; reconnect and inspect the selected binding and service before another review"
                    );
                    result?
                }
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::StageNativeArtifact {
            product,
            archive,
            root,
        } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&messaging_artifact::stage(
                    product, &archive, &root
                )?)?
            );
        }
        Command::RemoteInstall {
            root,
            node,
            product,
            operation,
        } => {
            let paths = paths::ManagerPaths::user(&root.canonicalize()?);
            owner::private_root(paths.state())?;
            let fleet = transport::Fleet::load(&paths)?;
            let machine = fleet
                .machine
                .iter()
                .find(|machine| machine.id == node)
                .ok_or_else(|| anyhow::anyhow!("unknown machine"))?;
            ensure!(
                machine.vault_ssh.is_none(),
                "Vault-backed SSH requires an unlocked browser session; use Software in the web console"
            );
            let operation = match operation {
                RemoteInstallCommand::Status => node::workboard_install::Operation::Status,
                RemoteInstallCommand::Preview => node::workboard_install::Operation::Preview,
                RemoteInstallCommand::Confirm {
                    revision,
                    confirm_release,
                } => {
                    ensure!(
                        confirm_release == product.version(),
                        "confirmation must name the exact reviewed release {}",
                        product.version()
                    );
                    node::workboard_install::Operation::Confirm { revision }
                }
                RemoteInstallCommand::Reconcile { revision } => {
                    node::workboard_install::Operation::Reconcile { revision }
                }
            };
            let rechecking = matches!(
                operation,
                node::workboard_install::Operation::Reconcile { .. }
            );
            let vault = vault::Vault::configured(&paths)?;
            let access = vault::Access::new(&vault, None);
            let audit = match &operation {
                node::workboard_install::Operation::Confirm { revision } => {
                    let attempt = uuid::Uuid::new_v4();
                    remote_audit::record(
                        paths.state(),
                        attempt,
                        &node,
                        product,
                        revision,
                        "cli",
                        "requested",
                    )?;
                    Some((attempt, revision.clone()))
                }
                _ => None,
            };
            let result = if product == messaging_artifact::NativeProduct::Workboard {
                machine.workboard_install(&paths, access, operation).await
            } else {
                machine
                    .remote_install(&paths, access, product, operation)
                    .await
            };
            if let Some((attempt, revision)) = audit {
                let outcome = if matches!(
                    &result,
                    Ok(node::workboard_install::Outcome::Installed { .. })
                ) {
                    "installed"
                } else {
                    "unconfirmed"
                };
                remote_audit::record(paths.state(), attempt, &node, product, &revision, "cli", outcome)
                    .map_err(|_| anyhow::anyhow!("could not complete audit; installation may have occurred, inspect the reviewed host receipt before retrying"))?;
                if outcome == "unconfirmed" {
                    anyhow::bail!(
                        "installation outcome is unconfirmed; reconnect the pinned host and use remote-install-audit and remote-install reconcile, or inspect the reviewed host receipt before retrying"
                    );
                }
            }
            let result = result.map_err(|_| if rechecking {
                anyhow::anyhow!("receipt not verified; check the pinned SSH connection and reviewed destination before another install")
            } else {
                anyhow::anyhow!("remote install observation failed; check the host address, pinned SSH host key, restricted helper and host grant, then try again")
            })?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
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
        Command::CheckPolicy {
            node,
            config,
            messaging_settings_example,
        } => {
            let (resources, example) = if let Some(path) = messaging_settings_example.as_deref() {
                let (resources, example) =
                    node::product_config::messaging_grant_example(&config, &node, path)?;
                (resources, Some(example))
            } else {
                (node::policy_ids(&config, &node)?.len(), None)
            };
            println!(
                "Policy valid for {node}. Registered resources: {}.",
                resources
            );
            if let Some(example) = example {
                print!("{example}");
            }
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
        Command::AccountLocalSetup { root, port } => {
            owner::prepare_local_setup(&root, port)?;
        }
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
        Command::AccountSetupStdin { root } => {
            use std::io::IsTerminal;
            ensure!(
                !std::io::stdin().is_terminal(),
                "use private non-terminal input"
            );
            let mut input = Vec::new();
            std::io::stdin().take(8193).read_to_end(&mut input)?;
            ensure!(input.len() <= 8192, "invalid owner credentials");
            let credentials = serde_json::from_slice(&input)
                .map_err(|_| anyhow::anyhow!("invalid owner credentials"))?;
            owner::setup_account_from_input(&root, &credentials)?;
            println!("Owner account ready.");
        }
        Command::AccountChange { root } => {
            use std::io::{IsTerminal, Write};
            ensure!(
                std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
                "run account changes in a private terminal"
            );
            eprint!("New owner username: ");
            std::io::stderr().flush()?;
            let mut username = String::new();
            std::io::stdin().read_line(&mut username)?;
            let current_password = rpassword::prompt_password("Current password: ")?;
            let new_password =
                rpassword::prompt_password("New password (at least 15 characters): ")?;
            ensure!(
                new_password == rpassword::prompt_password("Repeat new password: ")?,
                "passwords do not match"
            );
            owner::change_account(
                &root,
                &owner::AccountChange {
                    current_password,
                    username: username.trim_end_matches(['\r', '\n']).to_owned(),
                    new_password,
                },
            )?;
            println!("Owner account changed. Sign in again.");
        }
        Command::SettingsShow { root, name } => {
            let paths = paths::ManagerPaths::user(&root.canonicalize()?);
            println!(
                "{}",
                serde_json::to_string_pretty(&settings::get(&paths, &name)?)?
            );
        }
        Command::SettingsSave {
            root,
            name,
            file,
            expected_revision,
            port,
        } => {
            let paths = paths::ManagerPaths::user(&root.canonicalize()?);
            let file = if file.is_absolute() {
                file
            } else {
                std::env::current_dir()?.join(file)
            };
            let text = settings::read_private(&file)?;
            let console = web::settings_console(port)?;
            settings::save(&paths, &name, &expected_revision, &text, &console)?;
            println!(
                "Settings saved. Restart Manager after fleet changes; refresh for local policy changes."
            );
        }
        Command::SettingsAddComponent {
            root,
            input,
            console_port,
        } => {
            let paths = paths::ManagerPaths::user(&root.canonicalize()?);
            settings::add_component(&paths, &input, &web::settings_console(console_port)?)?;
            println!("Component saved. Refresh inventory to observe it.");
        }
        Command::SettingsAddApplication {
            root,
            input,
            console_port,
        } => {
            let paths = paths::ManagerPaths::user(&root.canonicalize()?);
            settings::add_application(&paths, &input, &web::settings_console(console_port)?)?;
            println!("Application saved. Restart Manager after pending actions finish.");
        }
        Command::SettingsPortPlan { port } => {
            let plan = settings::port_plan(port)?;
            println!("New address: {}", plan.address);
            for (index, step) in plan.steps.iter().enumerate() {
                println!("{}. {}", index + 1, step);
            }
            println!(
                "Host-specific guide: https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/service.md#change-the-console-port"
            );
        }
        Command::Serve { root, port } => web::serve(root, port).await?,
        #[cfg(feature = "vault")]
        Command::InstallSshHelper => host_setup::receive()?,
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
                bytes.len() <= 4096
                    || matches!(
                        request,
                        node::Request::SkillstoreBackup { .. }
                            | node::Request::ProductConfig { .. }
                    ),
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
                node::Request::ProductConfig {
                    node,
                    product,
                    request,
                } => serde_json::to_string(&node::product_config::run(
                    &config, &node, product, request,
                )?)?,
                node::Request::RemoteInstall {
                    node,
                    product,
                    request,
                } => serde_json::to_string(&node::workboard_install::run_remote(
                    &config, &node, product, request,
                )?)?,
                node::Request::MessagingActivation { node, request } => serde_json::to_string(
                    &node::messaging_activation::run(&config, &node, request).await?,
                )?,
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
