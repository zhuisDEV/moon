//! Store-level queue checks with genuine admitted speaker scopes. All model
//! replies are scripted. No test supplies document IDs to relationship discovery.
#[path = "support/graph_vault.rs"]
mod graph_vault;
use graph_vault::{GUEST, OWNER, Vault, id, pair};
use rusqlite::Connection;
use std::time::Instant;

#[test]
fn correction_before_nightly_review_requires_a_new_judgement_on_the_latest_head() {
    for in_flight in [false, true] {
        let mut v = Vault::new();
        let original = v.fact(
            OWNER,
            "sable:meeting",
            "The meeting point for Sable Survey RS4971 is Swan Yard.",
            None,
        );
        let partner = v.fact(
            OWNER,
            "sable:day",
            "Sable Survey accepts samples on Wednesdays.",
            None,
        );
        let first = v.next(None);
        assert!(pair(&first, original, partner));
        v.propose(&first, true);
        let scope = first["left"]["scope"].as_str().unwrap();
        let lease = in_flight.then(|| v.next(Some("2026-12-10")));
        for i in 0..12 {
            v.fact(
                OWNER,
                &format!("album:{i}"),
                &format!("Orchard album JQ{i:04} belongs on the blue shelf."),
                None,
            );
        }
        // The same subject switches language and no longer shares a term with
        // its counterpart. A pending proposal may nominate but never approve.
        let corrected = v.fact(
            OWNER,
            "sable:meeting",
            "黑貂调查 RS4971 的集合地点现为南门。",
            Some(original),
        );
        v.reopen();
        if let Some(old) = lease {
            v.approve(&old, "stale");
        } else {
            assert_eq!(v.next(Some("2026-12-10"))["status"], "idle");
        }
        assert!(v.store.vault_relations(scope, partner).unwrap().is_empty());
        let next = v.next(None);
        assert!(
            pair(&next, partner, corrected),
            "fresh pair was not prioritised, in flight = {in_flight}"
        );
        assert_ne!(next["job_id"], first["job_id"]);
        v.propose(&next, true);
        assert!(v.store.vault_relations(scope, partner).unwrap().is_empty());
        let fresh = v.next(Some("2026-12-11"));
        assert!(pair(&fresh, partner, corrected));
        v.approve(&fresh, "linked");
        assert_eq!(v.store.vault_relations(scope, partner).unwrap().len(), 1);
        assert!(v.store.vault_relations(scope, original).unwrap().is_empty());
    }
}

