//! Internal, opt-in test-only projection. No receipt issuance API, probe,
//! product credential, production route, service control, or database.

use crate::{
    messaging_artifact::{NativeProduct, Observation, Status},
    node::{Item, Kind, Presence, Service},
};
use uuid::Uuid;

// Trusted fixture clock in seconds; no runtime time source or persistence.
type Timestamp = u64;

#[derive(Clone, PartialEq, Eq)]
struct ArtifactIdentity {
    release: &'static str,
    archive_sha256: [u8; 32],
    binary_sha256: [u8; 32],
}

/// A trusted fixture supplies these independently approved bindings. Neither
/// the existing Item nor Status is enough to construct this identity.
#[derive(Clone, PartialEq, Eq)]
struct Binding {
    machine: String,
    resource: String,
    product: NativeProduct,
    instance: Uuid,
    policy_generation: [u8; 32],
    artifact: ArtifactIdentity,
}

impl Binding {
    fn approved_workboard_fixture(
        machine: &str,
        resource: &str,
        instance: Uuid,
        policy_generation: [u8; 32],
        archive_sha256: [u8; 32],
        binary_sha256: [u8; 32],
    ) -> Option<Self> {
        if !crate::node::valid(machine)
            || !crate::node::valid(resource)
            || instance.is_nil()
            || policy_generation == [0; 32]
            || archive_sha256 == [0; 32]
            || binary_sha256 == [0; 32]
        {
            return None;
        }
        Some(Self {
            machine: machine.into(),
            resource: resource.into(),
            product: NativeProduct::Workboard,
            instance,
            policy_generation,
            artifact: ArtifactIdentity {
                release: NativeProduct::Workboard.version(),
                archive_sha256,
                binary_sha256,
            },
        })
    }
}

struct Inventory<'a> {
    // The trusted fixture supplies machine, instance, policy and artifact
    // identity independently; never derive these from a display name or ID.
    binding: &'a Binding,
    observed_at: Timestamp,
    online: bool,
    item: Option<&'a Item>,
    install: Option<&'a Status>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadOutcome {
    VerifiedRead,
    Denied,
    CheckFailed,
}

/// A separately verified Workboard authenticated project-read receipt, from
/// an explicitly trusted product-local verifier in a future design. Only
/// constructed by this test fixture; no real verification/admission is wired.
struct VerifiedReadReceipt {
    binding: Binding,
    generation: u64,
    checked_at: Timestamp,
    result: ReadOutcome,
}

#[derive(Clone, Copy)]
struct CheckWatermark {
    generation: u64,
    checked_at: Timestamp,
    result: ReadOutcome,
}

