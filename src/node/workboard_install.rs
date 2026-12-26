//! The opt-in Workboard package operation for the restricted SSH helper.
use super::parse_policy;
use crate::{
    messaging_artifact::{self, InstallBinding, NativeProduct, Observation, Status},
    policy_edit::RetainedPolicy,
    transport::valid_revision,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

const PRODUCT: NativeProduct = NativeProduct::Workboard;

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Status,
    Preview,
    Confirm { revision: String },
    Reconcile { revision: String },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub(crate) node: String,
    pub(crate) result: Outcome,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Outcome {
    Status {
        status: Status,
    },
    Ready {
        revision: String,
        archive_sha256: String,
        install_directory: String,
    },
    Installed {
        revision: String,
    },
    Reconciled {
        revision: String,
    },
}

impl Reply {
    pub(crate) fn valid_for(&self, node: &str, operation: &Operation) -> bool {
        self.node == node
            && match (operation, &self.result) {
                (Operation::Status, Outcome::Status { status }) => {
                    status.release == PRODUCT.version()
                        && !status.runtime_checked
                        && match status.outcome {
                            Observation::ArchiveVerified => status
                                .archive_sha256
                                .as_deref()
                                .is_some_and(messaging_artifact::is_pinned_workboard),
                            _ => status.archive_sha256.is_none() && !status.install_granted,
                        }
                }
                (
                    Operation::Preview,
                    Outcome::Ready {
                        revision,
                        archive_sha256,
                        install_directory,
                    },
                ) => {
                    valid_revision(revision)
                        && messaging_artifact::is_pinned_workboard(archive_sha256)
                        && valid_install_directory(install_directory)
                }
                (Operation::Confirm { revision }, Outcome::Installed { revision: actual }) => {
                    actual == revision && valid_revision(actual)
                }
                (Operation::Reconcile { revision }, Outcome::Reconciled { revision: actual }) => {
                    actual == revision && valid_revision(actual)
                }
                _ => false,
            }
    }
}

fn valid_install_directory(value: &str) -> bool {
    let path = Path::new(value);
    path.is_absolute()
        && path
            .components()
            .collect::<std::path::PathBuf>()
            .as_os_str()
            == path.as_os_str()
        && path.parent().is_some_and(|parent| parent != Path::new("/"))
        && !path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        && path
            .file_name()
            .is_some_and(|name| name == PRODUCT.directory())
        && !value.chars().any(char::is_control)
}

fn revision(node: &str, policy: &str, binding: &InstallBinding) -> Result<String> {
    // The binding includes the canonical install parent identity and the pinned
    // artifact digest. Nothing in this response authorizes a browser-supplied path.
    let bytes = serde_json::to_vec(&("workboard-ssh-install-v1", node, policy, binding))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(crate) fn run(file: &Path, node: &str, operation: Operation) -> Result<Reply> {
    let retained = if matches!(operation, Operation::Confirm { .. }) {
        RetainedPolicy::for_operation(file, true)?
    } else {
        RetainedPolicy::backup(file)?
    };
    let policy = parse_policy(&retained.text, node)?;
    let grant = policy.workboard_ssh_install;
    let result = match operation {
        Operation::Status => Outcome::Status {
            status: grant.as_ref().map_or_else(
                || Status::new(PRODUCT, Observation::NotEnrolled, None),
                |grant| messaging_artifact::observe(PRODUCT, grant),
            ),
        },
        Operation::Preview => {
            let grant = grant.context("SSH Workboard installation not enrolled")?;
            let binding = messaging_artifact::review_install(PRODUCT, &grant)?;
            let destination = grant.install_directory(PRODUCT);
            let install_directory = destination
                .to_str()
                .context("install directory is not UTF-8")?;
            ensure!(
                valid_install_directory(install_directory),
                "invalid install directory for review"
            );
            Outcome::Ready {
                revision: revision(node, &retained.text, &binding)?,
                archive_sha256: binding.archive_sha256,
                install_directory: install_directory.into(),
            }
        }
        Operation::Confirm { revision: expected } => {
            ensure!(
                valid_revision(&expected),
                "invalid Workboard review revision"
            );
            let grant = grant.context("SSH Workboard installation not enrolled")?;
            let binding = messaging_artifact::review_install(PRODUCT, &grant)?;
            ensure!(
                revision(node, &retained.text, &binding)? == expected,
                "SSH Workboard review is stale"
            );
            messaging_artifact::confirm_install(PRODUCT, &grant, &binding, || retained.recheck())?;
            Outcome::Installed { revision: expected }
        }
        Operation::Reconcile { revision: expected } => {
            ensure!(
                valid_revision(&expected),
                "invalid Workboard review revision"
            );
            let grant = grant.context("SSH Workboard installation not enrolled")?;
            ensure!(
                messaging_artifact::reconcile_install(PRODUCT, &grant, |binding| {
                    Ok(revision(node, &retained.text, binding)? == expected)
                })?,
                "cannot verify receipt for the reviewed Workboard destination"
            );
            Outcome::Reconciled { revision: expected }
        }
    };
    retained.recheck()?;
    Ok(Reply {
        node: node.into(),
        result,
    })
}
