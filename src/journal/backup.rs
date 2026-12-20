use super::Journal;
use crate::skillstore_backup::{Candidate, ItemResult, Revision, Status, Target, valid_selection};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

pub(super) const BACKUP_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS backup_operation(
    ticket TEXT PRIMARY KEY,
    time INTEGER NOT NULL,
    node TEXT NOT NULL,
    root TEXT NOT NULL,
    profile TEXT NOT NULL,
    destination TEXT NOT NULL,
    transport TEXT NOT NULL,
    transport_kind TEXT NOT NULL CHECK (transport_kind IN ('local','ssh')),
    binding TEXT NOT NULL,
    source TEXT NOT NULL,
    scope TEXT NOT NULL,
    readback_generation INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS backup_item(
    ticket TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    candidate TEXT NOT NULL,
    state TEXT NOT NULL,
    result TEXT NOT NULL,
    PRIMARY KEY(ticket,ordinal),
    UNIQUE(ticket,candidate)
);
CREATE TABLE IF NOT EXISTS backup_attempt(
    attempt TEXT PRIMARY KEY,
    review TEXT NOT NULL UNIQUE,
    ticket TEXT NOT NULL,
    time INTEGER NOT NULL,
    state TEXT NOT NULL,
    selection TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS backup_target
    ON backup_operation(node,root,profile,destination);
CREATE INDEX IF NOT EXISTS backup_attempt_ticket ON backup_attempt(ticket);
UPDATE backup_item SET state='unconfirmed',
    result=json_set(result,'$.status','unconfirmed','$.initial_revision',NULL,'$.head_revision',NULL)
    WHERE state='pending';
UPDATE backup_attempt SET state='unconfirmed' WHERE state='pending';
";

pub(super) fn ensure_supersession_column(db: &rusqlite::Connection) -> Result<()> {
    let present = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('backup_item') WHERE name='superseded_by')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !present {
        db.execute("ALTER TABLE backup_item ADD COLUMN superseded_by TEXT", [])?;
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct BackupClaim {
    pub(crate) ticket: Uuid,
    pub(crate) node: String,
    pub(crate) target: Target,
    pub(crate) transport: String,
    pub(crate) transport_kind: String,
    pub(crate) revision: Revision,
}

pub(crate) struct Snapshot {
    pub(crate) claim: BackupClaim,
    pub(crate) items: Vec<ItemResult>,
    pub(crate) readback_generation: i64,
    last_attempt: Uuid,
    superseded: HashMap<String, Uuid>,
}

#[derive(Serialize)]
pub(crate) struct BackupReceipt {
    ticket: Uuid,
    node: String,
    root: String,
    profile: String,
    destination: String,
    status: &'static str,
    transport: String,
    items: Vec<ReceiptItem>,
    can_review_again: bool,
    last_attempt: Uuid,
}

#[derive(Serialize)]
struct ReceiptItem {
    #[serde(flatten)]
    result: ItemResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    superseded_by: Option<Uuid>,
}

impl Snapshot {
    pub(crate) fn pending(&self) -> bool {
        self.items.iter().any(|item| item.status == Status::Pending)
    }

    pub(crate) fn unresolved(&self) -> impl Iterator<Item = &ItemResult> {
        self.items.iter().filter(|item| {
            item.status == Status::Unconfirmed && !self.superseded.contains_key(&item.candidate_id)
        })
    }

    pub(crate) fn verified_absent(&self) -> impl Iterator<Item = &ItemResult> {
        self.unresolved().filter(|item| item.verified_absent())
    }

    pub(crate) fn can_review_again(&self) -> bool {
        !self.pending() && self.readback_generation > 0 && self.verified_absent().next().is_some()
    }

    pub(crate) fn receipt(self) -> BackupReceipt {
        let can_review_again = self.can_review_again();
        let status = if self.pending() {
            "pending"
        } else if self.unresolved().next().is_some() {
            "unconfirmed"
        } else if self.superseded.len() == self.items.len() {
            "superseded"
        } else if self.items.iter().all(|item| item.status == Status::Refused) {
            "refused"
        } else {
            "complete"
        };
        BackupReceipt {
            ticket: self.claim.ticket,
            node: self.claim.node,
            root: self.claim.target.profile.root,
            profile: self.claim.target.profile.profile,
            destination: self.claim.target.destination,
            status,
            transport: self.claim.transport_kind,
            items: self
                .items
                .into_iter()
                .map(|result| ReceiptItem {
                    superseded_by: self.superseded.get(&result.candidate_id).copied(),
                    result,
                })
                .collect(),
            can_review_again,
            last_attempt: self.last_attempt,
        }
    }
}

pub(crate) enum AttemptResult {
    Known(Vec<ItemResult>),
    Refused,
    Unknown,
}

fn item_state(result: &ItemResult) -> &'static str {
    match result.status {
        Status::Pending => "pending",
        Status::Unconfirmed => "unconfirmed",
        Status::Refused => "refused",
        status if status.covered() => "verified",
        _ => "failed",
    }
}

fn write_item(tx: &Transaction<'_>, ticket: Uuid, item: &ItemResult, before: &str) -> Result<()> {
    ensure!(
        tx.execute(
            "UPDATE backup_item SET state=?, result=? WHERE ticket=? AND candidate=? AND state=?",
            params![
                item_state(item),
                serde_json::to_string(item)?,
                ticket.to_string(),
                item.candidate_id,
                before
            ],
        )? == 1,
        "backup item changed before transition"
    );
    Ok(())
}

impl Journal {
    pub(crate) fn begin_backup(
        &self,
        claim: &BackupClaim,
        review: Uuid,
        selected: &[Candidate],
    ) -> Result<bool> {
        ensure!(valid_selection(selected), "invalid backup admission");
        self.reconcile_failed_backups()?;
        let ticket = claim.ticket.to_string();
        let target = &claim.target;
        let revision = &claim.revision;
        let tx = self.db.unchecked_transaction()?;
        let Some(replaced) = competing_items(&tx, claim, selected, false)? else {
            return Ok(false);
        };
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO backup_operation
                (ticket,time,node,root,profile,destination,transport,transport_kind,binding,source,scope)
             SELECT ?,unixepoch(),?,?,?,?,?,?,?,?,?
             WHERE NOT EXISTS (SELECT 1 FROM activity WHERE ticket=?)
               AND NOT EXISTS (SELECT 1 FROM backup_attempt WHERE attempt=? OR review=?)
               AND NOT EXISTS (SELECT 1 FROM activity
                   WHERE node=? AND action='install_skillstore' AND outcome IN ('pending','unknown'))",
            params![ticket, claim.node, target.profile.root, target.profile.profile, target.destination,
                claim.transport, claim.transport_kind, revision.binding, revision.source, revision.scope,
                ticket, ticket, review.to_string(), claim.node],
        )? == 1;
        if !inserted {
            return Ok(false);
        }
        for (prior_ticket, candidate) in replaced {
            ensure!(
                tx.execute(
                    "UPDATE backup_item SET superseded_by=?
                     WHERE ticket=? AND candidate=? AND state='unconfirmed' AND superseded_by IS NULL",
                    params![ticket, prior_ticket, candidate],
                )? == 1,
                "backup item changed before supersession"
            );
            tx.execute(
                "UPDATE backup_operation SET readback_generation=readback_generation+1 WHERE ticket=?",
                [prior_ticket],
            )?;
        }
        for (ordinal, candidate) in selected.iter().enumerate() {
            let item = ItemResult::with_status(candidate.clone(), Status::Pending);
            tx.execute(
                "INSERT INTO backup_item (ticket,ordinal,candidate,state,result) VALUES(?,?,?,'pending',?)",
                params![
                    ticket,
                    ordinal as i64,
                    candidate.candidate_id,
                    serde_json::to_string(&item)?
                ],
            )?;
        }
        append_attempt(&tx, claim.ticket, claim.ticket, review, selected)?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn reapprove_backup(
        &self,
        previous: &Snapshot,
        review: Uuid,
        attempt: Uuid,
        selection: &[Candidate],
    ) -> Result<bool> {
        ensure!(valid_selection(selection), "invalid backup reapproval");
        self.reconcile_failed_backups()?;
        let ticket = previous.claim.ticket;
        let tx = self.db.unchecked_transaction()?;
        let current = self
            .backup_snapshot(ticket)?
            .ok_or_else(|| anyhow::anyhow!("backup receipt missing"))?;
        if !current.can_review_again()
            || previous.readback_generation != current.readback_generation
            || current
                .verified_absent()
                .map(ItemResult::candidate)
                .ne(selection.iter().cloned())
            || competing_items(&tx, &current.claim, selection, true)?.is_none()
            || tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM backup_attempt WHERE attempt=? OR review=?)
                     OR EXISTS(SELECT 1 FROM backup_operation WHERE ticket=?)
                     OR EXISTS(SELECT 1 FROM activity WHERE ticket=?)
                     OR EXISTS(SELECT 1 FROM activity WHERE node=? AND action='install_skillstore'
                         AND outcome IN ('pending','unknown'))",
                params![
                    attempt.to_string(),
                    review.to_string(),
                    attempt.to_string(),
                    attempt.to_string(),
                    current.claim.node
                ],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(false);
        }
        for candidate in selection {
            let item = ItemResult::with_status(candidate.clone(), Status::Pending);
            write_item(&tx, ticket, &item, "unconfirmed")?;
        }
        append_attempt(&tx, ticket, attempt, review, selection)?;
        tx.execute(
            "UPDATE backup_operation SET readback_generation=readback_generation+1 WHERE ticket=?",
            [ticket.to_string()],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn finish_backup(
        &self,
        ticket: Uuid,
        attempt: Uuid,
        result: AttemptResult,
    ) -> Result<()> {
        self.failed_backup_attempts
            .borrow_mut()
            .insert((ticket, attempt));
        let tx = self.db.unchecked_transaction()?;
        finish(&tx, ticket, attempt, result)?;
        tx.commit()?;
        self.failed_backup_attempts
            .borrow_mut()
            .remove(&(ticket, attempt));
        Ok(())
    }

    pub(super) fn reconcile_failed_backups(&self) -> Result<()> {
        let mut failed = self.failed_backup_attempts.borrow_mut();
        if failed.is_empty() {
            return Ok(());
        }
        let tx = self.db.unchecked_transaction()?;
        for (ticket, attempt) in failed.iter() {
            finish(&tx, *ticket, *attempt, AttemptResult::Unknown)?;
        }
        tx.commit()?;
        failed.clear();
        Ok(())
    }

    pub(crate) fn backup_snapshot(&self, ticket: Uuid) -> Result<Option<Snapshot>> {
        self.reconcile_failed_backups()?;
        let claim = self.db.query_row(
            "SELECT node,root,profile,destination,transport,transport_kind,binding,source,scope,readback_generation
             FROM backup_operation WHERE ticket=?",
            [ticket.to_string()], |row| {
                Ok((
                    BackupClaim {
                        ticket,
                        node: row.get(0)?,
                        target: Target {
                            profile: crate::skillstore_backup::Profile { root: row.get(1)?, profile: row.get(2)? },
                            destination: row.get(3)?,
                        },
                        transport: row.get(4)?,
                        transport_kind: row.get(5)?,
                        revision: Revision { binding: row.get(6)?, source: row.get(7)?, scope: row.get(8)? },
                    },
                    row.get(9)?,
                ))
            },
        ).optional()?;
        let Some((claim, readback_generation)) = claim else {
            return Ok(None);
        };
        let mut stmt = self.db.prepare(
            "SELECT result,superseded_by FROM backup_item WHERE ticket=? ORDER BY ordinal",
        )?;
        let rows = stmt.query_map([ticket.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        let mut items = Vec::new();
        let mut superseded = HashMap::new();
        for row in rows {
            let (item, successor) = row?;
            let item: ItemResult = serde_json::from_str(&item)?;
            if let Some(successor) = successor {
                superseded.insert(item.candidate_id.clone(), Uuid::parse_str(&successor)?);
            }
            items.push(item);
        }
        let last_attempt: String = self.db.query_row(
            "SELECT attempt FROM backup_attempt WHERE ticket=? ORDER BY rowid DESC LIMIT 1",
            [ticket.to_string()],
            |row| row.get(0),
        )?;
        Ok(Some(Snapshot {
            claim,
            items,
            readback_generation,
            last_attempt: Uuid::parse_str(&last_attempt)?,
            superseded,
        }))
    }

    pub(crate) fn check_backup(&self, before: &Snapshot, results: &[ItemResult]) -> Result<()> {
        self.reconcile_failed_backups()?;
        let ticket = before.claim.ticket;
        let tx = self.db.unchecked_transaction()?;
        let current = self
            .backup_snapshot(ticket)?
            .ok_or_else(|| anyhow::anyhow!("backup receipt missing"))?;
        if current.pending() || current.readback_generation != before.readback_generation {
            return Ok(());
        }
        ensure!(
            current.unresolved().count() == results.len(),
            "incomplete readback receipt"
        );
        for (known, fresh) in current.unresolved().zip(results) {
            ensure!(
                known.candidate() == fresh.candidate(),
                "wrong readback receipt"
            );
            let mut item = fresh.clone();
            if !item.status.covered() && item.status != Status::Conflict && !item.verified_absent()
            {
                item = ItemResult::with_status(item.candidate(), Status::Unconfirmed);
            }
            write_item(&tx, ticket, &item, "unconfirmed")?;
        }
        tx.execute(
            "UPDATE backup_operation SET readback_generation=readback_generation+1 WHERE ticket=?",
            [ticket.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn invalidate_backup_check(&self, before: &Snapshot) -> Result<()> {
        self.reconcile_failed_backups()?;
        let ticket = before.claim.ticket.to_string();
        let tx = self.db.unchecked_transaction()?;
        let generation = tx.query_row(
            "SELECT readback_generation FROM backup_operation WHERE ticket=?",
            [&ticket],
            |row| row.get::<_, i64>(0),
        )?;
        if generation == before.readback_generation {
            tx.execute(
                "UPDATE backup_item SET result=json_set(result,'$.head_revision',NULL)
                 WHERE ticket=? AND state='unconfirmed' AND superseded_by IS NULL",
                [&ticket],
            )?;
            tx.execute(
                "UPDATE backup_operation SET readback_generation=readback_generation+1 WHERE ticket=?",
                [&ticket],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

// The transaction serializes the actual admission. A verified-absent row is
// dormant until an explicit retry or a changed same-name replacement wins.
fn competing_items(
    tx: &Transaction<'_>,
    claim: &BackupClaim,
    selected: &[Candidate],
    reapproval: bool,
) -> Result<Option<Vec<(String, String)>>> {
    let mut stmt = tx.prepare(
        "SELECT o.ticket,o.transport,o.binding,o.source,o.scope,o.readback_generation,i.result
         FROM backup_operation o JOIN backup_item i ON i.ticket=o.ticket
         WHERE o.node=? AND o.root=? AND o.profile=? AND o.destination=? AND o.ticket<>?
           AND i.state IN ('pending','unconfirmed') AND i.superseded_by IS NULL",
    )?;
    let mut rows = stmt.query(params![
        claim.node,
        claim.target.profile.root,
        claim.target.profile.profile,
        claim.target.destination,
        claim.ticket.to_string()
    ])?;
    let mut replaced = Vec::new();
    while let Some(row) = rows.next()? {
        let item: ItemResult = serde_json::from_str(&row.get::<_, String>(6)?)?;
        let same_binding = row.get_ref(1)?.as_str()? == claim.transport
            && row.get_ref(2)?.as_str()? == claim.revision.binding
            && row.get_ref(3)?.as_str()? == claim.revision.source
            && row.get_ref(4)?.as_str()? == claim.revision.scope;
        if !item.verified_absent() || row.get::<_, i64>(5)? <= 0 || !same_binding {
            return Ok(None);
        }
        if let Some(next) = selected.iter().find(|next| next.name == item.name) {
            if reapproval || next.digest == item.digest {
                return Ok(None);
            }
            replaced.push((row.get(0)?, item.candidate_id));
        }
    }
    Ok(Some(replaced))
}

fn append_attempt(
    tx: &Transaction<'_>,
    ticket: Uuid,
    attempt: Uuid,
    review: Uuid,
    selected: &[Candidate],
) -> Result<()> {
    tx.execute(
        "INSERT INTO backup_attempt VALUES(?,?,?,unixepoch(),'pending',?)",
        params![
            attempt.to_string(),
            review.to_string(),
            ticket.to_string(),
            serde_json::to_string(selected)?
        ],
    )?;
    Ok(())
}

fn finish(tx: &Transaction<'_>, ticket: Uuid, attempt: Uuid, result: AttemptResult) -> Result<()> {
    let selection = tx
        .query_row(
            "SELECT selection FROM backup_attempt WHERE attempt=? AND ticket=? AND state='pending'",
            params![attempt.to_string(), ticket.to_string()],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(selection) = selection else {
        return Ok(());
    };
    let selected: Vec<Candidate> = serde_json::from_str(&selection)?;
    let (outcome, items) = match result {
        AttemptResult::Known(mut items) => {
            ensure!(
                items
                    .iter()
                    .map(ItemResult::candidate)
                    .eq(selected.into_iter()),
                "wrong confirmation receipt"
            );
            for item in &mut items {
                if item.verified_absent() {
                    // Absence grants reapproval only when observed in a separate readback.
                    item.head_revision = None;
                }
            }
            let outcome = if items.iter().any(|item| item.status == Status::Unconfirmed) {
                "unconfirmed"
            } else {
                "complete"
            };
            (outcome, items)
        }
        AttemptResult::Refused if attempt == ticket => (
            "refused",
            selected
                .into_iter()
                .map(|item| ItemResult::with_status(item, Status::Refused))
                .collect(),
        ),
        AttemptResult::Refused | AttemptResult::Unknown => (
            "unconfirmed",
            selected
                .into_iter()
                .map(|item| ItemResult::with_status(item, Status::Unconfirmed))
                .collect(),
        ),
    };
    for item in &items {
        write_item(tx, ticket, item, "pending")?;
    }
    tx.execute(
        "UPDATE backup_attempt SET state=? WHERE attempt=?",
        params![outcome, attempt.to_string()],
    )?;
    Ok(())
}

pub(super) fn activity_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let mut value = serde_json::json!({
        "ticket": row.get::<_, String>(0)?,
        "time": row.get::<_, i64>(1)?,
        "node": row.get::<_, String>(2)?,
        "id": row.get::<_, String>(3)?,
        "action": row.get::<_, String>(4)?,
        "outcome": row.get::<_, String>(5)?,
        "revision": row.get::<_, String>(6)?,
    });
    if let Some(root) = row.get::<_, Option<String>>(7)? {
        value["backup"] = serde_json::json!({
            "root": root,
            "profile": row.get::<_, String>(8)?,
            "destination": row.get::<_, String>(9)?,
            "transport": row.get::<_, String>(10)?,
        });
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skillstore_backup::Profile;

    fn claim(ticket: Uuid) -> BackupClaim {
        BackupClaim {
            ticket,
            node: "node".into(),
            target: Target {
                profile: Profile {
                    root: "user".into(),
                    profile: "atlas".into(),
                },
                destination: "archive".into(),
            },
            transport: "a".repeat(64),
            transport_kind: "local".into(),
            revision: Revision {
                binding: "b".repeat(64),
                source: "c".repeat(64),
                scope: "d".repeat(64),
            },
        }
    }

    fn candidate(id: char, name: &str, byte: char) -> Candidate {
        Candidate {
            candidate_id: id.to_string().repeat(64),
            name: name.into(),
            digest: format!("sha256:{}", byte.to_string().repeat(64)),
        }
    }

    fn absent(item: Candidate) -> ItemResult {
        let mut item = ItemResult::with_status(item, Status::Unconfirmed);
        item.head_revision = Some(0);
        item
    }

    #[test]
    fn archived_absence_survives_interruption_before_the_replacement_dispatch() {
        let root = tempfile::tempdir().unwrap();
        let original = claim(Uuid::new_v4());
        let replacement = claim(Uuid::new_v4());
        let unchanged = candidate('1', "unchanged", 'a');
        let previous = candidate('2', "replacement", 'b');
        let changed = candidate('2', "replacement", 'c');
        let original_review = Uuid::new_v4();
        let replacement_review = Uuid::new_v4();
        let journal = Journal::open(root.path()).unwrap();
        assert!(
            journal
                .begin_backup(
                    &original,
                    original_review,
                    &[unchanged.clone(), previous.clone()]
                )
                .unwrap()
        );
        journal
            .finish_backup(original.ticket, original.ticket, AttemptResult::Unknown)
            .unwrap();
        let unknown = journal.backup_snapshot(original.ticket).unwrap().unwrap();
        assert!(
            !journal
                .begin_backup(
                    &replacement,
                    replacement_review,
                    std::slice::from_ref(&changed)
                )
                .unwrap()
        );
        journal
            .check_backup(
                &unknown,
                &[absent(unchanged.clone()), absent(previous.clone())],
            )
            .unwrap();
        let old_check = journal.backup_snapshot(original.ticket).unwrap().unwrap();
        assert!(
            journal
                .begin_backup(
                    &replacement,
                    replacement_review,
                    std::slice::from_ref(&changed)
                )
                .unwrap()
        );
        drop(journal);

        let journal = Journal::open(root.path()).unwrap();
        let recovered = journal
            .backup_snapshot(replacement.ticket)
            .unwrap()
            .unwrap();
        assert_eq!(recovered.items[0].status, Status::Unconfirmed);
        assert!(!recovered.can_review_again());
        let archive = journal.backup_snapshot(original.ticket).unwrap().unwrap();
        assert_eq!(
            archive.superseded[&previous.candidate_id],
            replacement.ticket
        );
        assert_eq!(archive.items[1].candidate(), previous);
        assert_eq!(archive.items[1].head_revision, Some(0));
        assert_eq!(
            archive
                .verified_absent()
                .map(ItemResult::candidate)
                .collect::<Vec<_>>(),
            std::slice::from_ref(&unchanged)
        );
        assert!(
            !journal
                .reapprove_backup(
                    &archive,
                    Uuid::new_v4(),
                    Uuid::new_v4(),
                    std::slice::from_ref(&unchanged)
                )
                .unwrap()
        );
        assert!(
            !journal
                .begin_backup(&replacement, Uuid::new_v4(), std::slice::from_ref(&changed))
                .unwrap()
        );
        journal
            .check_backup(&old_check, &[absent(unchanged), absent(previous)])
            .unwrap();
        assert_eq!(
            journal
                .backup_snapshot(original.ticket)
                .unwrap()
                .unwrap()
                .superseded,
            archive.superseded
        );
    }
}
