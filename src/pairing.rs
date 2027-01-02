//! Copyable, non-executing instructions for an owner-controlled SSH helper.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Deserialize, clap::Args)]
#[serde(deny_unknown_fields)]
pub(crate) struct Input {
    /// Machine ID to use in Manager and on the remote helper.
    pub node: String,
    /// Absolute path to the installed Manager executable on the remote host.
    #[arg(long)]
    pub helper: String,
    /// Absolute path for a new private node policy on the remote host.
    #[arg(long)]
    pub policy: String,
}
#[derive(Serialize)]
pub(crate) struct Plan {
    pub text: String,
}
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn safe_path(value: &str) -> bool {
    let path = Path::new(value);
    !value.is_empty()
        && value.len() <= 1024
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"' | '\\' | '$' | '`' | '%'))
        && path.is_absolute()
        && path.file_name().is_some()
        && path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
}
pub(crate) fn plan(input: &Input) -> Result<Plan> {
    ensure!(crate::node::valid(&input.node), "use a valid machine ID");
    ensure!(
        safe_path(&input.helper) && safe_path(&input.policy) && input.helper != input.policy,
        "use distinct absolute physical helper and policy paths without quotes, backslashes, dollar signs, backticks, percent signs or control characters"
    );
    let helper = shell_quote(&input.helper);
    let policy = shell_quote(&input.policy);
    let node = shell_quote(&input.node);
    let policy_text = format!("id = \"{}\"", input.node);
    let request = format!(r#"{{"op":"inventory","node":"{}"}}"#, input.node);
    let forced = format!("{helper} node {policy}")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    Ok(Plan {
        text: format!(
            "On the remote host, install the matching Manager helper and create an owner-only parent directory for the policy. The following command creates a new empty policy and refuses to overwrite an existing file:\n\n(umask 077; set -C; printf '%s\\n' {} > {policy})\n\nValidate it and test the helper locally:\n\n{helper} check-policy {node} {policy}\nprintf '%s\\n' {} | {helper} node {policy}\n\nAuthorize only the dedicated SSH public key on that host by adding this one line to the owning account's authorized_keys (replace SSH_PUBLIC_KEY with the complete public key):\n\nrestrict,command=\"{forced}\" SSH_PUBLIC_KEY\n\nFrom the host's trusted console, obtain the SSH daemon's actual host public key and verify its fingerprint out of band. For a default Ed25519 host key, run:\n\ncat /etc/ssh/ssh_host_ed25519_key.pub\nssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub\n\nConfirm the daemon really uses that key before entering it. In Manager, unlock Vault, save the machine with that verified key, then approve the dedicated login key binding. Saving the machine does not connect to it. Add observations and product-specific install grants only after the host owner reviews them.",
            shell_quote(&policy_text),
            shell_quote(&request)
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quotes_paths_and_rejects_unsafe_identity() -> Result<()> {
        let output = plan(&Input {
            node: "lab".into(),
            helper: "/home/a b/manager".into(),
            policy: "/home/a b/node.toml".into(),
        })?;
        assert!(output.text.contains("'/home/a b/manager'"));
        assert!(output.text.contains("set -C"));
        assert!(output.text.contains("restrict,command=\""));
        assert!(
            plan(&Input {
                node: "bad;id".into(),
                helper: "/bin/x".into(),
                policy: "/tmp/y".into()
            })
            .is_err()
        );
        assert!(
            plan(&Input {
                node: "lab".into(),
                helper: "/bin/x".into(),
                policy: "/tmp/../y".into()
            })
            .is_err()
        );
        assert!(
            plan(&Input {
                node: "lab".into(),
                helper: "/bin/x".into(),
                policy: "/tmp/it's-unsafe".into()
            })
            .is_err()
        );
        Ok(())
    }
}
