//! Paired lexical recall on the same private corpus before and after review.
//! The scripted judgements test discovery and retrieval, not model accuracy.
use assert_cmd::Command;
use moon::{EvidenceInput, Store, memory::IntakeMode, relationships::review};
use serde_json::{Value, json};
use std::path::Path;

const OWNER: &str = "discord:100000000000000001";
const GUEST: &str = "discord:100000000000000002";

struct Case {
    pass: &'static str,
    name: &'static str,
    previous: &'static str,
    restriction: &'static str,
    time: &'static str,
    decoy: &'static str,
    decoy_query: &'static str,
}

fn learn(store: &mut Store, seq: i64, key: &str, text: &str, replaces: Option<i64>) {
    let admission = format!("{seq:064x}");
    let owners = [OWNER.to_owned()];
    let session = format!("graph-turn-{seq}");
    store
        .bind_turn_owners(&admission, &owners, OWNER, &owners)
        .unwrap();
    let scope = store.admitted_memory_scope(&admission, &session).unwrap();
    let original = format!("Memo {seq}. {text}");
    store
        .record_turn_intake(
            EvidenceInput {
                session_id: session.clone(),
                scope,
                title: None,
                content: format!("User:\n{original}"),
                completed_at_ms: 1_700_000_000_000 + seq,
                metadata_json: "{}".into(),
            },
            Some(&admission),
            IntakeMode::QueueL1,
        )
        .unwrap();
    let job = store.l1_prepare(None, 60_000).unwrap();
    assert_eq!(job["verified_sender"], OWNER);
    assert_eq!(job["user_text"], original);
    let proposed = json!([{"canonical_key":key, "content":text, "evidence_quote":text,
        "supersedes_document_id":replaces}]);
    let receipt = store
        .l1_apply(
            &session,
            job["lease_token"].as_str().unwrap(),
            serde_json::from_value(proposed).unwrap(),
        )
        .unwrap();
    assert_eq!(receipt, json!({"status":"committed","distilled":1}));
}

fn recall(home: &Path, query: &str, readers: &[&str], limit: usize, max_chars: usize) -> Value {
    let response = Command::new(assert_cmd::cargo::cargo_bin!("moon"))
        .arg("--home")
        .arg(home)
        .arg("--database")
        .arg(home.join("state/moon.sqlite"))
        .args([
            "--dimensions",
            "8",
            "--json",
            "recall-candidates",
            "--mode",
            "lexical",
            "--allow-originals",
            "--audience-json",
            &json!(readers).to_string(),
            "--limit",
            &limit.to_string(),
            "--max-chars",
            &max_chars.to_string(),
        ])
        .write_stdin(json!([{"text":query,"temporal":true}]).to_string())
        .assert()
        .success();
    let packet: Value = serde_json::from_slice(&response.get_output().stdout).unwrap();
    let candidates = &packet["candidates"];
    let size = candidates.to_string().chars().count();
    assert_eq!(packet["packet_chars"], size);
    assert!(size <= max_chars);
    let claims = candidates
        .as_array()
        .unwrap()
        .iter()
        .map(|c| 1 + c["previous"].as_array().unwrap().len())
        .sum::<usize>();
    assert_eq!(packet["memory_count"], claims);
    assert!(claims <= limit);
    packet
}

fn propose_qualification(store: &mut Store, case: &Case) {
    // The worker has to discover the pair. No fixture supplies IDs to link.
    let mut rejected = 0;
    for _ in 0..3 {
        let job = review::prepare(store, "l1", 4, None, 60_000, None, false).unwrap();
        if job["status"] == "idle" {
            break;
        }
        let left = &job["left"]["originals"][0];
        let right = &job["right"]["originals"][0];
        let (proposal, expected) = if left["quote"] == case.pass
            && right["quote"] == case.restriction
        {
            (
                json!({"decision":"link", "kind":"qualifies", "reason":"qualified", "basis":"inferred",
                "direction":"right_to_left", "left_reference":left["reference"], "left_quote":left["quote"],
                "right_reference":right["reference"], "right_quote":right["quote"]}),
                "queued",
            )
        } else {
            assert!(left["quote"] == case.decoy || right["quote"] == case.decoy);
            rejected += 1;
            (
                json!({"decision":"none","reason":"spurious_similarity"}),
                "dismissed",
            )
        };
        let result = review::propose(
            store,
            job["job_id"].as_i64().unwrap(),
            job["lease_token"].as_str().unwrap(),
            proposal,
        )
        .unwrap();
        assert_eq!(result["status"], expected);
    }
    assert!(rejected > 0);
}

