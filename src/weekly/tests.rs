use super::*;
use tempfile::{TempDir, tempdir};

const ACTOR: &str = "discord:10000000000000001";
const WEEK: &str = "2026-04-05";
const NEXT: &str = "2026-04-12";

fn fixture(words: &[&str]) -> (TempDir, Store) {
    let temp = tempdir().unwrap();
    let mut s = Store::open(temp.path().join("moon.sqlite"), 8).unwrap();
    for text in words {
        s.publish_memory(ACTOR, "fact", text, None).unwrap();
    }
    (temp, s)
}
fn claim(s: &mut Store, date: &str, max_batches: usize, calls: usize) -> Value {
    prepare(s, date, now_ms(), 8, max_batches, calls, 300_000).unwrap()
}
fn id(packet: &Value) -> i64 {
    packet["job_id"].as_i64().unwrap()
}
fn token(packet: &Value) -> &str {
    packet["lease_token"].as_str().unwrap()
}
fn create(packet: &Value, name: &str) -> Value {
    json!({"reason":"clearer_navigation","changes":[{"op":"create","name":name,
        "members":packet["snapshot"]["records"].as_array().unwrap().iter().map(|d|d["doc_id"].clone()).collect::<Vec<_>>()}]})
}
fn verdict(packet: &Value) -> Value {
    json!({"decision":"accept","proposal_hash":packet["proposal_hash"]})
}
fn unchanged() -> Value {
    json!({"changes":[],"reason":"unchanged"})
}

#[test]
fn weekly_review_reopens_between_calls_and_preserves_one_effect_on_replay() {
    let (home, mut s) = fixture(&["The alpine lens is blue.", "The alpine filter is green."]);
    let p = claim(&mut s, WEEK, 1, 4);
    assert_eq!(p["phase"], "propose");
    let proposal = create(&p, "Alpine optics");
    assert_eq!(
        propose(&mut s, id(&p), token(&p), proposal.clone()).unwrap()["status"],
        "review"
    );
    assert_eq!(
        propose(&mut s, id(&p), token(&p), proposal.clone()).unwrap()["status"],
        "replayed"
    );
    assert!(propose(&mut s, id(&p), token(&p), unchanged()).is_err());
    assert_eq!(status(&s).unwrap()["accepted_changes"], 0);
    drop(s);
    let mut s = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let r = claim(&mut s, WEEK, 1, 4);
    assert_eq!(r["phase"], "review");
    assert_eq!(r["snapshot"], p["snapshot"]);
    assert_eq!(r["proposal"], proposal);
    let mut forged = verdict(&r);
    forged["proposal_hash"] = json!("0".repeat(64));
    assert!(review(&mut s, id(&r), token(&r), forged).is_err());
    assert_eq!(
        review(&mut s, id(&r), token(&r), verdict(&r)).unwrap()["status"],
        "applied"
    );
    assert_eq!(
        review(&mut s, id(&r), token(&r), verdict(&r)).unwrap()["status"],
        "replayed"
    );
    assert_eq!(claim(&mut s, WEEK, 32, 128)["status"], "budget");
    let next = claim(&mut s, NEXT, 1, 4);
    assert_eq!(next["snapshot"]["categories"].as_array().unwrap().len(), 1);
    assert_eq!(
        propose(&mut s, id(&next), token(&next), proposal).unwrap()["status"],
        "unchanged"
    );
    assert_eq!(status(&s).unwrap()["accepted_changes"], 1);
}

#[test]
fn weekly_cutoff_call_budget_fallback_and_prior_week_resumption_are_fenced() {
    let (_t, mut s) = fixture(&["A telescopic tripod is portable."]);
    let before = 1;
    assert_eq!(
        prepare(&mut s, WEEK, before, 8, 2, 1, 60000).unwrap()["status"],
        "idle"
    );
    assert_eq!(claim(&mut s, WEEK, 8, 8)["status"], "idle"); // same civil date freezes cutoff
    let p = claim(&mut s, NEXT, 2, 1);
    let op = create(&p, "Equipment");
    assert_eq!(
        propose(&mut s, id(&p), token(&p), op).unwrap()["status"],
        "review"
    );
    assert_eq!(claim(&mut s, NEXT, 2, 4)["status"], "budget");
    let r = claim(&mut s, "2026-04-19", 2, 4);
    assert_eq!(r["job_id"], p["job_id"]);
    assert_eq!(r["use_fallback"], false);
    assert_eq!(
        fail(&mut s, id(&r), token(&r), true).unwrap()["status"],
        "retry"
    );
    let retry = claim(&mut s, "2026-04-19", 2, 4);
    assert_eq!(retry["use_fallback"], true);
    assert_eq!(retry["attempt"], 2);
    assert!(review(&mut s, id(&r), token(&r), verdict(&r)).is_err());
    assert_eq!(
        review(&mut s, id(&retry), token(&retry), verdict(&retry)).unwrap()["status"],
        "applied"
    );
    assert_eq!(claim(&mut s, WEEK, 2, 4)["status"], "idle");
}

