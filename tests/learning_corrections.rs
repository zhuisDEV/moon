//! Find correction targets through the same scoped queue and lookup as the
//! adapter. The proposed changes are scripted; admission and validation are real.
use assert_cmd::Command;
use moon::{
    ContextRequest, EvidenceInput, SearchMode, Store,
    learning::PrepareRequest,
    memory::IntakeMode,
    recall::{RecallQuery, RecallRequest},
    relationships::review,
};
use serde_json::{Value, json};
use std::path::Path;

const A: &str = "openclaw:worker-a";
const B: &str = "openclaw:worker-b";

fn queue(store: &mut Store, sender: &str, at: i64, text: &str) -> Value {
    let key = format!("{at:064x}");
    let session = format!("turn-{at}");
    let owners = [A.to_owned(), B.to_owned()];
    store
        .bind_turn_owners(&key, &owners, sender, &owners)
        .unwrap();
    let scope = store.admitted_memory_scope(&key, &session).unwrap();
    store
        .record_turn_intake(
            EvidenceInput {
                session_id: session.clone(),
                scope: scope.clone(),
                title: None,
                content: format!("User:\n{text}"),
                completed_at_ms: at,
                metadata_json: "{}".into(),
            },
            Some(&key),
            IntakeMode::QueueL1,
        )
        .unwrap();
    let job = store.l1_prepare(None, 60_000).unwrap();
    assert_eq!(job["session_id"], session);
    assert_eq!(job["verified_sender"], sender);
    assert_eq!(job["user_text"], text);
    assert_eq!(job["scope"], scope);
    job
}

fn proposal(key: &str, text: &str, replaces: Option<i64>) -> Value {
    json!({"canonical_key":key,"content":text,"evidence_quote":text,"supersedes_document_id":replaces})
}

fn apply(store: &mut Store, job: &Value, proposals: Value) -> anyhow::Result<Value> {
    store.l1_apply(
        job["session_id"].as_str().unwrap(),
        job["lease_token"].as_str().unwrap(),
        serde_json::from_value(proposals).unwrap(),
    )
}

fn related(home: &Path, scope: &str, query: &str) -> Vec<Value> {
    let response = Command::new(assert_cmd::cargo::cargo_bin!("moon"))
        .arg("--home")
        .arg(home)
        .arg("--database")
        .arg(home.join("moon.sqlite"))
        .args([
            "--dimensions",
            "8",
            "--json",
            "learning",
            "related",
            "--scope",
            scope,
            "--query-stdin",
            "--limit",
            "32",
            "--max-chars",
            "16000",
        ])
        .write_stdin(query)
        .assert()
        .success();
    let packet: Value = serde_json::from_slice(&response.get_output().stdout).unwrap();
    packet["memories"].as_array().unwrap().clone()
}

