//! Real independent CLI workers, no inference. Operator commands are unmetered.
use assert_cmd::Command;
use chrono::{Timelike, Utc};
use moon::{EvidenceInput, Store};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Barrier, LazyLock},
};

fn cli(home: &Path) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("moon"));
    cmd.env_clear()
        .arg("--home")
        .arg(home)
        .arg("--database")
        .arg(home.join("moon.sqlite"))
        .args(["--dimensions", "8", "--json"]);
    cmd
}
fn run(cmd: &mut Command) -> Value {
    serde_json::from_slice(&cmd.assert().success().get_output().stdout).unwrap()
}
fn limits(home: &Path) -> Value {
    run(cli(home).args(["learning", "status"]))["daily_calls"].clone()
}
fn configure(home: &Path, count: u32) {
    // Keep all subprocesses and config rewrites on one civil day, even if
    // the test starts just before midnight in the default zone.
    static ZONE: LazyLock<&str> = LazyLock::new(|| {
        if Utc::now().hour() >= 22 {
            "Australia/Sydney"
        } else {
            "UTC"
        }
    });
    let zone = *ZONE;
    let config = format!(
        "[learning.l2]\ntimezone='{zone}'\n\
         [learning.daily_calls]\nintake={count}\nlinks={count}\nknowledge={count}\nreview={count}\n"
    );
    std::fs::write(home.join("moon.toml"), config).unwrap();
}
#[test]
fn automatic_limits_are_explicit_complete_and_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    run(cli(home).arg("init"));
    let args = [
        "learning",
        "reserve-fallback",
        "--kind",
        "links",
        "--worker-limit",
        "3",
    ];
    cli(home).args(args).assert().failure();
    let cfg = run(cli(home).args(["config", "init", "--automatic"]));
    assert_eq!(
        cfg["learning"]["daily_calls"],
        json!({"intake":64,"links":24,"knowledge":8,"review":32})
    );
    assert_eq!(limits(home)["links"]["remaining"], 24);
    cli(home)
        .args(["learning", "reserve-fallback", "--kind", "links"])
        .assert()
        .failure();
    for bad in [
        "intake=1",
        "intake=10001\nlinks=1\nknowledge=0\nreview=1",
        "intake=1\nlinks=1\nknowledge=0\nreview=1\n[learning.l2]\ntimezone='Australia/Not-a-city'",
    ] {
        std::fs::write(
            home.join("moon.toml"),
            format!("[learning.daily_calls]\n{bad}"),
        )
        .unwrap();
        cli(home).args(["config", "validate"]).assert().failure();
        cli(home).args(args).assert().failure();
        assert_eq!(limits(home)["status"], "invalid_config");
    }
}

#[test]
fn racing_fallbacks_obey_both_snapshots_and_survive_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    run(cli(home).arg("init"));
    configure(home, 2);
    let args = [
        "learning",
        "reserve-fallback",
        "--kind",
        "links",
        "--worker-limit",
        "100",
    ];
    let ready = Arc::new(Barrier::new(6));
    let reserved = std::thread::scope(|scope| {
        let requests: Vec<_> = (0..6)
            .map(|_| {
                let gate = ready.clone();
                scope.spawn(move || {
                    gate.wait();
                    run(cli(home).args(args))
                })
            })
            .collect();
        requests
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|v| v["status"] == "reserved")
            .count()
    });
    assert_eq!(reserved, 2);
    let status = limits(home);
    assert_eq!(
        status["links"],
        json!({"limit":2,"reserved":2,"remaining":0,"fallbacks":2})
    );
    assert_eq!(status["intake"]["remaining"], 2);
    configure(home, 4);
    assert_eq!(
        run(cli(home).args([
            "learning",
            "reserve-fallback",
            "--kind",
            "links",
            "--worker-limit",
            "2"
        ]))["status"],
        "daily_limit"
    );
    assert_eq!(run(cli(home).args(args))["status"], "reserved");
    configure(home, 1);
    assert_eq!(limits(home)["links"]["remaining"], 0);
    assert_eq!(run(cli(home).args(args))["status"], "daily_limit");
}