struct Clock {
    now: Timestamp,
    // Per exact binding, trusted latest observation/check watermarks.
    previous_observation: Option<Timestamp>,
    previous_check: Option<CheckWatermark>,
    max_age: Timestamp,
}
impl Clock {
    fn valid(&self) -> bool {
        self.max_age != 0
            && self
                .previous_observation
                .is_none_or(|previous| previous <= self.now)
            && self
                .previous_check
                .is_none_or(|previous| previous.generation != 0 && previous.checked_at <= self.now)
    }
    fn age(&self, timestamp: Timestamp) -> Option<Timestamp> {
        self.now.checked_sub(timestamp)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkerObservation {
    Present,
    Missing,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessObservation {
    Running,
    Stopped,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallObservation {
    NotObserved,
    NotEnrolled,
    ArchiveRejected,
    ArchiveVerified,
    ReceiptMatches,
    ExistingUnverified,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Readiness {
    // This is a missing *registered marker*, not a proof the product is absent.
    MissingMarker,
    NotChecked,
    VerifiedRead,
    Denied,
    CheckFailed,
    Unknown,
    Stale,
}

#[derive(Debug, PartialEq, Eq)]
struct Projection {
    observed_at: Option<Timestamp>,
    marker: MarkerObservation,
    process: ProcessObservation,
    listening: Option<bool>,
    install: InstallObservation,
    readiness: Readiness,
    checked_at: Option<Timestamp>,
}
impl Projection {
    fn unknown() -> Self {
        Self {
            observed_at: None,
            marker: MarkerObservation::Unknown,
            process: ProcessObservation::Unknown,
            listening: None,
            install: InstallObservation::Unknown,
            readiness: Readiness::Unknown,
            checked_at: None,
        }
    }
}

fn digest_hex(value: &[u8; 32]) -> String {
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn install_observation(binding: &Binding, status: Option<&Status>) -> Option<InstallObservation> {
    let Some(status) = status else {
        return Some(InstallObservation::NotObserved);
    };
    if status.release != binding.artifact.release {
        return None;
    }
    let expected = digest_hex(&binding.artifact.archive_sha256);
    if status
        .archive_sha256
        .as_ref()
        .is_some_and(|value| value != &expected)
        || matches!(
            status.outcome,
            Observation::ArchiveVerified | Observation::ReceiptMatches
        ) && status.archive_sha256.as_deref() != Some(expected.as_str())
    {
        return None;
    }
    // runtime_checked and install_granted are intentionally not authority
    // for this separate read projection and are never written.
    Some(match status.outcome {
        Observation::NotEnrolled => InstallObservation::NotEnrolled,
        Observation::Unavailable => InstallObservation::Unknown,
        Observation::ArchiveRejected => InstallObservation::ArchiveRejected,
        Observation::ArchiveVerified => InstallObservation::ArchiveVerified,
        Observation::ReceiptMatches => InstallObservation::ReceiptMatches,
        Observation::ExistingUnverified => InstallObservation::ExistingUnverified,
    })
}

fn process_observation(service: Option<&Service>) -> ProcessObservation {
    match service {
        Some(s)
            if s.state == "active"
                && s.sub == "running"
                && s.pid > 0
                && s.invocation.len() == 32 =>
        {
            ProcessObservation::Running
        }
        Some(s) if matches!(s.state.as_str(), "inactive" | "failed") && s.pid == 0 => {
            ProcessObservation::Stopped
        }
        // No enrolled unit, unknown supervisor state, or ambiguous response
        // is not "stopped", and TCP never fills this field.
        _ => ProcessObservation::Unknown,
    }
}

fn project(
    approved: &Binding,
    inventory: Inventory<'_>,
    receipt: Option<&VerifiedReadReceipt>,
    clock: &Clock,
) -> Projection {
    let mut output = Projection::unknown();
    if approved.product != NativeProduct::Workboard
        || approved != inventory.binding
        || !clock.valid()
        || !inventory.online
    {
        return output;
    }
    let Some(item) = inventory.item else {
        return output;
    };
    if item.id != approved.resource || item.kind != Kind::Workboard {
        return output;
    }
    let Some(age) = clock.age(inventory.observed_at) else {
        return output;
    };
    let Some(install) = install_observation(approved, inventory.install) else {
        return output;
    };
    output.observed_at = Some(inventory.observed_at);
    if age > clock.max_age
        || clock
            .previous_observation
            .is_some_and(|latest| inventory.observed_at < latest)
    {
        // Never present last-known inventory as current facts.
        output.readiness = Readiness::Stale;
        return output;
    }
    output.marker = match item.presence {
        Presence::Present => MarkerObservation::Present,
        Presence::Missing => MarkerObservation::Missing,
        _ => MarkerObservation::Unknown,
    };
    output.process = process_observation(item.service.as_ref());
    output.listening = item.listening;
    output.install = install;

    // Do not reveal the timestamp or outcome of a foreign receipt.
    if receipt.is_some_and(|r| {
        &r.binding != approved
            || r.generation == 0
            || clock.age(r.checked_at).is_none()
            || clock.previous_check.is_some_and(|latest| {
                r.generation == latest.generation
                    && (r.checked_at != latest.checked_at || r.result != latest.result)
            })
    }) {
        return output;
    }
    if output.marker == MarkerObservation::Missing {
        output.readiness = Readiness::MissingMarker;
        return output;
    }
    if output.marker == MarkerObservation::Unknown {
        return output;
    }
    let Some(receipt) = receipt else {
        output.readiness = Readiness::NotChecked;
        return output;
    };
    output.checked_at = Some(receipt.checked_at);
    let Some(age) = clock.age(receipt.checked_at) else {
        return output;
    };
    if age > clock.max_age
        || clock.previous_check.is_some_and(|latest| {
            receipt.generation < latest.generation || receipt.checked_at < latest.checked_at
        })
    {
        output.readiness = Readiness::Stale;
        return output;
    }
    // A fresh receipt does not override a now-unreachable transport or a
    // known stopped enrolled process; keep that evidence timestamp only.
    if output.listening == Some(false) || output.process == ProcessObservation::Stopped {
        return output;
    }
    output.readiness = match receipt.result {
        ReadOutcome::VerifiedRead => Readiness::VerifiedRead,
        ReadOutcome::Denied => Readiness::Denied,
        ReadOutcome::CheckFailed => Readiness::CheckFailed,
    };
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn binding() -> Binding {
        Binding::approved_workboard_fixture(
            "machine-a",
            "board",
            Uuid::from_u128(1),
            [1; 32],
            [2; 32],
            [3; 32],
        )
        .unwrap()
    }

    fn item(marker: &str, listening: Option<bool>, service: Option<serde_json::Value>) -> Item {
        // Parse the actual existing Item/Service types, including their
        // denial of unknown fields; this is not a duplicate wire struct.
        serde_json::from_value(json!({
            "id":"board", "kind":"workboard", "presence":marker, "actions":[],
            "unit":service.as_ref().map(|_|"fixture-workboard.service"),
            "service":service, "listening":listening, "revision":"fixture-action-revision",
            "agents":["fixture-agent"]
        }))
        .unwrap()
    }

    fn service(running: bool) -> serde_json::Value {
        json!({
            "state":if running {"active"} else {"inactive"},
            "sub":if running {"running"} else {"dead"},
            "pid":if running {123} else {0},
            "restarts":0,
            "invocation":"a".repeat(32),
            "unit_file_state":null,
            "uptime_seconds":null
        })
    }

    fn status(binding: &Binding, outcome: Observation) -> Status {
        let archive = if matches!(
            outcome,
            Observation::ArchiveVerified | Observation::ReceiptMatches
        ) {
            Some(digest_hex(&binding.artifact.archive_sha256))
        } else {
            None
        };
        // Decode the actual five-field node status wire shape. Local-only
        // display hints remain private to the install-status implementation.
        serde_json::from_value(json!({
            "outcome": outcome,
            "release": binding.artifact.release,
            "archive_sha256": archive,
            "runtime_checked": false,
            "install_granted": false
        }))
        .unwrap()
    }

    #[test]
    fn fixture_status_uses_strict_node_wire_without_local_display_hints() {
        let b = binding();
        let wire = serde_json::to_value(status(&b, Observation::ArchiveVerified)).unwrap();
        assert_eq!(
            wire,
            json!({
                "outcome": "archive_verified",
                "release": b.artifact.release,
                "archive_sha256": digest_hex(&b.artifact.archive_sha256),
                "runtime_checked": false,
                "install_granted": false
            })
        );
        for field in ["detail", "expected_asset", "min_glibc_minor"] {
            let mut extra = wire.clone();
            extra[field] = json!("fixture-only");
            assert!(serde_json::from_value::<Status>(extra).is_err());
        }
    }

    fn inventory<'a>(
        binding: &'a Binding,
        item: &'a Item,
        status: Option<&'a Status>,
    ) -> Inventory<'a> {
        Inventory {
            binding,
            observed_at: 100,
            online: true,
            item: Some(item),
            install: status,
        }
    }
    fn clock() -> Clock {
        Clock {
            now: 110,
            previous_observation: Some(100),
            previous_check: None,
            max_age: 30,
        }
    }
    fn receipt(
        binding: &Binding,
        checked_at: Timestamp,
        result: ReadOutcome,
    ) -> VerifiedReadReceipt {
        VerifiedReadReceipt {
            binding: binding.clone(),
            generation: checked_at,
            checked_at,
            result,
        }
    }

    #[test]
    fn presence_install_process_and_tcp_are_independent_from_native_read() {
        let b = binding();
        let no_board = item("missing", Some(false), None);
        let p = project(&b, inventory(&b, &no_board, None), None, &clock());
        assert_eq!(p.marker, MarkerObservation::Missing);
        assert_eq!(p.readiness, Readiness::MissingMarker);
        assert_eq!(p.process, ProcessObservation::Unknown);
        let board = item("present", Some(false), None);
        let staged = status(&b, Observation::ArchiveVerified);
        let p = project(&b, inventory(&b, &board, Some(&staged)), None, &clock());
        assert_eq!(p.install, InstallObservation::ArchiveVerified);
        assert_eq!(p.readiness, Readiness::NotChecked);
        let installed = status(&b, Observation::ReceiptMatches);
        let p = project(&b, inventory(&b, &board, Some(&installed)), None, &clock());
        assert_eq!(p.install, InstallObservation::ReceiptMatches);
        assert_eq!(p.readiness, Readiness::NotChecked);
        let listening = item("present", Some(true), None);
        let p = project(
            &b,
            inventory(&b, &listening, Some(&installed)),
            None,
            &clock(),
        );
        assert_eq!(p.listening, Some(true));
        assert_eq!(p.process, ProcessObservation::Unknown);
        assert_eq!(p.readiness, Readiness::NotChecked);
        assert!(!installed.runtime_checked);
    }

    #[test]
    fn denied_native_read_does_not_change_service_or_listener_or_install_receipt() {
        let b = binding();
        let board = item("present", Some(true), Some(service(true)));
        let mut installed = status(&b, Observation::ReceiptMatches);
        // Even an asserted runtime_checked flag is not a product-local read receipt.
        installed.runtime_checked = true;
        let no_read = project(&b, inventory(&b, &board, Some(&installed)), None, &clock());
        assert_eq!(no_read.readiness, Readiness::NotChecked);
        let denied = receipt(&b, 105, ReadOutcome::Denied);
        let good = receipt(&b, 107, ReadOutcome::VerifiedRead);
        let failure = receipt(&b, 106, ReadOutcome::CheckFailed);
        let p = project(
            &b,
            inventory(&b, &board, Some(&installed)),
            Some(&denied),
            &clock(),
        );
        let q = project(
            &b,
            inventory(&b, &board, Some(&installed)),
            Some(&good),
            &clock(),
        );
        let r = project(
            &b,
            inventory(&b, &board, Some(&installed)),
            Some(&failure),
            &clock(),
        );
        assert_eq!(p.readiness, Readiness::Denied);
        assert_eq!(q.readiness, Readiness::VerifiedRead);
        assert_eq!(r.readiness, Readiness::CheckFailed);
        assert_eq!(
            (p.checked_at, q.checked_at, r.checked_at),
            (Some(105), Some(107), Some(106))
        );
        for view in [p, q, r] {
            assert_eq!(view.process, ProcessObservation::Running);
            assert_eq!(view.listening, Some(true));
            assert_eq!(view.install, InstallObservation::ReceiptMatches);
            assert_eq!(view.observed_at, Some(100));
        }
        assert!(installed.runtime_checked);
        assert_eq!(board.revision, "fixture-action-revision");
        assert!(board.actions.is_empty());
    }

    #[test]
    fn exact_binding_identity_is_required_and_foreign_receipt_metadata_is_hidden() {
        let b = binding();
        let board = item("present", Some(true), None);
        let mut mismatches = Vec::new();
        let mut foreign = b.clone();
        foreign.machine = "machine-b".into();
        mismatches.push(foreign);
        let mut foreign = b.clone();
        foreign.resource = "other-board".into();
        mismatches.push(foreign);
        let mut foreign = b.clone();
        foreign.product = NativeProduct::Router;
        mismatches.push(foreign);
        let mut foreign = b.clone();
        foreign.instance = Uuid::from_u128(2);
        mismatches.push(foreign);
        let mut foreign = b.clone();
        foreign.policy_generation = [4; 32];
        mismatches.push(foreign);
        let mut foreign = b.clone();
        foreign.artifact.archive_sha256 = [4; 32];
        mismatches.push(foreign);
        let mut foreign = b.clone();
        foreign.artifact.binary_sha256 = [4; 32];
        mismatches.push(foreign);
        let mut foreign = b.clone();
        foreign.artifact.release = "v0.6.0";
        mismatches.push(foreign);
        for foreign in mismatches {
            let bogus = receipt(&foreign, 105, ReadOutcome::VerifiedRead);
            let p = project(&b, inventory(&b, &board, None), Some(&bogus), &clock());
            assert_eq!(p.readiness, Readiness::Unknown);
            assert!(p.checked_at.is_none());
            let foreign_inventory = project(
                &b,
                inventory(&foreign, &board, None),
                Some(&bogus),
                &clock(),
            );
            assert_eq!(foreign_inventory, Projection::unknown());
        }
        let mut wrong_item = item("present", Some(true), None);
        wrong_item.id = "other-board".into();
        assert_eq!(
            project(&b, inventory(&b, &wrong_item, None), None, &clock()),
            Projection::unknown()
        );
    }

    #[test]
    fn stale_future_and_rollback_clock_evidence_cannot_be_ready() {
        let b = binding();
        let board = item("present", Some(true), None);
        let old = receipt(&b, 60, ReadOutcome::VerifiedRead);
        let p = project(&b, inventory(&b, &board, None), Some(&old), &clock());
        assert_eq!(p.readiness, Readiness::Stale);
        assert_eq!(p.checked_at, Some(60));
        let future = receipt(&b, 111, ReadOutcome::VerifiedRead);
        let p = project(&b, inventory(&b, &board, None), Some(&future), &clock());
        assert_eq!(p.readiness, Readiness::Unknown);
        assert!(p.checked_at.is_none());
        let good = receipt(&b, 105, ReadOutcome::VerifiedRead);
        let mut inv = inventory(&b, &board, None);
        inv.observed_at = 60;
        let p = project(&b, inv, Some(&good), &clock());
        assert_eq!(p.readiness, Readiness::Stale);
        assert_eq!(p.marker, MarkerObservation::Unknown);
        assert!(p.listening.is_none());
        let mut inv = inventory(&b, &board, None);
        inv.observed_at = 111;
        assert_eq!(
            project(&b, inv, Some(&good), &clock()),
            Projection::unknown()
        );
        let rollback = Clock {
            now: 110,
            previous_observation: Some(120),
            previous_check: None,
            max_age: 30,
        };
        assert_eq!(
            project(&b, inventory(&b, &board, None), Some(&good), &rollback),
            Projection::unknown()
        );
        // A within-age old observation must not overwrite a newer one.
        let later_inventory = Clock {
            now: 110,
            previous_observation: Some(103),
            previous_check: None,
            max_age: 30,
        };
        let p = project(
            &b,
            inventory(&b, &board, None),
            Some(&good),
            &later_inventory,
        );
        assert_eq!(p.readiness, Readiness::Stale);
        assert_eq!(p.marker, MarkerObservation::Unknown);
        // A delayed successful receipt must not resurrect readiness after a newer check.
        let later_check = Clock {
            now: 110,
            previous_observation: Some(100),
            previous_check: Some(CheckWatermark {
                generation: 107,
                checked_at: 107,
                result: ReadOutcome::Denied,
            }),
            max_age: 30,
        };
        let p = project(&b, inventory(&b, &board, None), Some(&good), &later_check);
        assert_eq!(p.readiness, Readiness::Stale);
        assert_eq!(p.checked_at, Some(105));
        let denied = receipt(&b, 107, ReadOutcome::Denied);
        assert_eq!(
            project(&b, inventory(&b, &board, None), Some(&denied), &later_check).readiness,
            Readiness::Denied
        );
        // Even a timestamp tie cannot replay an older or conflicting outcome.
        let mut same_tick = receipt(&b, 107, ReadOutcome::VerifiedRead);
        same_tick.generation = 106;
        assert_eq!(
            project(
                &b,
                inventory(&b, &board, None),
                Some(&same_tick),
                &later_check
            )
            .readiness,
            Readiness::Stale
        );
        same_tick.generation = 107;
        let p = project(
            &b,
            inventory(&b, &board, None),
            Some(&same_tick),
            &later_check,
        );
        assert_eq!(p.readiness, Readiness::Unknown);
        assert!(p.checked_at.is_none());
        same_tick.generation = 0;
        assert_eq!(
            project(&b, inventory(&b, &board, None), Some(&same_tick), &clock()).readiness,
            Readiness::Unknown
        );
        let rollback_check = Clock {
            now: 110,
            previous_observation: Some(100),
            previous_check: Some(CheckWatermark {
                generation: 120,
                checked_at: 120,
                result: ReadOutcome::Denied,
            }),
            max_age: 30,
        };
        assert_eq!(
            project(
                &b,
                inventory(&b, &board, None),
                Some(&good),
                &rollback_check
            ),
            Projection::unknown()
        );
        let invalid = Clock {
            now: 110,
            previous_observation: None,
            previous_check: None,
            max_age: 0,
        };
        assert_eq!(
            project(&b, inventory(&b, &board, None), Some(&good), &invalid),
            Projection::unknown()
        );
    }

    #[test]
    fn current_offline_missing_or_stopped_observation_cannot_be_overridden_by_old_read() {
        let b = binding();
        let board = item("present", Some(true), None);
        let good = receipt(&b, 105, ReadOutcome::VerifiedRead);
        let mut inv = inventory(&b, &board, None);
        inv.online = false;
        assert_eq!(
            project(&b, inv, Some(&good), &clock()),
            Projection::unknown()
        );
        let missing = item("missing", Some(true), None);
        assert_eq!(
            project(&b, inventory(&b, &missing, None), Some(&good), &clock()).readiness,
            Readiness::MissingMarker
        );
        let no_listener = item("present", Some(false), None);
        let p = project(&b, inventory(&b, &no_listener, None), Some(&good), &clock());
        assert_eq!(p.readiness, Readiness::Unknown);
        assert_eq!(p.listening, Some(false));
        let stopped = item("present", Some(true), Some(service(false)));
        let p = project(&b, inventory(&b, &stopped, None), Some(&good), &clock());
        assert_eq!(p.readiness, Readiness::Unknown);
        assert_eq!(p.process, ProcessObservation::Stopped);
    }

    #[test]
    fn install_binding_mismatch_fails_closed_but_standalone_verified_read_needs_no_install_grant() {
        let b = binding();
        let board = item("present", Some(true), None);
        let good = receipt(&b, 105, ReadOutcome::VerifiedRead);
        let mut wrong = status(&b, Observation::ReceiptMatches);
        wrong.archive_sha256 = Some("a".repeat(64));
        assert_eq!(
            project(
                &b,
                inventory(&b, &board, Some(&wrong)),
                Some(&good),
                &clock()
            ),
            Projection::unknown()
        );
        wrong.archive_sha256 = None;
        assert_eq!(
            project(
                &b,
                inventory(&b, &board, Some(&wrong)),
                Some(&good),
                &clock()
            ),
            Projection::unknown()
        );
        wrong.release = "v0.6.0".into();
        assert_eq!(
            project(
                &b,
                inventory(&b, &board, Some(&wrong)),
                Some(&good),
                &clock()
            ),
            Projection::unknown()
        );
        let standalone = status(&b, Observation::NotEnrolled);
        let p = project(
            &b,
            inventory(&b, &board, Some(&standalone)),
            Some(&good),
            &clock(),
        );
        assert_eq!(p.readiness, Readiness::VerifiedRead);
        assert_eq!(p.install, InstallObservation::NotEnrolled);
        assert!(!standalone.install_granted);
        assert!(!standalone.runtime_checked);
    }
}
