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
fn query_hints_use_scoped_postings_and_forget_withdrawn_records() {
    let (_home, mut s) = fixture(&["Field test ZX91"]);
    assert_eq!(l1(&mut s), idle());
    let scope = s.public_memory_scope().unwrap();
    let hints =
        |s: &Store, scope: &str| hints_for_query(&s.connection, scope, "复查ZX91的校准").unwrap();
    let found = hints(&s, &scope);
    assert_eq!(found.len(), 1);
    assert!(hints(&s, "another-scope").is_empty());
    s.withdraw_publication(ACTOR, found[0]).unwrap();
    assert!(hints(&s, &scope).is_empty());
}

#[test]
fn idle_discovery_refreshes_old_code_postings_without_reopening_review() {
    let (_home, mut s) = fixture(&["型号AB1-72S的说明。", "AB1-72S needs a gasket."]);
    let p = l1(&mut s);
    let proposal = claim(&p, "related", "explicit", "evidence_supports");
    assert_eq!(
        propose(&mut s, id(&p), token(&p), proposal).unwrap()["status"],
        "linked"
    );
    let scope = s.public_memory_scope().unwrap();
    let hints = |s: &Store, query| hints_for_query(&s.connection, &scope, query).unwrap();
    // Simulate the previous index format with unchanged evidence, no dirty
    // records and no whole-code posting. Only the ordinary idle pass can help.
    s.connection
        .execute_batch(
            "DELETE FROM relationship_terms;
         DELETE FROM relationship_pending;
         UPDATE relationship_discovery_windows SET indexed_revision=substr(indexed_revision,-64);
         UPDATE relationship_discovery SET last_id=0,completed_at_ms=0;",
        )
        .unwrap();
    assert!(hints(&s, "ab1-72s").is_empty());
    assert_eq!(l1(&mut s), idle());
    assert_eq!(hints(&s, "ab1-72s").len(), 2);
    for other in ["AB1", "AB1-72", "AB1_72S", "AB1-73S"] {
        assert!(hints(&s, other).is_empty(), "{other}");
    }
    let reference = p["left"]["reference"].as_str().unwrap();
    assert_eq!(s.vault_public_relations(reference).unwrap().len(), 1);
    assert_eq!(count(&s, "relationship_jobs"), 1);
}

#[test]
fn stale_citation_is_repaired_only_by_an_independent_review() {
    let (_home, mut s) = fixture(&["The north gate opens at nine.", "北门九点开放。"]);
    let p = l1(&mut s);
    let proposal = claim(&p, "related", "explicit", "evidence_supports");
    assert_eq!(
        propose(&mut s, id(&p), token(&p), proposal.clone()).unwrap()["status"],
        "linked"
    );
    let reference = p["right"]["reference"].as_str().unwrap();
    let due = |s: &Store| {
        s.connection
            .execute("UPDATE relationship_discovery SET audit_at_ms=0", [])
            .unwrap()
    };
    let stats = |s: &Store| s.learning_status().unwrap()["relationship_jobs"]["audit"].clone();
    due(&s);
    assert_eq!(l1(&mut s), idle());
    assert_eq!(stats(&s)["pairs_nominated"], 0);
    assert_eq!(nightly(&mut s, FOLD_NIGHT, 1), idle());
    // Split the first Han character. A failed checkpoint must also roll
    // back the job transition, even when nominations have already run.
    s.connection
        .execute_batch(
            "UPDATE vault_relationships SET from_start=1;
         UPDATE relationship_discovery SET audit_at_ms=0;
         CREATE TRIGGER fail_audit BEFORE UPDATE OF audit_checked ON relationship_discovery
         BEGIN SELECT RAISE(ABORT,'test audit checkpoint failure'); END;",
        )
        .unwrap();
    assert!(s.vault_public_relations(reference).unwrap().is_empty());
    assert!(prepare(&mut s, "l1", 4, None, 300_000, None, false).is_err());
    assert_eq!(count(&s, "relationship_jobs WHERE state='linked'"), 1);
    assert_eq!(stats(&s)["pairs_nominated"], 0);
    s.connection
        .execute_batch("DROP TRIGGER fail_audit")
        .unwrap();
    assert_eq!(l1(&mut s), idle());
    assert_eq!(stats(&s)["pairs_nominated"], 1);
    let review = nightly(&mut s, FOLD_NIGHT, 1);
    assert_eq!(review["phase"], "review");
    assert_eq!(review["proposal"], proposal);
    due(&s);
    assert_eq!(l1(&mut s), idle());
    assert_eq!(stats(&s)["pairs_nominated"], 1);
    assert!(s.vault_public_relations(reference).unwrap().is_empty());
    let verdict = json!({"decision":"accept","reason":"evidence_supports","proposal_hash":review["proposal_hash"]});
    assert_eq!(
        adjudicate(&mut s, id(&review), token(&review), verdict).unwrap()["status"],
        "linked"
    );
    assert_eq!(
        s.vault_public_relations(reference).unwrap()[0].citations[0].quote,
        "北门九点开放。"
    );
    assert_eq!(count(&s, "vault_relationships"), 1);
    assert_eq!(count(&s, "relationship_receipts"), 2);
    assert_eq!(
        propose(&mut s, id(&p), token(&p), proposal).unwrap()["status"],
        "replayed"
    );
    due(&s);
    assert_eq!(l1(&mut s), idle());
    assert_eq!(stats(&s)["pairs_nominated"], 1);
}

