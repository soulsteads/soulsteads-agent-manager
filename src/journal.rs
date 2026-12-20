mod backup;
use crate::node::Action;
use anyhow::{Result, ensure};
pub(crate) use backup::{
    AttemptResult as BackupAttemptResult, BackupClaim, BackupReceipt, Snapshot as BackupSnapshot,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashSet, path::Path};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub node: String,
    pub id: String,
    pub revision: String,
    pub action: Action,
    pub ticket: Uuid,
}
pub struct Journal {
    db: Connection,
    _guard: std::fs::File,
    failed_tickets: RefCell<HashSet<Uuid>>,
    failed_backup_attempts: RefCell<HashSet<(Uuid, Uuid)>>,
}
impl Journal {
    pub fn open(root: &Path) -> Result<Self> {
        let guard = std::fs::File::open(root)?;
        guard.try_lock()?;
        let db = Connection::open(root.join("activity.db"))?;
        db.execute_batch("PRAGMA synchronous=FULL;
 CREATE TABLE IF NOT EXISTS activity(ticket TEXT PRIMARY KEY, time INTEGER NOT NULL, node TEXT NOT NULL, id TEXT NOT NULL, revision TEXT NOT NULL, action TEXT NOT NULL, outcome TEXT NOT NULL);
 CREATE UNIQUE INDEX IF NOT EXISTS busy_node ON activity(node) WHERE outcome='pending';
 UPDATE activity SET outcome='unknown' WHERE outcome='pending';")?;
        db.execute_batch(backup::BACKUP_SCHEMA)?;
        backup::ensure_supersession_column(&db)?;
        Ok(Self {
            db,
            _guard: guard,
            failed_tickets: RefCell::default(),
            failed_backup_attempts: RefCell::default(),
        })
    }
    pub fn begin(&self, i: &Intent) -> Result<bool> {
        let action = serde_json::to_value(i.action)?;
        self.admit(
            &i.node,
            &i.id,
            &i.revision,
            action.as_str().unwrap(),
            i.ticket,
        )
    }
    pub fn begin_install(&self, node: &str, revision: &str, ticket: Uuid) -> Result<bool> {
        self.admit(
            node,
            "skillstore-install",
            revision,
            "install_skillstore",
            ticket,
        )
    }
    pub(crate) fn begin_container(
        &self,
        node: &str,
        id: &str,
        revision: &str,
        action: crate::docker::Action,
        ticket: Uuid,
    ) -> Result<bool> {
        self.admit(node, id, revision, action.receipt_action(), ticket)
    }

    pub(crate) fn container_receipt(&self, node: &str, ticket: Uuid) -> Result<Option<Value>> {
        self.reconcile_failed()?;
        Ok(self.db.query_row(
            "SELECT id,revision,action,outcome,time FROM activity
             WHERE ticket=? AND node=? AND action IN ('container_start','container_stop','container_restart')",
            params![ticket.to_string(), node], |r| Ok(json!({
                "ticket":ticket,"node":node,"id":r.get::<_,String>(0)?,
                "revision":r.get::<_,String>(1)?,"action":r.get::<_,String>(2)?,
                "outcome":r.get::<_,String>(3)?,"time":r.get::<_,i64>(4)?,
            })),
        ).optional()?)
    }

    fn admit(
        &self,
        node: &str,
        id: &str,
        revision: &str,
        action: &str,
        ticket: Uuid,
    ) -> Result<bool> {
        self.reconcile_failed()?;
        Ok(self.db.execute(
            "INSERT OR IGNORE INTO activity SELECT ?1,unixepoch(),?2,?3,?4,?5,'pending'
             WHERE NOT EXISTS (SELECT 1 FROM backup_operation WHERE ticket=?1)
               AND (?5 != 'install_skillstore' OR (
                 NOT EXISTS (SELECT 1 FROM activity WHERE node=?2 AND action='install_skillstore' AND outcome='unknown')
                 AND NOT EXISTS (SELECT 1 FROM backup_operation o JOIN backup_item i ON i.ticket=o.ticket
                                  WHERE o.node=?2 AND i.state='pending')
               ))
               AND (?5 NOT IN ('container_start','container_stop','container_restart') OR (
                 NOT EXISTS (SELECT 1 FROM activity
                             WHERE node=?2 AND id=?3 AND revision=?4 AND action=?5 AND outcome='unknown')
               ))",
            params![ticket.to_string(),node,id,revision,action],
        )? == 1)
    }
    pub fn latest_install(&self, node: &str) -> Result<Option<Value>> {
        self.reconcile_failed()?;
        Ok(self.db.query_row(
            "SELECT ticket,outcome FROM activity WHERE node=? AND action='install_skillstore' ORDER BY rowid DESC LIMIT 1",
            [node], |r| Ok(json!({"ticket":r.get::<_,String>(0)?,"outcome":r.get::<_,String>(1)?})),
        ).optional()?)
    }
    pub fn verify_install(&self, node: &str, ticket: Uuid) -> Result<()> {
        self.db.execute(
            "UPDATE activity SET outcome='verified' WHERE node=? AND ticket=? AND action='install_skillstore' AND outcome IN ('pending','unknown')",
            params![node,ticket.to_string()],
        )?;
        Ok(())
    }
    pub fn finish(&self, ticket: Uuid, outcome: &Value) -> Result<()> {
        let updated = self.db.execute(
            "UPDATE activity SET outcome=CASE WHEN outcome='pending' THEN ? ELSE outcome END
             WHERE ticket=? AND (outcome='pending' OR (action='install_skillstore' AND outcome='verified'))",
            params![outcome.as_str(), ticket.to_string()],
        );
        if !matches!(&updated, Ok(1)) {
            self.failed_tickets.borrow_mut().insert(ticket);
        }
        ensure!(updated? == 1, "missing receipt");
        Ok(())
    }

    pub fn cancel_before_dispatch(&self, ticket: Uuid) -> Result<()> {
        let updated = self.db.execute(
            "DELETE FROM activity WHERE ticket=? AND outcome='pending'",
            [ticket.to_string()],
        );
        if !matches!(&updated, Ok(1)) {
            self.failed_tickets.borrow_mut().insert(ticket);
        }
        ensure!(updated? == 1, "missing pending receipt");
        Ok(())
    }
    fn reconcile_failed(&self) -> Result<()> {
        let mut failed = self.failed_tickets.borrow_mut();
        if failed.is_empty() {
            return Ok(());
        }
        // Only failed finalizations are uncertain; other pending actions may still be running.
        let tx = self.db.unchecked_transaction()?;
        for ticket in failed.iter() {
            tx.execute(
                "UPDATE activity SET outcome='unknown' WHERE ticket=? AND outcome='pending'",
                [ticket.to_string()],
            )?;
        }
        tx.commit()?;
        failed.clear();
        Ok(())
    }
    pub fn history(&self) -> Result<Vec<Value>> {
        self.reconcile_failed()?;
        self.reconcile_failed_backups()?;
        let mut stmt = self.db.prepare(
            "SELECT ticket,time,node,id,action,outcome,revision,root,profile,destination,transport_kind FROM (
                SELECT ticket,time,node,id,action,outcome,revision,NULL AS root,NULL AS profile,
                    NULL AS destination,NULL AS transport_kind,0 AS family,rowid AS sequence FROM activity
                UNION ALL
                SELECT o.ticket,o.time,o.node,o.root || '.' || o.profile,'skillstore_backup',
                    CASE WHEN SUM(i.state='pending') > 0 THEN 'pending'
                         WHEN SUM(i.state='unconfirmed' AND i.superseded_by IS NULL) > 0 THEN 'unknown'
                         WHEN SUM(i.superseded_by IS NOT NULL) = COUNT(*) THEN 'superseded'
                         WHEN SUM(i.state='refused') = COUNT(*) THEN 'refused'
                         WHEN SUM(i.state='verified') = COUNT(*) THEN 'verified'
                         WHEN SUM(i.state='verified' OR i.superseded_by IS NOT NULL) = COUNT(*) THEN 'complete'
                         ELSE 'failed' END,
                    '',o.root,o.profile,o.destination,o.transport_kind,1,o.rowid
                FROM backup_operation o JOIN backup_item i ON i.ticket=o.ticket GROUP BY o.ticket
             ) ORDER BY time DESC,family DESC,sequence DESC LIMIT 200",
        )?;
        let rows = stmt.query_map([], backup::activity_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_pending_receipt_recovers_as_unknown_without_replay() {
        use crate::docker::Action;
        let root = tempfile::tempdir().unwrap();
        let ticket = Uuid::from_u128(19);
        let retry = Uuid::from_u128(20);
        let id = "a".repeat(64);
        let revision = "b".repeat(64);
        {
            let journal = Journal::open(root.path()).unwrap();
            assert!(
                journal
                    .begin_container("local", &id, &revision, Action::Start, ticket)
                    .unwrap()
            );
            assert!(
                !journal
                    .begin_container("local", &id, &revision, Action::Stop, retry)
                    .unwrap()
            );
            assert_eq!(
                journal.container_receipt("local", ticket).unwrap().unwrap()["outcome"],
                "pending"
            );
        }
        let journal = Journal::open(root.path()).unwrap();
        assert!(journal.container_receipt("ssh", ticket).unwrap().is_none());
        let receipt = journal.container_receipt("local", ticket).unwrap().unwrap();
        assert_eq!(receipt["outcome"], "unknown");
        assert_eq!(receipt["id"], id);
        assert_eq!(receipt["revision"], revision);
        assert_eq!(receipt["action"], "container_start");
        assert!(
            !journal
                .begin_container("local", &id, &revision, Action::Start, retry)
                .unwrap()
        );
        assert!(
            !journal
                .begin_container("local", &id, &"c".repeat(64), Action::Start, ticket)
                .unwrap()
        );
        assert!(
            journal
                .begin_container("local", &id, &"c".repeat(64), Action::Start, retry)
                .unwrap()
        );
    }

    #[test]
    fn cancellation_before_dispatch_removes_only_the_new_pending_receipt() {
        let root = tempfile::tempdir().unwrap();
        let journal = Journal::open(root.path()).unwrap();
        let pending = Uuid::from_u128(11);
        let confirmed = Uuid::from_u128(12);
        let revision = "a".repeat(64);
        assert!(
            journal
                .begin_install("pending", &revision, pending)
                .unwrap()
        );
        assert!(
            journal
                .begin_install("confirmed", &revision, confirmed)
                .unwrap()
        );
        journal.verify_install("confirmed", confirmed).unwrap();
        journal.cancel_before_dispatch(pending).unwrap();
        assert!(journal.cancel_before_dispatch(confirmed).is_err());
        let retained = journal.history().unwrap();
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0]["ticket"], confirmed.to_string());
        assert_eq!(retained[0]["outcome"], "verified");
    }

