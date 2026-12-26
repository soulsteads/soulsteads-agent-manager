use super::{Access, Machine, ManagerPaths, NodeFailed, NodeReplyTooLarge, Request, SshRefusal};
use crate::docker::{Action, Operation, Outcome, Reply, Report, Response, Status};
use anyhow::{Result, ensure};
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

impl Machine {
    pub(crate) async fn containers(&self, paths: &ManagerPaths, access: Access<'_>) -> Report {
        let request = Request::Docker {
            node: self.id.clone(),
            request: Operation::Inventory {},
        };
        let budget = Duration::from_secs(if self.ssh.is_some() { 20 } else { 14 });
        let status = match self.exchange(paths, access, request, budget).await {
            Ok(bytes) => match serde_json::from_slice::<Reply>(&bytes) {
                Ok(Reply {
                    node,
                    response: Response::Inventory { report },
                }) if node == self.id && report.valid() => return report,
                _ => Status::Malformed,
            },
            Err(error) if error.is::<SshRefusal>() => Status::AccessRequired,
            Err(error) if error.is::<NodeReplyTooLarge>() => Status::Malformed,
            Err(error) if error.is::<NodeFailed>() => {
                // An older helper rejects the new request. Check whether its existing protocol answers.
                let probe = self.call(
                    paths,
                    access,
                    Request::Inventory {
                        node: self.id.clone(),
                    },
                );
                match timeout(Duration::from_secs(7), probe).await {
                    Ok(Ok(_)) => Status::IncompatibleHelper,
                    _ => Status::Unavailable,
                }
            }
            Err(_) => Status::Unavailable,
        };
        Report::unavailable(status)
    }

    pub(crate) async fn act_container(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        id: String,
        revision: String,
        action: Action,
        ticket: Uuid,
    ) -> Result<Outcome> {
        let request = Request::Docker {
            node: self.id.clone(),
            request: Operation::Act {
                id: id.clone(),
                revision,
                action,
                ticket,
            },
        };
        let bytes = self
            .exchange(paths, access, request, Duration::from_secs(43))
            .await?;
        let Reply { node, response } = serde_json::from_slice(&bytes)?;
        ensure!(node == self.id, "wrong Docker reply owner");
        match response {
            Response::Action {
                id: returned_id,
                action: returned_action,
                ticket: returned_ticket,
                outcome,
            } if returned_id == id && returned_action == action && returned_ticket == ticket => {
                Ok(outcome)
            }
            _ => anyhow::bail!("wrong Docker action reply"),
        }
    }
}