#[test]
fn a_queued_correction_retains_only_the_right_speakers_history() {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let original = "Equipment QR7421 is stored in the east wing.";
    let near = "Equipment QR7422 is stored in the west wing.";
    let other = "Equipment QR7421 is stored on the ground floor.";
    let change = "设备QR7421已移至南楼。";
    let key = "inventory:location";
    for (at, sender, label, text) in [
        (10, A, key, original),
        (20, A, "spares:location", near),
        (30, B, key, other),
    ] {
        let job = queue(&mut store, sender, at, text);
        apply(&mut store, &job, json!([proposal(label, text, None)])).unwrap();
    }
    let correction = queue(&mut store, A, 50, change);
    let scope = correction["scope"].as_str().unwrap();
    let find = |query| related(home.path(), scope, query);
    for query in ["qr7421", change, "Reassign QR7421 to another building."] {
        let matches = find(query);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["content"], original);
        assert_eq!(matches[0]["citations"][0]["quote"], original);
    }
    assert!(find("QR7423").is_empty());
    let target = find(change).remove(0);
    let old_id = target["document_id"].as_i64().unwrap();
    let update = json!([proposal(
        target["canonical_key"].as_str().unwrap(),
        change,
        Some(old_id)
    )]);
    apply(&mut store, &correction, update.clone()).unwrap();
    assert_eq!(
        apply(&mut store, &correction, update).unwrap()["status"],
        "committed"
    );
    let current = find(change);
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["content"], change);
    let new_id = current[0]["document_id"].as_i64().unwrap();
    assert_ne!(new_id, old_id);

    // An out-of-order retry and another speaker with the same owners and key
    // cannot reuse the head ID. A refusal also leaves the lease unconsumed.
    for (at, speaker) in [(40, A), (60, B)] {
        let late = queue(&mut store, speaker, at, original);
        if speaker == B {
            let theirs = related(home.path(), late["scope"].as_str().unwrap(), change);
            assert_eq!(theirs.len(), 1);
            assert_eq!(theirs[0]["content"], other);
        }
        assert!(
            apply(
                &mut store,
                &late,
                json!([proposal(key, original, Some(new_id))])
            )
            .is_err()
        );
        apply(&mut store, &late, json!([])).unwrap();
    }
    let recall = |audience: &[&str], allow_originals| {
        store
            .recall_candidates(
                &RecallRequest {
                    queries: vec![RecallQuery {
                        text: change.into(),
                        temporal: true,
                    }],
                    mode: SearchMode::Lexical,
                    audience: audience.iter().map(|r| r.to_string()).collect(),
                    allow_originals,
                    limit: 8,
                    max_chars: 3500,
                    observe: false,
                },
                None,
            )
            .unwrap()
    };
    let plain = recall(&[A, B], false);
    assert_eq!(plain.candidates[0].claim.document_id, new_id);
    assert!(plain.candidates[0].previous.is_empty());
    let history = recall(&[A, B], true);
    let earlier = &history.candidates[0].previous;
    assert_eq!(earlier.len(), 1);
    assert_eq!(earlier[0].document_id, old_id);
    assert_eq!(earlier[0].verified_sender.as_deref(), Some(A));
    assert_eq!(earlier[0].citations[0].quote, original);
    assert!(
        recall(&[A, B, "openclaw:guest"], true)
            .candidates
            .is_empty()
    );
    assert!(store.health().unwrap().ok);
}