fn compare(case: Case) {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("state/moon.sqlite"), 8).unwrap();
    let read = |q| recall(home.path(), q, &[OWNER], 8, 3500);
    learn(&mut store, 1, "east:access", case.previous, None);
    let old_id = read(case.time)["candidates"][0]["document_id"]
        .as_i64()
        .unwrap();
    learn(&mut store, 2, "east:pass", case.pass, None);
    learn(&mut store, 3, "east:access", case.restriction, Some(old_id));
    learn(&mut store, 4, "west:mirror", case.decoy, None);

    let direct = read(case.name);
    assert_eq!(direct["memory_count"], 1);
    let anchor = &direct["candidates"][0];
    assert_eq!(anchor["content"], case.pass);
    assert_eq!(anchor["citations"][0]["quote"], case.pass);
    let literal = read(case.time);
    let rule = &literal["candidates"][0];
    assert_eq!(rule["content"], case.restriction);
    assert_eq!(rule["previous"][0]["content"], case.previous);
    assert!(
        rule["citations"][0]["speaker_excerpt"]
            .as_str()
            .unwrap()
            .contains("Memo 3")
    );

    propose_qualification(&mut store, &case);
    assert_eq!(read(case.name)["candidates"], direct["candidates"]);
    let review =
        review::prepare(&mut store, "l2", 4, Some("2026-12-01"), 60_000, None, false).unwrap();
    assert_eq!(review["phase"], "review");
    assert_eq!(review["proposal"]["left_quote"], case.pass);
    assert_eq!(review["proposal"]["right_quote"], case.restriction);
    let accepted = review::adjudicate(
        &mut store,
        review["job_id"].as_i64().unwrap(),
        review["lease_token"].as_str().unwrap(),
        json!({"decision":"accept", "reason":"qualified","proposal_hash":review["proposal_hash"]}),
    )
    .unwrap();
    assert_eq!(accepted["status"], "linked");

    // A query naming only the pass now finds its restriction. Direct evidence
    // survives unchanged. The graph hit must not inherit the temporal grant.
    let assisted = read(case.name);
    assert_eq!(assisted["memory_count"], 2);
    assert_eq!(&assisted["candidates"][0], anchor);
    let peer = &assisted["candidates"][1];
    assert_eq!(peer["document_id"], rule["document_id"]);
    assert_eq!(peer["content"], case.restriction);
    assert_eq!(
        peer["via"],
        json!({"anchor_id":anchor["document_id"],"direction":"backlink",
        "kind":"qualifies","basis":"inferred","disposition":"supported"})
    );
    assert_eq!(peer["matched_queries"], json!([]));
    assert_eq!(peer["temporal"], false);
    assert_eq!(peer["previous"], json!([]));
    assert_eq!(peer["citations"], json!([]));
    assert!(!assisted.to_string().contains("Memo 3"));
    let reverse = read(case.time);
    assert_eq!(&reverse["candidates"][0], rule);
    assert_eq!(reverse["candidates"][1]["content"], case.pass);
    assert_eq!(reverse["candidates"][1]["via"]["direction"], "outgoing");

    let too_small = assisted["packet_chars"].as_u64().unwrap() as usize - 1;
    let clipped = recall(home.path(), case.name, &[OWNER], 8, too_small);
    assert_eq!(clipped["truncated"], true);
    assert_eq!(clipped["candidates"], direct["candidates"]);
    let one = recall(home.path(), case.name, &[OWNER], 1, 3500);
    assert_eq!(one["candidates"], direct["candidates"]);
    let negative = read(case.decoy_query);
    assert_eq!(negative["memory_count"], 1);
    assert_eq!(negative["candidates"][0]["content"], case.decoy);
    let shared = recall(home.path(), case.name, &[OWNER, GUEST], 8, 3500);
    assert_eq!(shared["candidates"], json!([]));
}

#[test]
fn english_pass_and_after_hours_rule() {
    compare(Case {
        pass: "The Nightjar pass grants entry to the East Quay conservatory.",
        name: "Nightjar",
        previous: "Visitors can enter the East Quay conservatory after sunset.",
        restriction: "Only staff can enter the East Quay conservatory after sunset.",
        time: "sunset",
        decoy: "The West Quay conservatory has a mirrored ceiling.",
        decoy_query: "mirrored",
    });
}

#[test]
fn chinese_pass_and_after_hours_rule() {
    compare(Case {
        pass: "持夜莺证可进入东码头温室。",
        name: "夜莺证",
        previous: "东码头温室日落后访客仍可入内。",
        restriction: "东码头温室日落后仅限员工入内。",
        time: "日落后",
        decoy: "西码头温室的天花板上有一面星形镜。",
        decoy_query: "星形镜",
    });
}

#[path = "support/graph_vault.rs"]
mod graph_vault;

#[derive(serde::Deserialize)]
struct DiscoveryCase<'a> {
    left: &'a str,
    right: &'a str,
    distractor: &'a str,
    forward: &'a str,
    reverse: &'a str,
    correction: &'a str,
    updated: &'a str,
    #[serde(default)]
    nearby: bool,
}

