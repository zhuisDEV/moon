use super::*;
use tempfile::{TempDir, tempdir};

const ACTOR: &str = "discord:10000000000000001";
const FOLD_NIGHT: &str = "2026-04-05"; // Sydney repeats 02:00 on this local date.

fn fixture(words: &[&str]) -> (TempDir, Store) {
    let home = tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    for wording in words {
        store.publish_memory(ACTOR, "fact", wording, None).unwrap();
    }
    (home, store)
}
fn l1(store: &mut Store) -> Value {
    prepare(store, "l1", 4, None, 300_000, None, false).unwrap()
}
fn nightly(store: &mut Store, night: &str, limit: usize) -> Value {
    prepare(store, "l2", limit, Some(night), 300_000, None, false).unwrap()
}
fn id(packet: &Value) -> i64 {
    packet["job_id"].as_i64().unwrap()
}
fn token(packet: &Value) -> &str {
    packet["lease_token"].as_str().unwrap()
}
fn claim(packet: &Value, kind: &str, basis: &str, reason: &str) -> Value {
    let left = &packet["left"]["originals"][0];
    let right = &packet["right"]["originals"][0];
    json!({"decision":"link","reason":reason,"kind":kind,"basis":basis,"direction":"right_to_left",
        "left_reference":left["reference"],"left_quote":left["quote"],
        "right_reference":right["reference"],"right_quote":right["quote"]})
}
fn count(store: &Store, table: &str) -> i64 {
    store
        .connection
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn simple_judgement_commits_once_and_direction_reverses() {
    let (_home, mut store) = fixture(&[
        "The library opens at nine.",
        "The library opens before noon.",
    ]);
    let packet = l1(&mut store);
    assert_eq!(packet["phase"], "propose");
    assert_eq!(l1(&mut store), idle()); // an overlapping background worker
    let input = claim(&packet, "supports", "explicit", "evidence_supports");
    let submit = |store: &mut Store, input| propose(store, id(&packet), token(&packet), input);
    assert_eq!(
        submit(&mut store, input.clone()).unwrap()["status"],
        "linked"
    );
    assert_eq!(submit(&mut store, input).unwrap()["status"], "replayed");
    assert!(
        submit(
            &mut store,
            json!({"decision":"none","reason":"spurious_similarity"})
        )
        .is_err()
    );
    let outgoing = store
        .vault_public_relations(packet["right"]["reference"].as_str().unwrap())
        .unwrap();
    assert_eq!(outgoing[0].direction, "outgoing");
    assert_eq!(outgoing[0].reference, packet["left"]["reference"]);
    let incoming = store
        .vault_public_relations(packet["left"]["reference"].as_str().unwrap())
        .unwrap();
    assert_eq!(incoming[0].direction, "backlink");
    assert_eq!(count(&store, "vault_relationships"), 1);
    assert_eq!(count(&store, "relationship_receipts"), 1);
}

#[test]
fn spurious_nomination_and_unattributed_quotation_do_not_create_links() {
    for (right, reason) in [
        ("The Moon orbits the Earth.", "spurious_similarity"),
        (
            "Mira quoted Pat saying the Moon library is open.",
            "attribution",
        ),
    ] {
        let (_home, mut store) = fixture(&["The Moon library is closed.", right]);
        let packet = l1(&mut store);
        let choice = json!({"decision":"none","reason":reason});
        assert_eq!(
            propose(&mut store, id(&packet), token(&packet), choice).unwrap()["status"],
            "dismissed"
        );
        assert_eq!(count(&store, "vault_relationships"), 0);
        assert_eq!(l1(&mut store), idle());
    }
}

#[test]
fn exact_nightly_contradiction_survives_restart_fold_and_review_replay() {
    let (home, mut store) = fixture(&[
        "The ferry runs on Sundays.",
        "The ferry does not run on Sundays.",
    ]);
    let packet = l1(&mut store);
    let input = claim(&packet, "contradicts", "explicit", "conflicting");
    assert_eq!(
        propose(&mut store, id(&packet), token(&packet), input.clone()).unwrap()["status"],
        "queued"
    );
    assert_eq!(count(&store, "vault_relationships"), 0);
    drop(store);
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let pending = nightly(&mut store, FOLD_NIGHT, 1);
    assert_eq!(pending["phase"], "review");
    assert_eq!(pending["proposal"], input);
    assert_eq!(pending["left"], packet["left"]);
    assert_ne!(pending["lease_token"], packet["lease_token"]);
    let verdict = json!({"decision":"accept","reason":"conflicting","proposal_hash":pending["proposal_hash"]});
    assert!(
        adjudicate(
            &mut store,
            id(&pending),
            token(&pending),
            json!({"decision":"accept","reason":"conflicting","proposal_hash":"wrong"})
        )
        .is_err()
    );
    assert_eq!(
        adjudicate(&mut store, id(&pending), token(&pending), verdict.clone()).unwrap()["status"],
        "linked"
    );
    assert_eq!(
        adjudicate(&mut store, id(&pending), token(&pending), verdict).unwrap()["status"],
        "replayed"
    );
    assert_eq!(nightly(&mut store, FOLD_NIGHT, 16), idle());
    assert_eq!(nightly(&mut store, "2026-04-06", 1), idle());
    assert_eq!(count(&store, "vault_relationships"), 1);
    let relation = store
        .vault_public_relations(packet["left"]["reference"].as_str().unwrap())
        .unwrap();
    assert_eq!(relation[0].disposition, "unresolved");
    let stored: String = store
        .connection
        .query_row("SELECT proposal_json FROM relationship_jobs", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(!stored.contains("ferry"));
}

#[test]
fn daily_limit_cutoff_and_qualified_review_are_recoverable() {
    let (_home, mut store) = fixture(&[
        "The ferry runs daily.",
        "The ferry runs only in summer.",
        "Tickets cost five dollars.",
    ]);
    let mut nominated = 0;
    loop {
        let packet = l1(&mut store);
        if packet == idle() {
            break;
        }
        let defer = json!({"decision":"defer","reason":"complex"});
        propose(&mut store, id(&packet), token(&packet), defer).unwrap();
        nominated += 1;
    }
    assert_eq!(nominated, 3);
    // Work enqueued after yesterday's scheduled time waits until tonight.
    assert_eq!(
        prepare(
            &mut store,
            "l2",
            1,
            Some("2026-04-04"),
            300_000,
            Some(1),
            false
        )
        .unwrap(),
        idle()
    );
    let rel = nightly(&mut store, FOLD_NIGHT, 1);
    assert_eq!(rel["phase"], "propose");
    let proposal = claim(&rel, "qualifies", "inferred", "qualified");
    assert_eq!(
        propose(&mut store, id(&rel), token(&rel), proposal).unwrap()["status"],
        "queued"
    );
    let review = nightly(&mut store, FOLD_NIGHT, 1);
    assert_eq!(review["phase"], "review");
    let defer =
        json!({"decision":"defer","reason":"complex","proposal_hash":review["proposal_hash"]});
    assert_eq!(
        adjudicate(&mut store, id(&review), token(&review), defer).unwrap()["status"],
        "retry"
    );
    assert_eq!(nightly(&mut store, FOLD_NIGHT, 99), idle());
    // A deferral (or an expired/crashed lease) cannot monopolise the only slot.
    let other = nightly(&mut store, "2026-04-06", 1);
    assert_ne!(id(&other), id(&review));
    store
        .connection
        .execute(
            "UPDATE relationship_jobs SET available_at_ms=0 WHERE id=?1",
            [id(&other)],
        )
        .unwrap();
    let third = nightly(&mut store, "2026-04-07", 1);
    assert!(![id(&review), id(&other)].contains(&id(&third)));
    propose(
        &mut store,
        id(&third),
        token(&third),
        json!({"decision":"none","reason":"spurious_similarity"}),
    )
    .unwrap();
    // After both previously untried pairs get a turn, resume the oldest review.
    let next = nightly(&mut store, "2026-04-08", 1);
    assert_eq!(next["proposal_hash"], review["proposal_hash"]);
    let accept =
        json!({"decision":"accept","reason":"qualified","proposal_hash":next["proposal_hash"]});
    assert_eq!(
        adjudicate(&mut store, id(&next), token(&next), accept).unwrap()["status"],
        "linked"
    );
    let relation = store
        .vault_public_relations(next["left"]["reference"].as_str().unwrap())
        .unwrap();
    assert_eq!(relation[0].basis, "inferred");
    assert_eq!(relation[0].kind, "qualifies");
}

#[test]
fn replaced_lease_or_withdrawn_evidence_cannot_publish() {
    let (_home, mut store) = fixture(&["The ferry is blue.", "The ferry is green."]);
    let first = l1(&mut store);
    let input = claim(&first, "contradicts", "explicit", "conflicting");
    store
        .connection
        .execute("UPDATE relationship_jobs SET available_at_ms=0", [])
        .unwrap();
    let second = l1(&mut store);
    assert_ne!(first["lease_token"], second["lease_token"]);
    assert_eq!(
        propose(&mut store, id(&first), token(&first), input.clone()).unwrap()["status"],
        "stale"
    );
    propose(&mut store, id(&second), token(&second), input).unwrap();
    let reviewer = nightly(&mut store, FOLD_NIGHT, 1);
    store
        .withdraw_publication(ACTOR, second["right"]["doc_id"].as_i64().unwrap())
        .unwrap();
    let verdict = json!({"decision":"accept","reason":"conflicting","proposal_hash":reviewer["proposal_hash"]});
    assert_eq!(
        adjudicate(&mut store, id(&reviewer), token(&reviewer), verdict).unwrap()["status"],
        "stale"
    );
    assert_eq!(count(&store, "vault_relationships"), 0);
    assert_eq!(nightly(&mut store, FOLD_NIGHT, 16), idle());
}

#[test]
fn repeated_model_failures_cannot_exceed_nightly_attempt_allowance() {
    let (_home, mut store) = fixture(&["The ferry runs daily.", "The ferry runs in summer."]);
    let p = l1(&mut store);
    propose(
        &mut store,
        id(&p),
        token(&p),
        json!({"decision":"defer","reason":"complex"}),
    )
    .unwrap();
    for _ in 0..2 {
        let p = nightly(&mut store, FOLD_NIGHT, 1);
        assert_eq!(
            fail(&mut store, id(&p), token(&p)).unwrap()["status"],
            "retry"
        );
        assert_eq!(
            fail(&mut store, id(&p), token(&p)).unwrap()["status"],
            "replayed"
        );
        assert_eq!(nightly(&mut store, FOLD_NIGHT, 1), idle());
        store
            .connection
            .execute("UPDATE relationship_jobs SET available_at_ms=0", [])
            .unwrap();
    }
    assert_eq!(nightly(&mut store, FOLD_NIGHT, 1), idle());
    assert_eq!(nightly(&mut store, "2026-04-06", 1)["phase"], "propose");
}

#[test]
fn nightly_only_discovers_memory_pairs_and_requires_a_separate_review() {
    let (_home, mut store) = fixture(&[
        "The ski lift closes in June.",
        "The ski lift is closed during winter.",
    ]);
    let p = prepare(&mut store, "l2", 1, Some(FOLD_NIGHT), 300_000, None, true).unwrap();
    let proposal = claim(&p, "related", "explicit", "evidence_supports");
    assert_eq!(
        propose(&mut store, id(&p), token(&p), proposal).unwrap()["status"],
        "queued"
    );
    assert_eq!(count(&store, "vault_relationships"), 0);
    let review = nightly(&mut store, FOLD_NIGHT, 1);
    let accept = json!({"decision":"accept","reason":"evidence_supports","proposal_hash":review["proposal_hash"]});
    assert_eq!(
        adjudicate(&mut store, id(&review), token(&review), accept).unwrap()["status"],
        "linked"
    );
}

#[test]
fn l1_crashes_and_failures_escalate_the_same_pair_to_l2() {
    let (_home, mut store) = fixture(&[
        "The ski lift starts at nine.",
        "The ski lift runs on Tuesdays.",
    ]);
    let mut first_id = None;
    for i in 0..3 {
        let packet = l1(&mut store);
        assert_eq!(*first_id.get_or_insert(id(&packet)), id(&packet));
        if i < 2 {
            fail(&mut store, id(&packet), token(&packet)).unwrap();
        }
        // Simulate both elapsed backoff and a process lost while holding a lease.
        store
            .connection
            .execute("UPDATE relationship_jobs SET available_at_ms=0", [])
            .unwrap();
    }
    assert_eq!(l1(&mut store), idle());
    let nightly = nightly(&mut store, FOLD_NIGHT, 1);
    assert_eq!(Some(id(&nightly)), first_id);
    assert_eq!(nightly["phase"], "propose");
}

#[test]
fn bounded_scan_rotates_beyond_the_first_window_of_unrelated_records() {
    let (_home, mut store) = fixture(&[]);
    let mut ids = Vec::new();
    for i in 0..21 {
        let wording = format!("UniqueWord{i}");
        ids.push(
            store.publish_memory(ACTOR, "fact", &wording, None).unwrap()["document_id"]
                .as_i64()
                .unwrap(),
        );
    }
    let (oldest, newest) = (ids[0], ids[20]);
    let mut found = false;
    for tick in 0..36 {
        let tx = store.connection.transaction().unwrap();
        let before = tx
            .query_row("SELECT count(*) FROM relationship_jobs", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        discover(&tx, now_ms() + tick * 61_000).unwrap();
        let after = tx
            .query_row("SELECT count(*) FROM relationship_jobs", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        assert!(after - before <= 8 * 6);
        found = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM relationship_jobs WHERE left_id=?1 AND right_id=?2)",
                params![oldest, newest],
                |r| r.get(0),
            )
            .unwrap();
        tx.commit().unwrap();
        if found {
            assert!(tick > 2);
            break;
        }
    }
    assert!(found, "an older zero-overlap pair was never nominated");
}