#[test]
fn changed_dates_do_not_hide_english_or_unsegmented_chinese_subjects() {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let entries = [
        (
            "observatory:visits",
            "滨江天文台原来每月第二个周六举办观测。",
        ),
        ("gallery:visits", "滨江美术馆原来每月第二个周六举办展览。"),
        (
            "botany:panel",
            "The greenhouse panel PG-443 must be inspected every Tuesday.",
        ),
    ];
    let text = entries.map(|(_, t)| t).join("\n");
    let job = queue(&mut store, A, 1, &text);
    apply(
        &mut store,
        &job,
        json!(entries.map(|(k, t)| proposal(k, t, None))),
    )
    .unwrap();
    for (query, key) in [
        (
            "更正一下，滨江天文台现在改到星期五晚上举办观测。",
            "observatory:visits",
        ),
        (
            "Correction: the greenhouse panel inspections have moved to Wednesday.",
            "botany:panel",
        ),
    ] {
        let found = store
            .learning_related(job["scope"].as_str().unwrap(), query, 1, 1024)
            .unwrap();
        assert_eq!(found["memories"][0]["canonical_key"], key);
    }
    // A second unrelated code in a multi-turn L2 window is not a reason
    // to discard the matching subject of this first correction.
    queue(
        &mut store,
        A,
        2,
        "The greenhouse panel inspections have moved to Wednesday.",
    );
    queue(&mut store, A, 3, "The supplier will ship MC-871 overnight.");
    let packet = store
        .learning_prepare(&PrepareRequest {
            run_key: "mixed-window".into(),
            rule_version: String::new(),
            review_session: None,
            occurrence: None,
            limit: 8,
            max_chars: 16_000,
            lease_ms: 60_000,
            max_attempts: 3,
            before_ms: None,
            after_ms: Some(2),
            preview: true,
        })
        .unwrap();
    assert_eq!(packet["memories"][0]["canonical_key"], "botany:panel");
    assert!(
        packet["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["session_id"] == "turn-1" && e["selected"] == false)
    );
}

#[test]
fn lexical_fallback_matches_whole_identifiers_inside_han_without_guessing_digits() {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let private = "封签RY8641存放在南库。";
    let job = queue(&mut store, A, 1, private);
    apply(
        &mut store,
        &job,
        json!([proposal("south:storage", private, None)]),
    )
    .unwrap();
    let public = "Seal RY8642 is at the front desk.";
    store.publish_memory(A, "fact", public, None).unwrap();
    let recall = |query: &str, readers: &[&str]| {
        store
            .recall_candidates(
                &RecallRequest {
                    queries: vec![RecallQuery {
                        text: query.into(),
                        temporal: false,
                    }],
                    audience: readers.iter().map(|r| r.to_string()).collect(),
                    mode: SearchMode::Lexical,
                    limit: 8,
                    max_chars: 3500,
                    allow_originals: false,
                    observe: false,
                },
                None,
            )
            .unwrap()
    };
    assert!(store.vault_search("RY8641").unwrap().is_empty());
    assert_eq!(store.vault_search("RY8642").unwrap()[0].excerpt, public);
    let exact = recall("ry8641", &[A]);
    assert_eq!(exact.candidates.len(), 1);
    assert_eq!(exact.candidates[0].claim.content, private);
    assert!(recall("RY8641", &[]).candidates.is_empty());
    for query in ["RY8643", "RY864", "RY8641A", "封签RY8643存放在南库。"] {
        assert!(recall(query, &[A]).candidates.is_empty(), "{query}");
        assert!(store.vault_search(query).unwrap().is_empty(), "{query}");
    }
    let req = ContextRequest {
        query: "RY8641".into(),
        mode: SearchMode::Lexical,
        scope: None,
        limit: 8,
        max_chars: 3500,
        evidence_per_memory: 0,
    };
    let context = store
        .assemble_audience_context(&req, None, &[A.to_owned()])
        .unwrap();
    assert_eq!(context.memories.len(), 1);
    assert_eq!(context.memories[0].content, private);
}

fn fill_recency_window(store: &mut Store) {
    for batch in 0..16 {
        let lines: Vec<_> = (0..32)
            .map(|i| format!("Report {} is archived.", batch * 32 + i))
            .collect();
        let job = queue(store, A, batch + 2, &lines.join("\n"));
        let proposals: Vec<_> = lines
            .iter()
            .enumerate()
            .map(|(i, line)| proposal(&format!("archive:{batch}:{i}"), line, None))
            .collect();
        apply(store, &job, json!(proposals)).unwrap();
    }
}

#[test]
fn a_distant_implicit_correction_can_find_a_whole_code_across_languages() {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let text = "Collect RM-728 at the boathouse.";
    let seed = queue(&mut store, A, 1, text);
    apply(
        &mut store,
        &seed,
        json!([proposal("launch:pickup", text, None)]),
    )
    .unwrap();
    let poll = review::prepare(&mut store, "l1", 4, None, 60_000, None, false).unwrap();
    assert_eq!(poll["status"], "idle");
    fill_recency_window(&mut store);

    // No shared subject words, explicit correction command or supplied target ID.
    let change = "凭rm-728现在去盐仓领取。";
    let job = queue(&mut store, A, 30, change);
    let scope = job["scope"].as_str().unwrap();
    let candidates = related(home.path(), scope, change);
    assert_eq!(candidates.len(), 1);
    let old = &candidates[0];
    assert_eq!(old["content"], text);
    assert!(related(home.path(), scope, "RM_728").is_empty());
    assert!(related(home.path(), scope, "RM-729").is_empty());
    apply(
        &mut store,
        &job,
        json!([proposal(
            old["canonical_key"].as_str().unwrap(),
            change,
            old["document_id"].as_i64()
        )]),
    )
    .unwrap();
    let current = related(home.path(), scope, "RM-728");
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["content"], change);
}

