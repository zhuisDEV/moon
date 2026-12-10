use crate::{Store, audit, relationships::review, store::now_ms, weekly};
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};
use tempfile::tempdir;

const ACTOR: &str = "discord:10000000000000001";
const MIRA: &str = "Mira counted seven mirrors in the north telescope at noon.";
const ROWAN: &str = "Rowan counted eight mirrors in the north telescope at noon.";

fn job(p: &Value) -> i64 {
    p["job_id"].as_i64().unwrap()
}
fn lease(p: &Value) -> &str {
    p["lease_token"].as_str().unwrap()
}
fn weekly_changes(store: &mut Store, date: &str, changes: impl Fn(&Value) -> Value) {
    let next = |store: &mut Store| weekly::prepare(store, date, now_ms(), 8, 1, 2, 60000).unwrap();
    let p = next(store);
    assert_eq!(p["phase"], "propose");
    let proposal = changes(&p["snapshot"]);
    assert_eq!(
        weekly::propose(store, job(&p), lease(&p), proposal).unwrap()["status"],
        "review"
    );
    let r = next(store);
    assert_eq!(
        weekly::review(
            store,
            job(&r),
            lease(&r),
            json!({"decision":"accept","proposal_hash":r["proposal_hash"]})
        )
        .unwrap()["status"],
        "applied"
    );
}

fn seed_conflict_and_categories(store: &mut Store) -> (String, i64) {
    for text in [MIRA, ROWAN] {
        store.publish_memory(ACTOR, "fact", text, None).unwrap();
    }
    let p = review::prepare(store, "l1", 8, None, 60000, None, false).unwrap();
    let (l, r) = (&p["left"]["originals"][0], &p["right"]["originals"][0]);
    let propose = json!({"decision":"link","reason":"conflicting","kind":"contradicts","basis":"inferred",
        "direction":"left_to_right","left_reference":l["reference"],"left_quote":l["quote"],
        "right_reference":r["reference"],"right_quote":r["quote"]});
    assert_eq!(
        review::propose(store, job(&p), lease(&p), propose).unwrap()["status"],
        "queued"
    );
    let q = review::prepare(store, "l2", 8, Some("2026-12-05"), 60000, None, false).unwrap();
    assert_eq!(
        review::adjudicate(
            store,
            job(&q),
            lease(&q),
            json!({"decision":"accept","reason":"conflicting",
        "proposal_hash":q["proposal_hash"]})
        )
        .unwrap()["status"],
        "linked"
    );
    weekly_changes(store, "2026-12-06", |snap| {
        let members = snap["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["doc_id"].clone())
            .collect::<Vec<_>>();
        json!({"changes":[{"op":"create","members":members,"name":"Observatory notes"}],"reason":"clearer_navigation"})
    });
    weekly_changes(store, "2026-12-13", |snap| {
        let c = &snap["categories"][0];
        json!({"changes":[{"op":"split","category":{"reference":c["reference"],"revision":c["revision"]},"parts":[
            {"name":"Mira mirror observation","members":[c["members"][0]]},
            {"name":"Rowan mirror observation","members":[c["members"][1]]}]}],"reason":"distinct_subjects"})
    });
    (
        p["left"]["scope"].as_str().unwrap().into(),
        p["left"]["doc_id"].as_i64().unwrap(),
    )
}

/// This reader only understands the archive. It has no access to the vault.
fn read_offline(path: &Path) -> BTreeMap<String, Value> {
    let mut all = BTreeMap::new();
    let mut archive = tar::Archive::new(GzDecoder::new(File::open(path).unwrap()));
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        if entry.path().unwrap().extension().and_then(|v| v.to_str()) != Some("jsonl") {
            continue;
        }
        let mut data = String::new();
        entry.read_to_string(&mut data).unwrap();
        for line in data.lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            all.insert(v["id"].as_str().unwrap().into(), v);
        }
    }
    all
}