#[test]
fn bilingual_discovery_before_and_after_correction() {
    use graph_vault::{GUEST, OWNER, Vault, id, pair};
    use moon::{config, learning::budget::WorkerBudget};
    use rusqlite::Connection;

    let cases: Vec<DiscoveryCase> =
        serde_json::from_str(include_str!("fixtures/graph-identifiers.json")).unwrap();
    let mut misses = Vec::new();
    for case in cases {
        let mut v = Vault::new();
        let db = Connection::open(v.store.path()).unwrap();
        let mut cfg = config::init_automatic(v.store.path().parent().unwrap(), &[]).unwrap();
        // The two simulated days share a wall-clock ledger. The loops below
        // cap each day separately at 24 initial decisions and eight reviews.
        cfg.learning.daily_calls.as_mut().unwrap().links = 48;
        let policy = WorkerBudget::new(&cfg.learning, 48).unwrap();
        // Distant pairs are neither neighbours nor the oldest or midpoint sample.
        // The nearby control has no shared terms and relies on local sampling.
        if !case.nearby {
            v.fact(OWNER, "orchestra", "The concert opens on Saturday.", None);
        }
        let a = v.fact(OWNER, "subject", case.left, None);
        let guest = v.fact(GUEST, "unrelated", case.left, None);
        if !case.nearby {
            for i in 0..8 {
                v.fact(
                    OWNER,
                    &format!("archive:{i}"),
                    &format!("Parcel TK{i:04} is at reception."),
                    None,
                );
            }
        }
        let b = v.fact(OWNER, "location", case.right, None);
        let decoy = v.fact(OWNER, "other", case.distractor, None);
        for day in 1..=2 {
            v.reopen();
            v.store.set_worker_budget(policy);
            let (target, reverse) = if day == 1 {
                (b, case.reverse)
            } else {
                (
                    v.fact(OWNER, "location", case.correction, Some(b)),
                    case.updated,
                )
            };
            let mut nominations = 0;
            let mut negatives = 0;
            let mut decoys = 0;
            for _ in 0..24 {
                // Simulate hourly polls without changing priorities or pairs.
                db.execute(
                    "UPDATE relationship_discovery SET completed_at_ms=0,audit_at_ms=0",
                    [],
                )
                .unwrap();
                let p = v.next(None);
                if p["status"] == "idle" {
                    continue;
                }
                let hit = pair(&p, a, target);
                nominations += usize::from(hit);
                negatives += usize::from(!hit);
                if pair(&p, a, decoy) || pair(&p, target, decoy) {
                    decoys += 1;
                    if !case.nearby {
                        // Unrelated codes may still be sampled, never boosted.
                        let priority: i64 = db
                            .query_row(
                                "SELECT priority FROM relationship_jobs WHERE id=?1",
                                [id(&p)],
                                |r| r.get(0),
                            )
                            .unwrap();
                        assert_eq!(priority, 0, "{}", case.forward);
                    }
                }
                v.propose(&p, hit);
            }
            // Neither nomination nor an old approval may grant traversal.
            assert_eq!(v.recall(case.forward, &[OWNER]), vec![a]);
            assert_eq!(v.recall(reverse, &[OWNER]), vec![target]);
            let mut approvals = 0;
            for _ in 0..8 {
                let p = v.next(Some(&format!("2026-12-{day:02}")));
                if p["status"] == "idle" {
                    break;
                }
                assert!(pair(&p, a, target));
                v.approve(&p, "linked");
                approvals += 1;
            }
            let (pending, dirty, windows): (u32, u32, u32) = db.query_row(
                "SELECT (SELECT count(*) FROM relationship_jobs WHERE state IN ('l1','review','l2')),
                        (SELECT count(*) FROM relationship_pending),
                        (SELECT count(*) FROM relationship_discovery_windows WHERE before_id>0)",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).unwrap();
            eprintln!(
                "{} day={day} nominations={nominations} negatives={negatives} decoys={decoys} approvals={approvals} pending={pending} dirty={dirty} windows={windows}",
                case.forward
            );
            assert_eq!((pending, dirty, windows), (0, 0, 0));
            assert_eq!(nominations, approvals);
            assert_eq!(v.recall(case.forward, &[GUEST]), vec![guest]);
            assert!(v.recall(reverse, &[GUEST]).is_empty());
            if day == 2 {
                assert!(v.recall(case.reverse, &[OWNER]).is_empty());
            }
            for q in [case.forward, reverse] {
                assert!(v.recall(q, &[OWNER, GUEST]).is_empty());
                assert!(v.recall(q, &[]).is_empty());
            }
            if approvals == 0 {
                misses.push((case.forward, day));
            } else {
                assert_eq!(approvals, 1);
                assert_eq!(v.recall(case.forward, &[OWNER]), vec![a, target]);
                assert_eq!(v.recall(reverse, &[OWNER]), vec![a, target]);
            }
        }
    }
    assert!(misses.is_empty(), "missing nominations: {misses:?}");
}