#[test]
fn indexed_subjects_survive_a_full_recency_window_without_expanding_it() {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let original = "保税仓库的巡检设备WQ9018由日班交接。";
    let seed = queue(&mut store, A, 1, original);
    apply(
        &mut store,
        &seed,
        json!([proposal("warehouse:wq9018", original, None)]),
    )
    .unwrap();
    // Real graph discovery indexes the first record even with no pair to judge.
    let poll = review::prepare(&mut store, "l1", 4, None, 60_000, None, false).unwrap();
    assert_eq!(poll["status"], "idle");
    fill_recency_window(&mut store);
    let scope = seed["scope"].as_str().unwrap();
    let results = related(home.path(), scope, "设备WQ9018改为夜班交接。");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["content"], original);
    assert!(related(home.path(), scope, "设备WQ9019改为夜班交接。").is_empty());
    let changed = "巡检设备WQ9019改为夜班交接。";
    let job = queue(&mut store, A, 30, &format!("编号WQ9018有误，{changed}"));
    let target = related(home.path(), scope, job["user_text"].as_str().unwrap()).remove(0);
    apply(
        &mut store,
        &job,
        json!([proposal(
            target["canonical_key"].as_str().unwrap(),
            changed,
            target["document_id"].as_i64()
        )]),
    )
    .unwrap();
    // The key stays stable across the correction. Its obsolete code cannot
    // nominate the new body as an exact match to the old identifier.
    assert!(related(home.path(), scope, "WQ9018").is_empty());
    assert_eq!(related(home.path(), scope, "WQ9019")[0]["content"], changed);
}