#[test]
fn source_and_synthesis_denials_leave_attempts_and_evidence_intact() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    configure(home, 0);
    let db = home.join("moon.sqlite");
    let mut store = Store::open(&db, 8).unwrap();
    store
        .record_evidence(EvidenceInput {
            session_id: "correction".into(),
            scope: "global".into(),
            title: None,
            content: "The group now meets on Thursdays.".into(),
            completed_at_ms: 1700000000000,
            metadata_json: "{}".into(),
        })
        .unwrap();
    run(cli(home).args(["source","import","--scope","room","--allow-learning"]).write_stdin(json!({
        "schema_version":1,"source_key":"article","kind":"external_document","content":"The room now opens on Thursdays."
    }).to_string()));
    let prepare = [
        "source",
        "learning",
        "prepare",
        "--scope",
        "room",
        "--worker-limit",
        "5",
    ];
    let synthesis = [
        "learning",
        "prepare",
        "--run-key",
        "repeat",
        "--worker-limit",
        "5",
    ];
    for _ in 0..3 {
        for args in [prepare.as_slice(), synthesis.as_slice()] {
            assert_eq!(run(cli(home).args(args))["status"], "daily_limit");
        }
    }
    let db = Connection::open(db).unwrap();
    let count = |q| db.query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT attempts FROM source_learning_jobs"), 0);
    assert_eq!(count("SELECT count(*) FROM learning_runs"), 0);
    assert_eq!(count("SELECT count(*) FROM learning_daily_calls"), 0);
    configure(home, 1);
    for args in [prepare.as_slice(), synthesis.as_slice()] {
        assert_eq!(
            run(cli(home).args(args).arg("--preview"))["status"],
            "preview"
        );
        assert_eq!(run(cli(home).args(args))["status"], "prepared");
    }
    let usage = limits(home);
    assert_eq!(usage["review"]["reserved"], 1);
    assert_eq!(usage["knowledge"]["reserved"], 1);
    assert_eq!(usage["intake"]["reserved"], 0);
}

#[test]
fn exhausted_graph_budget_indexes_changes_without_leasing_and_cannot_borrow_review() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let path = home.join("moon.sqlite");
    let mut store = Store::open(&path, 8).unwrap();
    for fact in [
        "Blueberry terrace closes on Mondays.",
        "Blueberry terrace has an eastern entrance.",
    ] {
        store
            .publish_memory("discord:10000000000000001", "fact", fact, None)
            .unwrap();
    }
    let link = [
        "learning",
        "link-prepare",
        "--stage",
        "l1",
        "--worker-limit",
        "1",
    ];
    configure(home, 0);
    assert_eq!(run(cli(home).args(link))["status"], "daily_limit");
    let db = Connection::open(&path).unwrap();
    let count = |q| db.query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM relationship_pending"), 0);
    assert_eq!(
        count("SELECT count(*) FROM relationship_jobs WHERE lease_token IS NULL AND l1_attempts=0"),
        1
    );
    configure(home, 1);
    let packet = run(cli(home).args(link));
    assert_eq!(packet["status"], "prepared");
    let left = &packet["left"]["originals"][0];
    let right = &packet["right"]["originals"][0];
    let decision = json!({"decision":"link","kind":"related","basis":"explicit","reason":"evidence_supports",
        "direction":"left_to_right","left_reference":left["reference"],"left_quote":left["quote"],
        "right_reference":right["reference"],"right_quote":right["quote"]});
    moon::relationships::review::propose_for_review(
        &mut store,
        packet["job_id"].as_i64().unwrap(),
        packet["lease_token"].as_str().unwrap(),
        decision,
    )
    .unwrap();
    let before = chrono::Utc::now().timestamp_millis().to_string();
    let weekly = [
        "learning",
        "weekly-prepare",
        "--occurrence",
        "2026-12-06",
        "--before-ms",
        &before,
        "--worker-limit",
        "1",
    ];
    let review = [
        "learning",
        "link-prepare",
        "--stage",
        "l2",
        "--occurrence",
        "2026-12-07",
        "--worker-limit",
        "1",
    ];
    configure(home, 0);
    assert_eq!(run(cli(home).args(weekly))["status"], "daily_limit");
    assert_eq!(run(cli(home).args(review))["status"], "daily_limit");
    assert_eq!(count("SELECT count(*) FROM relationship_night_jobs"), 0);
    assert_eq!(count("SELECT count(*) FROM weekly_attempts"), 0);
    configure(home, 1);
    assert_eq!(run(cli(home).args(review))["phase"], "review");
    assert_eq!(run(cli(home).args(weekly))["status"], "daily_limit");
    assert_eq!(count("SELECT count(*) FROM weekly_attempts"), 0);
    let usage = limits(home);
    assert_eq!(usage["links"]["reserved"], 1);
    assert_eq!(usage["review"]["reserved"], 1);
    assert_eq!(usage["intake"]["remaining"], 1);
}