#[test]
fn broken_pending_proposal_cannot_block_another_speakers_nightly_review() {
    for corruption in [
        "proposal_json='{'",
        "proposal_hash='invalid'",
        "proposal_json=X'80ff'",
        "proposal_hash=X'01'",
        "proposal_json=json_set(proposal_json,'$.left.end',99999)",
    ] {
        for in_flight in [false, true] {
            let mut v = Vault::new();
            let mut jobs = Vec::new();
            for actor in [OWNER, GUEST] {
                v.fact(
                    actor,
                    "orchard:delivery",
                    "Autumn Orchard deliveries are on Mondays.",
                    None,
                );
                v.fact(
                    actor,
                    "orchard:entry",
                    "Autumn Orchard uses the western entrance.",
                    None,
                );
                let job = v.next(None);
                v.propose(&job, true);
                jobs.push(job);
            }
            let lease = in_flight.then(|| v.next(Some("2026-12-10")));
            let db = Connection::open(v.store.path()).unwrap();
            db.execute(
                &format!("UPDATE relationship_jobs SET {corruption} WHERE id=?1"),
                [id(&jobs[0])],
            )
            .unwrap();
            if let Some(pending) = lease {
                assert_eq!(id(&pending), id(&jobs[0]));
                v.approve(&pending, "stale");
            }
            let first_scope = jobs[0]["left"]["scope"].as_str().unwrap();
            let second_scope = jobs[1]["left"]["scope"].as_str().unwrap();
            assert_ne!(first_scope, second_scope);
            let healthy = v.next(Some("2026-12-10"));
            assert_eq!(healthy["job_id"], id(&jobs[1]));
            v.approve(&healthy, "linked");
            let doc = healthy["left"]["doc_id"].as_i64().unwrap();
            assert_eq!(v.store.vault_relations(second_scope, doc).unwrap().len(), 1);
            let damaged = jobs[0]["left"]["doc_id"].as_i64().unwrap();
            assert!(
                v.store
                    .vault_relations(first_scope, damaged)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(v.next(Some("2026-12-11"))["status"], "idle");
            assert_eq!(
                db.query_row("SELECT count(*) FROM vault_relationships", [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
    }
}

// A repeated filing template is a poor lead compared with a distinct name
// or an exact code. Simulate a migration while new work keeps arriving.
#[test]
fn fresh_subjects_and_corrections_survive_a_private_backfill() {
    let mut v = Vault::new();
    let old = v.fact(
        OWNER,
        "cobalt:meeting",
        "The Cobalt Sounding ZX4700 meets at the wharf.",
        None,
    );
    let other = v.fact(
        GUEST,
        "cobalt:meeting",
        "The Cobalt Sounding ZX4700 meets at the garden.",
        None,
    );
    for n in 0..256 {
        let text = if n % 3 == 0 {
            format!("第 QL{n:04} 份记录收在蓝色档案柜。")
        } else {
            format!(
                "Form ZX{} goes in the blue filing cabinet before closing.",
                4701 + n
            )
        };
        v.fact(
            if n % 13 == 0 { GUEST } else { OWNER },
            &format!("filing:{n}"),
            &text,
            None,
        );
    }
    let db = Connection::open(v.store.path()).unwrap();
    db.execute_batch(include_str!("fixtures/pre_graph_schema.sql"))
        .unwrap();
    v.reopen();
    let progress = |v: &Vault| v.store.learning_status().unwrap()["relationship_jobs"].clone();
    assert_eq!(progress(&v)["pending_discovery"], 258);
    // All document IDs are positive. Until each arrival there is no pair
    // with that side and no valid nomination to accept.
    let mut code = 0;
    let mut name = 0;
    let mut nominations = Vec::new();
    let mut dispatch = Vec::new();
    for tick in 1..=40 {
        match tick {
            12 => {
                code = v.fact(
                    OWNER,
                    "cobalt:service",
                    "ZX4700的设备每年在五月检修。",
                    None,
                )
            }
            23 => {
                name = v.fact(
                    OWNER,
                    "cobalt:hours",
                    "Cobalt Sounding accepts visitors on Fridays.",
                    None,
                )
            }
            _ => {
                v.fact(
                    OWNER,
                    &format!("incoming:{tick}"),
                    &format!("Delivery TR{tick:03} uses a wooden crate."),
                    None,
                );
            }
        }
        let started = Instant::now();
        let packet = v.next(None);
        dispatch.push(started.elapsed());
        if packet["status"] == "idle" {
            continue;
        }
        let useful = pair(&packet, old, code) || pair(&packet, old, name);
        if useful {
            nominations.push(tick);
        }
        v.propose(&packet, useful);
    }
    let report = progress(&v);
    dispatch.sort_unstable();
    eprintln!(
        "40 L1 preparations, p50 {:?}, p95 {:?}, fresh nominations {nominations:?}, waiting {}",
        dispatch[19], dispatch[37], report["awaiting_l1"]
    );
    assert_eq!(report["pending_discovery"], 0);
    // Once common template words have filled their postings, more forms
    // must not keep adding three weak model jobs per document.
    assert!(report["awaiting_l1"].as_u64().unwrap() < 400);
    assert_eq!(report["awaiting_reviewer"], 2);
    assert_eq!(nominations.len(), 2);
    assert!((12..=14).contains(&nominations[0]) && (23..=25).contains(&nominations[1]));
    let mixed: i64 = db
        .query_row(
            "SELECT count(*) FROM relationship_jobs j
         JOIN documents l ON l.id=j.left_id JOIN documents r ON r.id=j.right_id
         WHERE l.scope<>r.scope",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(mixed, 0);
    let scope = db
        .query_row("SELECT scope FROM documents WHERE id=?1", [old], |row| {
            row.get::<_, String>(0)
        })
        .unwrap();
    for _ in 0..2 {
        let job = v.next(Some("2026-12-11"));
        assert!(pair(&job, old, code) || pair(&job, old, name));
        v.approve(&job, "linked");
    }
    assert_eq!(v.store.vault_relations(&scope, old).unwrap().len(), 2);
    let updated = v.fact(
        OWNER,
        "cobalt:meeting",
        "ZX4700 现在在南角集合。",
        Some(old),
    );
    assert!(v.store.vault_relations(&scope, code).unwrap().is_empty());
    assert!(v.store.vault_relations(&scope, name).unwrap().is_empty());
    for _ in 0..3 {
        let job = v.next(None);
        let current = pair(&job, updated, code) || pair(&job, updated, name);
        v.propose(&job, current);
    }
    assert_eq!(progress(&v)["awaiting_reviewer"], 2);
    for _ in 0..2 {
        let job = v.next(Some("2026-12-12"));
        assert!(pair(&job, updated, code) || pair(&job, updated, name));
        v.approve(&job, "linked");
    }
    assert_eq!(v.store.vault_relations(&scope, updated).unwrap().len(), 2);
    assert!(v.store.vault_relations(&scope, other).unwrap().is_empty());
    let recall = |readers: &[&str]| v.recall("ZX4700", readers);
    assert_eq!(recall(&[OWNER]), vec![code, name, updated]);
    assert_eq!(recall(&[GUEST]), vec![other]);
    assert!(recall(&[]).is_empty());
    assert!(recall(&[OWNER, GUEST]).is_empty());
}

#[test]
fn common_words_rank_exact_code_peers_but_do_not_nominate_templates_alone() {
    let mut v = Vault::new();
    for n in 0..34 {
        v.fact(
            OWNER,
            &format!("ticket:{n}"),
            &format!("Ticket TA{n:03} mentions Coral Square Wharf."),
            None,
        );
    }
    let mut qualified = 0;
    for n in 0..34 {
        let text = if n == 10 {
            "ZX7622 uses Coral Square Wharf.".into()
        } else {
            format!("ZX7622 has crate {n}.")
        };
        let doc = v.fact(OWNER, &format!("crate:{n}"), &text, None);
        if n == 10 {
            qualified = doc;
        }
    }
    // All three words and the exact code have more than 32 postings. Only
    // the older qualifying document matches both. Its neighbourhood cannot
    // be selected by the ordinary two-record local sample.
    let db = Connection::open(v.store.path()).unwrap();
    db.execute_batch(include_str!("fixtures/pre_graph_schema.sql"))
        .unwrap();
    v.reopen();
    for _ in 0..9 {
        let packet = v.next(None);
        if packet["status"] == "prepared" {
            v.propose(&packet, false);
        }
    }
    let new = v.fact(
        OWNER,
        "dispatch:gate",
        "ZX7622 enters Coral Square Wharf from the south.",
        None,
    );
    let packet = v.next(None);
    assert!(pair(&packet, qualified, new));
    v.propose(&packet, true);
    let template = v.fact(
        OWNER,
        "visitor:meet",
        "A visitor mentioned Coral Square Wharf.",
        None,
    );
    v.next(None);
    let boosted: i64 = db
        .query_row(
            "SELECT count(*) FROM relationship_jobs WHERE right_id=?1 AND priority>0",
            [template],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(boosted, 0);
}

#[test]
fn mismatched_identifiers_do_not_spend_the_first_review_on_a_template() {
    let mut v = Vault::new();
    let a = v.fact(
        OWNER,
        "shelf:a",
        "Private archive index for KA5712 is filed under Cedar 110.",
        None,
    );
    let b = v.fact(
        OWNER,
        "shelf:b",
        "Private archive index for KA5721 is filed under Cedar 112.",
        None,
    );
    let c = v.fact(
        OWNER,
        "club:meeting",
        "Hickory Club HC9913 meets monthly.",
        None,
    );
    let d = v.fact(OWNER, "club:house", "Hickory Club uses the library.", None);
    let first = v.next(None);
    assert!(pair(&first, c, d));
    v.propose(&first, true);
    // Different codes are a ranking signal. The model can still find a link.
    let second = v.next(None);
    assert!(pair(&second, a, b));
}