#[test]
fn invalid_atomic_set_and_stale_originals_commit_no_navigation() {
    let (_t, mut s) = fixture(&["The southern atlas uses plate 74."]);
    let p = claim(&mut s, WEEK, 1, 4);
    let mut bad = create(&p, "Atlas plates");
    bad["changes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"op":"create","name":"Outside","members":[999999]}));
    assert!(propose(&mut s, id(&p), token(&p), bad).is_err());
    let proposal = create(&p, "Atlas plates");
    assert_eq!(
        propose(&mut s, id(&p), token(&p), proposal).unwrap()["status"],
        "review"
    );
    let r = claim(&mut s, WEEK, 1, 4);
    s.withdraw_publication(
        ACTOR,
        p["snapshot"]["records"][0]["doc_id"].as_i64().unwrap(),
    )
    .unwrap();
    assert_eq!(
        review(&mut s, id(&r), token(&r), verdict(&r)).unwrap()["status"],
        "stale"
    );
    assert_eq!(status(&s).unwrap()["accepted_changes"], 0);
    assert_eq!(
        s.connection
            .query_row(
                "SELECT count(*) FROM weekly_batches WHERE proposal_json IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    assert_eq!(
        s.connection
            .query_row("SELECT count(*) FROM weekly_categories", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn expired_lease_is_distinct_from_backend_failure_and_dirty_rotation_makes_progress() {
    let (_t, mut s) = fixture(&[
        "The amber iris has twelve petals.",
        "The scarlet iris has six petals.",
        "The blue iris has three petals.",
    ]);
    let prep = |s: &mut Store, date| prepare(s, date, now_ms(), 1, 1, 3, 60000).unwrap();
    let first = prep(&mut s, WEEK);
    assert_eq!(prep(&mut s, WEEK)["status"], "busy");
    s.connection
        .execute(
            "UPDATE weekly_attempts SET lease_until_ms=0 WHERE token=?1",
            [token(&first)],
        )
        .unwrap();
    assert_eq!(
        propose(&mut s, id(&first), token(&first), unchanged()).unwrap()["status"],
        "stale"
    );
    let second = prep(&mut s, WEEK);
    assert_eq!(second["attempt"], 2);
    assert_eq!(second["use_fallback"], false);
    assert_eq!(
        propose(&mut s, id(&second), token(&second), unchanged()).unwrap()["status"],
        "unchanged"
    );
    assert_eq!(status(&s).unwrap()["dirty_records"], 2);
    let another = prep(&mut s, NEXT);
    assert_ne!(
        another["snapshot"]["records"][0]["reference"],
        first["snapshot"]["records"][0]["reference"]
    );
}

#[test]
fn one_anchor_offers_complete_disjoint_categories_for_a_reviewed_merge() {
    let (_home, mut s) = fixture(&[
        "A meridian lens uses a quartz calibration card.",
        "A meridian clock uses a brass tuning fork.",
    ]);
    let prep = |s: &mut Store, date| prepare(s, date, now_ms(), 1, 2, 4, 60_000).unwrap();
    for name in ["Instrument checks", "Instrument checklists"] {
        let packet = prep(&mut s, WEEK);
        assert_eq!(packet["snapshot"]["records"].as_array().unwrap().len(), 1);
        let proposal = create(&packet, name);
        propose(&mut s, id(&packet), token(&packet), proposal).unwrap();
        let r = prep(&mut s, WEEK);
        assert_eq!(
            review(&mut s, id(&r), token(&r), verdict(&r)).unwrap()["status"],
            "applied"
        );
    }
    let p = prep(&mut s, NEXT);
    assert_eq!(p["snapshot"]["records"].as_array().unwrap().len(), 2);
    let offered: Vec<_> = p["snapshot"]["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| json!({"reference":c["reference"],"revision":c["revision"]}))
        .collect();
    assert_eq!(offered.len(), 2);
    let merge = json!({"reason":"duplicate_categories","changes":[
        {"op":"merge","name":"Instrument calibration","categories":offered}]});
    propose(&mut s, id(&p), token(&p), merge).unwrap();
    let r = prep(&mut s, NEXT);
    assert_eq!(
        review(&mut s, id(&r), token(&r), verdict(&r)).unwrap()["status"],
        "applied"
    );
    assert_eq!(status(&s).unwrap()["accepted_changes"], 3);
}