#[test]
fn offline_split_and_inferred_disagreement_have_originals_and_independent_receipts() {
    let home = tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let (scope, doc) = seed_conflict_and_categories(&mut store);
    // Explicit opt-in saves the verified synthetic fixture using the regular
    // exporter's private permissions and no-overwrite publication contract.
    let bundle = std::env::var_os("MOON_SYNTHETIC_AUDIT_EXAMPLE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.path().join("public.tar.gz"));
    audit::export(&store, &scope, &bundle).unwrap();
    audit::verify(&bundle, Some(&scope), None).unwrap();
    // Withdrawing either original also removes the other child's inherited
    // nonmember context from the new export. A prior download stays immutable.
    store.withdraw_publication(ACTOR, doc).unwrap();
    let later = home.path().join("after.tar.gz");
    audit::export(&store, &scope, &later).unwrap();
    let foreign = home.path().join("foreign.tar.gz");
    audit::export(&store, "other-owner", &foreign).unwrap();
    drop(store);
    assert!(read_offline(&foreign).is_empty());
    let new = read_offline(&later);
    assert!(new.values().all(|v| v["kind"] == "publication"));
    let offline = read_offline(&bundle);
    let edge = offline
        .values()
        .find(|r| r["kind"] == "relationship")
        .unwrap();
    assert_eq!(edge["relation"], "contradicts");
    assert_eq!(edge["basis"], "inferred");
    assert_eq!(edge["disposition"], "unresolved");
    let adjudication = &offline[edge["review"].as_str().unwrap()];
    assert_eq!(adjudication["attempts"][1]["phase"], "review");
    assert_eq!(adjudication["attempts"][1]["reason"], "conflicting");
    for (citation, wording) in edge["citations"]
        .as_array()
        .unwrap()
        .iter()
        .zip([MIRA, ROWAN])
    {
        let original = &offline[citation["original"].as_str().unwrap()];
        assert_eq!(original["text"], wording);
        let start = citation["start_byte"].as_u64().unwrap() as usize;
        let end = citation["end_byte"].as_u64().unwrap() as usize;
        assert_eq!(wording.get(start..end), citation["quote"].as_str());
    }
    let prior = offline
        .values()
        .find(|r| r["name"] == "Observatory notes")
        .unwrap();
    assert_eq!(prior["current"], false);
    assert_eq!(prior["successors"].as_array().unwrap().len(), 2);
    for successor in prior["successors"].as_array().unwrap() {
        let child = &offline[successor.as_str().unwrap()];
        assert_eq!(child["members"].as_array().unwrap().len(), 1);
        assert_eq!(child["context"].as_array().unwrap().len(), 2);
        let receipt = &offline[child["review"].as_str().unwrap()];
        assert_eq!(receipt["kind"], "weekly_review");
        assert_eq!(receipt["attempts"][0]["phase"], "propose");
        assert_eq!(receipt["attempts"][1]["phase"], "review");
        assert_eq!(receipt["effects"].as_array().unwrap().len(), 2);
    }
    let rendered = serde_json::to_string(&offline).unwrap();
    assert!(!rendered.contains("lease_token") && !rendered.contains(ACTOR));
}

#[test]
fn negative_relationship_review_never_implies_an_edge_or_survives_withdrawal() {
    let tmp = tempdir().unwrap();
    let mut store = Store::open(tmp.path().join("moon.sqlite"), 8).unwrap();
    for text in [MIRA, ROWAN] {
        store.publish_memory(ACTOR, "fact", text, None).unwrap();
    }
    let packet = review::prepare(&mut store, "l1", 2, None, 60000, None, false).unwrap();
    review::propose(
        &mut store,
        job(&packet),
        lease(&packet),
        json!({"decision":"none","reason":"insufficient_evidence"}),
    )
    .unwrap();
    let scope = packet["left"]["scope"].as_str().unwrap();
    let archive = tmp.path().join("negative.tar.gz");
    audit::export(&store, scope, &archive).unwrap();
    let rows = read_offline(&archive);
    assert!(!rows.values().any(|v| v["kind"] == "relationship"));
    let review = rows
        .values()
        .find(|v| v["kind"] == "relationship_review")
        .unwrap();
    assert_eq!(review["state"], "dismissed");
    assert_eq!(review["attempts"][0]["reason"], "insufficient_evidence");
    store
        .withdraw_publication(ACTOR, packet["left"]["doc_id"].as_i64().unwrap())
        .unwrap();
    let after = tmp.path().join("withdrawn.tar.gz");
    audit::export(&store, scope, &after).unwrap();
    assert!(
        !read_offline(&after)
            .values()
            .any(|v| v["kind"] == "relationship_review")
    );
}

#[test]
fn earlier_and_partially_erased_reviews_disclose_only_traceable_effects() {
    let home = tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let (scope, _) = seed_conflict_and_categories(&mut store);
    // Mimic an existing schema-24 grouping and a later, partially purged set.
    // A missing mapping has exactly the effect of a deleted topic reason row.
    store
        .connection
        .execute_batch(
            "UPDATE weekly_category_revisions SET review_batch_id=NULL
        WHERE action='create' OR name='Rowan mirror observation';",
        )
        .unwrap();
    let path = home.path().join("fragment.tar.gz");
    audit::export(&store, &scope, &path).unwrap();
    let result = read_offline(&path);
    assert_eq!(
        result
            .values()
            .filter(|v| v["kind"] == "category_revision")
            .count(),
        3
    );
    assert!(!result.values().any(|v| v["kind"] == "weekly_review"));
    for category in result.values().filter(|v| v["kind"] == "category_revision") {
        assert!(category["review"].is_null());
    }
}
