//! Drive real CLI processes against an isolated DB. Every call after a commit
//! starts a new process, including retries after a lost acknowledgement.
use assert_cmd::Command;
use moon::Store;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;

const SENDER: &str = "discord:100000000000000011";
const WORDING: &str = "The calibration marker is a violet lantern.";

fn moon(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(assert_cmd::cargo::cargo_bin!("moon"));
    c.arg("--home")
        .arg(home)
        .arg("--database")
        .arg(home.join("moon.sqlite"))
        .args(["--dimensions", "8", "--json"])
        .args(args);
    c
}

fn value(c: &mut Command) -> Value {
    serde_json::from_slice(&c.assert().success().get_output().stdout).unwrap()
}

fn bind(home: &Path, key: &str) {
    let mut store = Store::open(home.join("moon.sqlite"), 8).unwrap();
    let owners = [SENDER.to_string()];
    store
        .bind_turn_owners(key, &owners, SENDER, &owners)
        .unwrap();
}

fn record(home: &Path, session: &str, key: &str, text: &str, flag: Option<&str>) -> Command {
    let mut c = moon(
        home,
        &[
            "record",
            "--session-id",
            session,
            "--admission-key",
            key,
            "--metadata-json",
            r#"{"source":"openclaw","session_key":"test-session"}"#,
            "--completed-at-ms",
            "1234",
        ],
    );
    if let Some(flag) = flag {
        c.arg(flag);
    }
    c.write_stdin(format!("User:\n{text}"));
    c
}

fn lease(home: &Path) -> Value {
    value(&mut moon(
        home,
        &["learning", "l1-prepare", "--lease-ms", "10000"],
    ))
}

fn apply(home: &Path, session: &str, token: &str, proposals: Value) -> Command {
    let mut c = moon(
        home,
        &[
            "learning",
            "l1-apply",
            "--session-id",
            session,
            "--lease-token",
            token,
        ],
    );
    c.write_stdin(proposals.to_string());
    c
}

#[test]
fn capture_apply_and_embedding_are_atomic_across_failures_and_process_retries() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let key = "a".repeat(64);
    bind(home, &key);
    let db = Connection::open(home.join("moon.sqlite")).unwrap();
    // A fault at the last insert must also roll back the evidence and its attribution.
    db.execute_batch("CREATE TRIGGER fail_l1 BEFORE INSERT ON l1_intake_jobs BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    record(home, "attempt-1", &key, WORDING, Some("--queue-l1"))
        .assert()
        .failure();
    let count = |table: &str| {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(count("evidence_sessions"), 0);
    assert_eq!(count("evidence_admissions"), 0);
    db.execute_batch("DROP TRIGGER fail_l1").unwrap();
    assert_eq!(
        value(&mut record(
            home,
            "attempt-1",
            &key,
            WORDING,
            Some("--queue-l1")
        ))["changed"],
        true
    );
    assert_eq!(
        value(&mut record(
            home,
            "attempt-1",
            &key,
            WORDING,
            Some("--queue-l1")
        ))["changed"],
        false
    );
    record(home, "attempt-2", &key, WORDING, Some("--queue-l1"))
        .assert()
        .failure();
    record(
        home,
        "attempt-1",
        &key,
        "Conflicting contents",
        Some("--queue-l1"),
    )
    .assert()
    .failure();
    assert_eq!(count("evidence_sessions"), 1);
    assert_eq!(count("l1_intake_jobs"), 1);

    let p = lease(home);
    assert_eq!(p["status"], "prepared");
    assert_eq!(p["verified_sender"], SENDER);
    assert_eq!(p["user_text"], WORDING);
    assert_eq!(p["session_key"], "test-session");
    assert_eq!(lease(home)["status"], "idle");
    let token = p["lease_token"].as_str().unwrap();
    assert_eq!(
        value(&mut moon(
            home,
            &[
                "learning",
                "l1-fail",
                "--session-id",
                "attempt-1",
                "--lease-token",
                token
            ]
        ))["status"],
        "retry"
    );
    assert_eq!(lease(home)["status"], "idle");
    assert_eq!(
        value(&mut moon(home, &["learning", "status"]))["l1_jobs"]["retry_pending"],
        1
    );
    // Move only the fixture clock deadline to avoid sleeps. An interrupted
    // worker loses its token when the next worker leases the same evidence.
    db.execute("UPDATE l1_intake_jobs SET available_at_ms=1", [])
        .unwrap();
    let abandoned = lease(home);
    db.execute("UPDATE l1_intake_jobs SET available_at_ms=1", [])
        .unwrap();
    let recovered = lease(home);
    let current = recovered["lease_token"].as_str().unwrap();
    assert_ne!(abandoned["lease_token"], current);
    apply(
        home,
        "attempt-1",
        abandoned["lease_token"].as_str().unwrap(),
        json!([]),
    )
    .assert()
    .failure();

    let claim = json!({"canonical_key":"marker:violet","kind":"fact","content":WORDING,"evidence_quote":WORDING});
    apply(home,"attempt-1",current,json!([claim,{"canonical_key":"marker:false","content":"invented","evidence_quote":"absent from the evidence"}])).assert().failure();
    assert_eq!(count("memory_items"), 0);
    db.execute_batch(
        "CREATE TRIGGER fail_completion BEFORE UPDATE OF status ON l1_intake_jobs WHEN NEW.status='committed' BEGIN SELECT RAISE(ABORT,'fixture'); END;",
    ).unwrap();
    apply(home, "attempt-1", current, json!([claim]))
        .assert()
        .failure();
    assert_eq!(count("memory_items"), 0);
    assert_eq!(count("memory_citations"), 0);
    assert_eq!(count("embedding_queue"), 0);
    db.execute_batch("DROP TRIGGER fail_completion").unwrap();
    let finish = || value(&mut apply(home, "attempt-1", current, json!([claim])));
    let accepted = std::thread::scope(|scope| {
        let retry = scope.spawn(finish);
        let accepted = finish();
        assert_eq!(retry.join().unwrap(), accepted);
        accepted
    });
    assert_eq!(accepted, json!({"status":"committed","distilled":1}));
    assert_eq!(
        value(&mut apply(home, "attempt-1", current, json!([claim]))),
        accepted
    );
    apply(home, "attempt-1", current, json!([]))
        .assert()
        .failure();
    assert_eq!(lease(home)["status"], "idle");
    assert_eq!(count("memory_items"), 1);
    assert_eq!(count("memory_citations"), 1);
    assert_eq!(count("embedding_queue"), 1);
}

#[test]
fn explicit_intake_is_exclusive_and_ordinary_evidence_cannot_gain_write_authority() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let key = "b".repeat(64);
    bind(home, &key);
    let msg = format!("Remember: {WORDING}");
    value(&mut record(
        home,
        "save-1",
        &key,
        &msg,
        Some("--explicit-write"),
    ));
    assert_eq!(
        value(&mut record(
            home,
            "save-1",
            &key,
            &msg,
            Some("--explicit-write")
        ))["changed"],
        false
    );
    assert_eq!(lease(home)["status"], "idle");
    let status = value(&mut moon(home, &["learning", "status"]));
    assert_eq!(status["pending_evidence"], 0);
    assert_eq!(
        value(&mut moon(
            home,
            &["learning", "prepare", "--run-key", "night"]
        ))["status"],
        "empty"
    );
    let second = "c".repeat(64);
    bind(home, &second);
    value(&mut record(home, "ordinary-1", &second, &msg, None));
    record(home, "ordinary-1", &second, &msg, Some("--explicit-write"))
        .assert()
        .failure();
    // An old receipt can be retried after upgrade without re-extracting it.
    value(&mut record(
        home,
        "ordinary-1",
        &second,
        &msg,
        Some("--queue-l1"),
    ));
    assert_eq!(lease(home)["status"], "idle");
}