    #[test]
    fn install_unknown_requires_exact_owner_readback_and_no_replay() {
        let root = tempfile::tempdir().unwrap();
        let ticket = Uuid::from_u128(7);
        let later = Uuid::from_u128(8);
        let revision = "a".repeat(64);
        {
            let j = Journal::open(root.path()).unwrap();
            assert!(j.begin_install("node", &revision, ticket).unwrap());
            assert!(!j.begin_install("node", &revision, later).unwrap());
        }
        let j = Journal::open(root.path()).unwrap();
        assert_eq!(
            j.latest_install("node").unwrap().unwrap()["outcome"],
            "unknown"
        );
        assert!(!j.begin_install("node", &revision, later).unwrap());
        j.verify_install("different-node", ticket).unwrap();
        assert!(!j.begin_install("node", &revision, later).unwrap());
        j.verify_install("node", ticket).unwrap();
        assert_eq!(
            j.latest_install("node").unwrap().unwrap()["outcome"],
            "verified"
        );
        assert!(!j.begin_install("node", &revision, ticket).unwrap());
        assert!(j.begin_install("node", &revision, later).unwrap());
        j.verify_install("node", later).unwrap();
        j.finish(later, &json!("unknown")).unwrap();
        assert_eq!(
            j.latest_install("node").unwrap().unwrap()["outcome"],
            "verified"
        );
    }