#[test]
fn audit_skips_corrupt_proposals_and_never_reverses_a_denial() {
    let (_home, mut s) = fixture(&["The ferry is blue.", "The ferry sails daily."]);
    let p = l1(&mut s);
    let input = claim(&p, "related", "explicit", "evidence_supports");
    propose(&mut s, id(&p), token(&p), input).unwrap();
    let hash: String = s
        .connection
        .query_row("SELECT proposal_hash FROM relationship_jobs", [], |r| {
            r.get(0)
        })
        .unwrap();
    s.connection
        .execute_batch(
            "UPDATE vault_relationships SET to_end=99999;
         UPDATE relationship_jobs SET proposal_hash='bad';
         UPDATE relationship_discovery SET audit_at_ms=0;",
        )
        .unwrap();
    assert_eq!(l1(&mut s), idle());
    assert_eq!(count(&s, "relationship_jobs WHERE state='linked'"), 1);
    s.connection
        .execute("UPDATE relationship_jobs SET proposal_hash=?1", [hash])
        .unwrap();
    s.connection
        .execute("UPDATE relationship_discovery SET audit_at_ms=0", [])
        .unwrap();
    let review = nightly(&mut s, FOLD_NIGHT, 1);
    let verdict = json!({"decision":"reject","reason":"spurious_similarity","proposal_hash":review["proposal_hash"]});
    assert_eq!(
        adjudicate(&mut s, id(&review), token(&review), verdict).unwrap()["status"],
        "dismissed"
    );
    s.connection
        .execute("UPDATE relationship_discovery SET audit_at_ms=0", [])
        .unwrap();
    assert_eq!(nightly(&mut s, "2026-04-06", 1), idle());
    assert_eq!(count(&s, "relationship_receipts"), 2);
    assert_eq!(count(&s, "relationship_jobs WHERE state='dismissed'"), 1);
    assert_eq!(
        s.learning_status().unwrap()["relationship_jobs"]["audit"]["pairs_nominated"],
        1
    );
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

#[test]
fn distant_bilingual_matches_jump_a_backlog_without_duplicating_work() {
    for (old, new) in [
        (
            "Méridien sapphire spectrometers operate in winter.",
            "Switch the Méridien sapphire spectrometer off for summer.",
        ),
        ("北台紫镜每年校准", "入冬后复查紫镜的校准时间"),
        (
            "Survey ZX91 reports provisional results.",
            "入冬后复查ZX91的校准时间",
        ),
        (
            "Méridien的最新测量报告",
            "Repeat the Méridien measurement next week.",
        ),
    ] {
        let (home, mut s) = fixture(&[old]);
        assert_eq!(l1(&mut s), idle());
        for i in 0..90 {
            s.publish_memory(ACTOR, "fact", &format!("Docket{i}"), None)
                .unwrap();
        }
        let unrelated = l1(&mut s);
        assert_eq!(unrelated["status"], "prepared");
        assert!(count(&s, "relationship_jobs") > 1);
        s.publish_memory(ACTOR, "fact", new, None).unwrap();
        drop(s);
        let mut s = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
        let pair = l1(&mut s);
        assert_eq!(pair["left"]["text"], old);
        assert_eq!(pair["right"]["text"], new);
        assert_eq!(count(&s, "vault_relationships"), 0);
        let decision = json!({"decision":"none","reason":"spurious_similarity"});
        propose(&mut s, id(&pair), token(&pair), decision).unwrap();
        // Replaying a change event and rechecking postings cannot reverse a judgement.
        s.connection
            .execute(
                "UPDATE weekly_seen SET dirty=1,available_ms=available_ms+1 WHERE document_id=?1",
                [pair["left"]["doc_id"].as_i64().unwrap()],
            )
            .unwrap();
        for n in 0..16 {
            let tx = s.connection.transaction().unwrap();
            discover(&tx, now_ms() + n * 61_000).unwrap();
            tx.commit().unwrap();
        }
        let results:(i64,String)=s.connection.query_row(
            "SELECT count(*),min(state) FROM relationship_jobs WHERE left_id=?1 AND right_id=?2",
            params![pair["left"]["doc_id"].as_i64().unwrap(),pair["right"]["doc_id"].as_i64().unwrap()],
            |r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(results, (1, "dismissed".to_string()));
        assert_eq!(count(&s, "vault_relationships"), 0);
    }
}

#[test]
fn shared_identifiers_outrank_repeated_boilerplate_on_a_cold_index() {
    let (_home, mut s) = fixture(&[
        "Record BA101. The service team checks inventory each day and logs each deposit against the blue ledger before closing.",
        "Record BA102. The service team checks inventory each day and logs each deposit against the blue ledger before closing.",
        "Survey ZX91 reports provisional results.",
        "Repeat the ZX91 measurement next week.",
    ]);
    let packet = l1(&mut s);
    assert_eq!(
        packet["left"]["text"],
        "Survey ZX91 reports provisional results."
    );
    assert_eq!(
        packet["right"]["text"],
        "Repeat the ZX91 measurement next week."
    );
}

#[test]
fn both_l1_claim_orders_can_stop_without_sorting_the_backlog() {
    let (_home, s) = fixture(&[]);
    for oldest in [false, true] {
        let sql = format!("EXPLAIN QUERY PLAN {}", l1_candidate_sql(oldest));
        let plan = s
            .connection
            .prepare(&sql)
            .unwrap()
            .query_map([now_ms()], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(!plan.iter().any(|p| p.contains("TEMP B-TREE")), "{plan:?}");
    }
}

#[test]
fn busy_queues_pause_speculation_but_keep_indexing_and_matching_new_records() {
    let (_home, mut s) = fixture(&["Survey ZX91"]);
    for n in 0..90 {
        s.publish_memory(ACTOR, "fact", &format!("Docket{n}"), None)
            .unwrap();
    }
    for _ in 0..12 {
        let tx = s.connection.transaction().unwrap();
        discover(&tx, now_ms()).unwrap();
        tx.commit().unwrap();
    }
    let waiting = count(&s, "relationship_jobs");
    assert!((128..144).contains(&waiting));
    for (stage, text) in [("l1", "Unrelated"), ("l2", "Different")] {
        s.connection
            .execute("UPDATE relationship_jobs SET state=?1", [stage])
            .unwrap();
        s.publish_memory(ACTOR, "fact", text, None).unwrap();
        let tx = s.connection.transaction().unwrap();
        discover(&tx, now_ms()).unwrap();
        tx.commit().unwrap();
        assert_eq!(count(&s, "relationship_jobs"), waiting);
    }
    s.publish_memory(ACTOR, "fact", "Repeat ZX91", None)
        .unwrap();
    let p = l1(&mut s);
    assert_eq!(p["left"]["text"], "Survey ZX91");
    assert_eq!(p["right"]["text"], "Repeat ZX91");
    assert_eq!(count(&s, "relationship_jobs"), waiting + 1);
    assert_eq!(count(&s, "relationship_pending"), 0);
}

#[test]
fn nightly_admission_reserves_an_oldest_slot_then_favours_strong_matches() {
    for l2_only in [false, true] {
        let (_home, mut s) = fixture(&["Azure", "Basalt", "Cobalt", "Denim"]);
        let tx = s.connection.transaction().unwrap();
        discover(&tx, now_ms()).unwrap();
        tx.commit().unwrap();
        let last = count(&s, "relationship_jobs");
        assert!(last > 2);
        s.connection
            .execute(
                "UPDATE relationship_jobs SET state=?1,priority=(id=?2)",
                params![if l2_only { "l1" } else { "l2" }, last],
            )
            .unwrap();
        let mut lease =
            || prepare(&mut s, "l2", 2, Some(FOLD_NIGHT), 300_000, None, l2_only).unwrap();
        assert_eq!(id(&lease()), 1);
        assert_eq!(id(&lease()), last);
        assert_eq!(lease(), idle());
    }
}

#[test]
fn stable_unrelated_corpus_converges_and_oldest_claims_have_a_turn() {
    let (_home, mut s) = fixture(&[]);
    for i in 0..28 {
        s.publish_memory(ACTOR, "fact", &format!("UniqueCode{i}"), None)
            .unwrap();
    }
    for n in 0..24 {
        let tx = s.connection.transaction().unwrap();
        discover(&tx, now_ms() + n * 61_000).unwrap();
        tx.commit().unwrap();
    }
    let jobs = count(&s, "relationship_jobs");
    assert!(jobs <= 28 * 4);
    assert_eq!(count(&s, "relationship_pending"), 0);
    for n in 24..36 {
        let tx = s.connection.transaction().unwrap();
        discover(&tx, now_ms() + n * 61_000).unwrap();
        tx.commit().unwrap();
    }
    assert_eq!(count(&s, "relationship_jobs"), jobs);
    s.connection
        .execute("UPDATE relationship_jobs SET priority=10 WHERE id<>1", [])
        .unwrap();
    for _ in 0..3 {
        assert_ne!(id(&l1(&mut s)), 1);
    }
    assert_eq!(id(&l1(&mut s)), 1);
}

#[test]
fn new_edges_nominate_a_bridge_but_do_not_assert_transitivity() {
    let (_home, mut s) = fixture(&["Azure", "Basalt", "Cobalt", "Denim", "Ebony"]);
    let first = l1(&mut s);
    let mut jobs = vec![first];
    loop {
        let next = l1(&mut s);
        if next == idle() {
            break;
        }
        jobs.push(next);
    }
    // The two direct edges are within the local window. Their endpoints
    // have no common terms and have not been offered as a pair.
    assert!(
        !jobs
            .iter()
            .any(|p| p["left"]["text"] == "Azure" && p["right"]["text"] == "Ebony")
    );
    for (l, r) in [("Azure", "Cobalt"), ("Cobalt", "Ebony")] {
        let p = jobs
            .iter()
            .find(|p| p["left"]["text"] == l && p["right"]["text"] == r)
            .unwrap();
        let j = claim(p, "related", "explicit", "evidence_supports");
        assert_eq!(
            propose(&mut s, id(p), token(p), j).unwrap()["status"],
            "linked"
        );
    }
    assert_eq!(count(&s, "vault_relationships"), 2);
    let bridge = l1(&mut s);
    assert_eq!(bridge["left"]["text"], "Azure");
    assert_eq!(bridge["right"]["text"], "Ebony");
    assert_eq!(count(&s, "vault_relationships"), 2);
    let result = propose(
        &mut s,
        id(&bridge),
        token(&bridge),
        json!({"decision":"none","reason":"insufficient_evidence"}),
    )
    .unwrap();
    assert_eq!(result["status"], "dismissed");
    assert_eq!(count(&s, "vault_relationships"), 2);
}

#[test]
fn schema_26_rollback_backfill_and_existing_lease_are_atomic() {
    let (home, mut s) = fixture(&["Sapphire", "Topaz"]);
    let original = l1(&mut s);
    let proposal = claim(&original, "related", "explicit", "evidence_supports");
    s.connection
        .execute_batch(include_str!("../../../tests/fixtures/pre_graph_schema.sql"))
        .unwrap();
    s.connection
        .execute_batch(
            "CREATE TRIGGER fail_graph BEFORE INSERT ON schema_migrations WHEN NEW.version=26
         BEGIN SELECT RAISE(ABORT,'synthetic migration failure'); END;",
        )
        .unwrap();
    drop(s);
    let path = home.path().join("moon.sqlite");
    assert!(Store::open(&path, 8).is_err());
    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        25
    );
    assert_eq!(db.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN ('relationship_pending','relationship_terms','graph_added','graph_priority')",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    db.execute_batch("DROP TRIGGER fail_graph").unwrap();
    drop(db);
    let mut s = Store::open(&path, 8).unwrap();
    assert_eq!(
        s.learning_status().unwrap()["relationship_jobs"]["pending_discovery"],
        2
    );
    assert_eq!(l1(&mut s), idle());
    assert_eq!(count(&s, "relationship_jobs"), 1);
    assert_eq!(count(&s, "relationship_terms"), 2);
    assert_eq!(
        propose(&mut s, id(&original), token(&original), proposal).unwrap()["status"],
        "linked"
    );
    let refs = s.vault_search("Sapphire").unwrap();
    assert_eq!(refs[0].links.len(), 1);
    assert_eq!(refs[0].links[0].reference, original["right"]["reference"]);
    s.withdraw_publication(ACTOR, original["right"]["doc_id"].as_i64().unwrap())
        .unwrap();
    assert!(s.vault_search("Sapphire").unwrap()[0].links.is_empty());
    assert_eq!(count(&s, "relationship_terms"), 1);
}

#[test]
fn schema_27_rolls_back_the_entire_cursor_and_preserves_in_flight_reviews() {
    let (home, mut store) = fixture(&["Quartz", "Crystal"]);
    let job = prepare(&mut store, "l2", 4, Some(FOLD_NIGHT), 300_000, None, true).unwrap();
    let proposal = claim(&job, "related", "inferred", "evidence_supports");
    assert_eq!(
        propose(&mut store, id(&job), token(&job), proposal).unwrap()["status"],
        "queued"
    );
    let review = nightly(&mut store, FOLD_NIGHT, 4);
    assert_eq!(review["phase"], "review");
    let path = home.path().join("moon.sqlite");
    let (undo_audit, _) = include_str!("../../../tests/fixtures/pre_graph_schema.sql")
        .split_once("-- End of schema 26 fixture.")
        .unwrap();
    store.connection.execute_batch(undo_audit).unwrap();
    store
        .connection
        .execute_batch(
            "PRAGMA user_version=26;
        CREATE TRIGGER fail_audit BEFORE INSERT ON schema_migrations WHEN NEW.version=27
        BEGIN SELECT RAISE(ABORT,'synthetic migration failure'); END;",
        )
        .unwrap();
    drop(store);
    assert!(Store::open(&path, 8).is_err());
    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        26
    );
    assert_eq!(db.query_row("SELECT count(*) FROM pragma_table_info('relationship_discovery') WHERE name GLOB 'audit_*'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    db.execute_batch("DROP TRIGGER fail_audit").unwrap();
    drop(db);
    let mut store = Store::open(&path, 8).unwrap();
    assert_eq!(
        store.learning_status().unwrap()["relationship_jobs"]["audit"]["edges_checked"],
        0
    );
    let accept = json!({"proposal_hash":review["proposal_hash"],"decision":"accept","reason":"evidence_supports"});
    let receipt = adjudicate(&mut store, id(&review), token(&review), accept).unwrap();
    assert_eq!(receipt["status"], "linked");
    assert_eq!(count(&store, "vault_relationships"), 1);
}