#[test]
fn completed_l2_reconciliation_fences_an_outstanding_l1_worker() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let key = "d".repeat(64);
    bind(home, &key);
    value(&mut record(
        home,
        "late-worker",
        &key,
        WORDING,
        Some("--queue-l1"),
    ));
    let pending = lease(home);
    let l2 = value(&mut moon(
        home,
        &["learning", "prepare", "--run-key", "overnight"],
    ));
    let mut commit = moon(
        home,
        &[
            "learning",
            "apply",
            "--run-id",
            l2["run_id"].as_str().unwrap(),
        ],
    );
    value(commit.write_stdin(r#"{"actions":[]}"#));
    apply(
        home,
        "late-worker",
        pending["lease_token"].as_str().unwrap(),
        json!([]),
    )
    .assert()
    .failure();
    assert_eq!(lease(home)["status"], "idle");
    assert_eq!(
        value(&mut moon(home, &["learning", "status"]))["l1_jobs"]["reconciled"],
        1
    );
}

#[test]
fn capture_honours_l1_opt_out_and_invalid_config_can_retry_before_acknowledgement() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let key = "e".repeat(64);
    bind(home, &key);
    let cfg = home.join("moon.toml");
    std::fs::write(&cfg, "[learning.l1]\nenabled=false\n").unwrap();
    value(&mut record(
        home,
        "opt-out",
        &key,
        WORDING,
        Some("--queue-l1"),
    ));
    assert_eq!(
        value(&mut moon(home, &["learning", "status"]))["pending_evidence"],
        1
    );
    std::fs::write(&cfg, "invalid config").unwrap();
    let second = "f".repeat(64);
    bind(home, &second);
    record(home, "retry", &second, WORDING, Some("--queue-l1"))
        .assert()
        .failure();
    std::fs::write(&cfg, "[learning.l1]\nenabled=true\n").unwrap();
    assert_eq!(
        value(&mut record(
            home,
            "opt-out",
            &key,
            WORDING,
            Some("--queue-l1")
        ))["changed"],
        false
    );
    assert_eq!(lease(home)["status"], "idle");
    assert_eq!(
        value(&mut record(
            home,
            "retry",
            &second,
            WORDING,
            Some("--queue-l1")
        ))["changed"],
        true
    );
    assert_eq!(lease(home)["session_id"], "retry");
}

#[test]
fn inactive_evidence_does_not_block_other_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let key = "1".repeat(64);
    bind(home, &key);
    value(&mut record(
        home,
        "inactive",
        &key,
        WORDING,
        Some("--queue-l1"),
    ));
    let other = "2".repeat(64);
    bind(home, &other);
    value(&mut record(
        home,
        "ready",
        &other,
        WORDING,
        Some("--queue-l1"),
    ));
    let db = Connection::open(home.join("moon.sqlite")).unwrap();
    db.execute("UPDATE documents SET active=0 WHERE id=(SELECT document_id FROM evidence_sessions WHERE session_id='inactive')",[]).unwrap();
    assert_eq!(lease(home)["session_id"], "ready");
    assert_eq!(lease(home)["status"], "idle");
    let s = value(&mut moon(home, &["learning", "status"]));
    assert_eq!(s["l1_jobs"]["pending"], 0);
    assert_eq!(s["l1_jobs"]["unavailable"], 1);
}