#[test]
fn recent_hints_require_a_matching_live_lease_and_never_expand_ordinary_lookup() {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let day = 86_400_000;
    for (at, sender, text) in [
        (1, A, "The bronze statue dates to antiquity."),
        (day + 10, A, "Maple leaves dry in winter."),
        (day + 20, A, "Our office has a courtyard."),
        (day + 30, A, "The mill has a grey roof."),
        (day + 40, A, "Sparrow's shared desk faces the river."),
        (day + 50, B, "The studio overlooks a wheat field."),
        (day + 90, A, "The next day's arrival is still ahead."),
    ] {
        let job = queue(&mut store, sender, at, text);
        apply(
            &mut store,
            &job,
            json!([proposal(&format!("fixture:item-{at}"), text, None)]),
        )
        .unwrap();
    }
    let query = "麻雀的共用办公桌现在面向大门。";
    let job = queue(&mut store, A, day + 60, query);
    let scope = job["scope"].as_str().unwrap();
    let session = job["session_id"].as_str().unwrap();
    let hints = |s: &Store, text: &str, id: &str, token: &str| {
        s.learning_related_for_turn(scope, text, 32, 16000, Some((id, token)))
            .unwrap()
    };
    let token = job["lease_token"].as_str().unwrap();
    assert!(related(home.path(), scope, query).is_empty());
    for reply in [
        hints(&store, query, session, "stale"),
        hints(&store, "麻雀的共用办公桌现在", session, token),
        hints(&store, query, "other", token),
        hints(&store, "别人更新了他们的花园。", session, token),
    ] {
        assert_eq!(reply, json!({"memories":[]}));
    }
    let result = hints(&store, query, session, token);
    assert_eq!(result["recent_only"], true);
    let recent = result["memories"].as_array().unwrap();
    assert_eq!(recent.len(), 3);
    assert_eq!(
        recent
            .iter()
            .map(|m| m["observed_at_ms"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![day + 40, day + 30, day + 20]
    );
    apply(&mut store, &job, json!([])).unwrap();
    assert_eq!(hints(&store, query, session, token), json!({"memories":[]}));
    for (at, text) in [
        (day + 100, "设备QR7423已经搬到楼下。"),
        (day + 110, "新地址。"),
        (day * 3, query),
    ] {
        let next = queue(&mut store, A, at, text);
        assert_eq!(
            hints(
                &store,
                text,
                next["session_id"].as_str().unwrap(),
                next["lease_token"].as_str().unwrap()
            ),
            json!({"memories":[]})
        );
        apply(&mut store, &next, json!([])).unwrap();
    }
}

#[test]
fn a_changed_code_needs_independent_subject_terms_for_comparison() {
    let home = tempfile::tempdir().unwrap();
    let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    for (at, key, text) in [
        (
            10,
            "atlas:contract",
            "The billing code for Atlas Survey is RP-719.",
        ),
        (20, "team:locker", "Locker ALPHA-717 is upstairs."),
        (30, "garden:code", "Lotus Gardens has a new label WX33."),
    ] {
        let j = queue(&mut store, A, at, text);
        apply(&mut store, &j, json!([proposal(key, text, None)])).unwrap();
    }
    let text = "Atlas Survey 的账单代码改成 RP-791。";
    let j = queue(&mut store, A, 40, text);
    let scope = j["scope"].as_str().unwrap();
    assert!(related(home.path(), scope, text).is_empty());
    let hints = store
        .learning_related_for_turn(
            scope,
            text,
            32,
            16000,
            j["session_id"].as_str().zip(j["lease_token"].as_str()),
        )
        .unwrap();
    assert_eq!(hints["recent_only"], true);
    assert_eq!(hints["memories"].as_array().unwrap().len(), 1);
    assert_eq!(hints["memories"][0]["canonical_key"], "atlas:contract");
    apply(&mut store, &j, json!([])).unwrap();
    let new = "Locker ALPHA-718 is on the east side.";
    let j = queue(&mut store, A, 50, new);
    let missing = store
        .learning_related_for_turn(
            scope,
            new,
            32,
            16000,
            j["session_id"].as_str().zip(j["lease_token"].as_str()),
        )
        .unwrap();
    assert_eq!(missing, json!({"memories":[]}));
}

#[test]
fn shortcut_revalidates_the_same_head_when_its_status_changes_midturn() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("moon.sqlite");
    let mut store = Store::open(&path, 8).unwrap();
    let old = "The gallery normally opens at nine.";
    let new = "The gallery normally opens at ten.";
    let first = queue(&mut store, A, 10, old);
    apply(
        &mut store,
        &first,
        json!([proposal("gallery:open", old, None)]),
    )
    .unwrap();
    let j = queue(&mut store, A, 20, new);
    let scope = j["scope"].as_str().unwrap();
    let head = related(temp.path(), scope, new)[0]["document_id"]
        .as_i64()
        .unwrap();
    let mut update = proposal("gallery:open", new, Some(head));
    update["verbatim_replacement"] = json!(true);
    let submit = |store: &mut Store| apply(store, &j, json!([update]));
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        "UPDATE memory_items SET valid_until_ms=5000 WHERE document_id=?1",
        [head],
    )
    .unwrap();
    assert!(submit(&mut store).is_err());
    db.execute(
        "UPDATE memory_items SET valid_until_ms=NULL WHERE document_id=?1",
        [head],
    )
    .unwrap();
    db.execute("INSERT INTO learning_runs(run_id,run_key,scope,status,created_at_ms,snapshot_hash,snapshot_json)
        VALUES('late-review','late',?1,'committed',30,'fixture','{}')",[scope]).unwrap();
    db.execute("INSERT INTO learning_reviews(run_id,document_id,scope,canonical_key,reason_hash,reason,evidence_ids_json,created_at_ms)
        VALUES('late-review',?1,?2,'gallery:open','fixture','conflicting evidence','[]',30)",rusqlite::params![head,scope]).unwrap();
    assert!(submit(&mut store).is_err());
    assert_eq!(related(temp.path(), scope, new)[0]["content"], old);
    apply(&mut store, &j, json!([])).unwrap();
}