    #[test]
    fn failed_receipts_recover_without_replay_or_clearing_active_receipts() {
        for recover_on_history in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let journal = Journal::open(root.path()).unwrap();
            let intent = |node: &str, ticket| Intent {
                node: node.into(),
                id: "service".into(),
                revision: "a".repeat(64),
                action: Action::Restart,
                ticket: Uuid::from_u128(ticket),
            };
            let failed = intent("node-a", 1);
            let active = intent("node-b", 2);
            let next = intent("node-a", 3);
            assert!(journal.begin(&failed).unwrap());
            assert!(journal.begin(&active).unwrap());

            journal
                .db
                .execute_batch(
                    "CREATE TRIGGER fail_receipt BEFORE UPDATE OF outcome ON activity
                 WHEN OLD.outcome = 'pending'
                 BEGIN SELECT RAISE(ABORT, 'receipt write unavailable'); END;",
                )
                .unwrap();
            let error = journal.finish(failed.ticket, &json!("passed")).unwrap_err();
            assert_eq!(error.to_string(), "receipt write unavailable");
            // Give reconciliation a chance to fail before recovery as well.
            drop(journal.history());
            journal
                .db
                .execute_batch("DROP TRIGGER fail_receipt")
                .unwrap();

            if !recover_on_history {
                assert!(journal.begin(&next).unwrap(), "begin must free the node");
            }
            let history = journal.history().unwrap();
            let outcome = |i: &Intent| {
                &history
                    .iter()
                    .find(|row| row["ticket"] == i.ticket.to_string())
                    .unwrap()["outcome"]
            };
            assert_eq!(
                outcome(&failed),
                "unknown",
                "history must reconcile the failed receipt"
            );
            assert_eq!(
                outcome(&active),
                "pending",
                "active receipt must stay pending"
            );
            if recover_on_history {
                assert!(journal.begin(&next).unwrap());
            }
            journal.finish(next.ticket, &json!("passed")).unwrap();
            assert!(
                !journal.begin(&failed).unwrap(),
                "the original ticket must not replay"
            );
            journal.finish(active.ticket, &json!("passed")).unwrap();
        }
    }
}
