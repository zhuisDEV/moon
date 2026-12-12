use super::*;
use crate::EvidenceInput;
use crate::chunking::sha256_hex;
use crate::memory::IntakeMode;
use crate::source_learning::SourcePrepareRequest;
use crate::topics::TopicPrepareRequest;
use crate::vault_write::VaultWriteInput;
use serde_json::json;

const ACTOR: &str = "discord:100000000000000011";
const OTHER: &str = "discord:100000000000000012";

fn pub_id(store: &mut Store, text: &str) -> i64 {
    store.publish_memory(ACTOR, "fact", text, None).unwrap()["document_id"]
        .as_i64()
        .unwrap()
}
fn fetch(store: &Store, id: i64) -> Option<Endpoint> {
    endpoint(&store.connection.unchecked_transaction().unwrap(), id).unwrap()
}
fn judge(left: &Endpoint, right: &Endpoint, kind: &str) -> Judgement {
    let [a, b] = [&left.originals[0], &right.originals[0]];
    Judgement {
        kind: kind.into(),
        basis: "inferred".into(),
        disposition: if kind == "contradicts" {
            "unresolved"
        } else {
            "supported"
        }
        .into(),
        left_reference: a.reference.clone(),
        left_quote: a.quote.clone(),
        right_reference: b.reference.clone(),
        right_quote: b.quote.clone(),
    }
}
fn record(store: &Store, left: &Endpoint, right: &Endpoint, j: &Judgement) -> Result<()> {
    let tx = store.connection.unchecked_transaction()?;
    record_link(&tx, left, right, j)?;
    tx.commit()?;
    Ok(())
}
fn explicit(store: &mut Store, actor: &str, text: &str, prior: Option<&str>) -> (i64, String) {
    let session = format!(
        "relationship-test/{}",
        sha256_hex(&format!("{actor}/{text}"))
    );
    let key = sha256_hex(&session);
    let readers = vec![actor.to_string()];
    store
        .bind_turn_owners(&key, &readers, actor, &readers)
        .unwrap();
    let scope = store.admitted_memory_scope(&key, &session).unwrap();
    let cmd = prior.map_or("Remember".into(), |r| format!("Correct {r}"));
    store
        .record_turn_intake(
            EvidenceInput {
                session_id: session,
                scope,
                title: None,
                content: format!("User:\n{cmd}: {text}"),
                completed_at_ms: if prior.is_some() { 2345 } else { 1234 },
                metadata_json: r#"{"source":"openclaw","session_key":"test"}"#.into(),
            },
            Some(&key),
            IntakeMode::ExplicitWrite,
        )
        .unwrap();
    let receipt = store
        .vault_write(&VaultWriteInput {
            admission_key: key,
            text: text.into(),
            evidence_quote: text.into(),
            expected_revision: prior.map(String::from),
        })
        .unwrap();
    let rev = receipt["record"]["revision"].as_str().unwrap();
    let id = store
        .connection
        .query_row(
            "SELECT document_id FROM vault_write_revisions WHERE 'moon:rev:'||revision_nonce=?1",
            [rev],
            |r| r.get(0),
        )
        .unwrap();
    (id, rev.into())
}

#[test]
fn public_projection_and_backlink_share_one_judgement_and_withdraw_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let a = pub_id(&mut s, "River access closes on Fridays.");
    let b = pub_id(&mut s, "River access stays open on Fridays.");
    let (l, r) = (fetch(&s, a).unwrap(), fetch(&s, b).unwrap());
    let j = judge(&l, &r, "contradicts");
    record(&s, &l, &r, &j).unwrap();
    record(&s, &l, &r, &j).unwrap();
    assert_eq!(
        s.connection
            .query_row("SELECT count(*) FROM vault_relationships", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let f = s.vault_public_relations(&l.reference).unwrap();
    let bk = s.vault_public_relations(&r.reference).unwrap();
    assert_eq!((f.len(), bk.len()), (1, 1));
    assert_eq!((f[0].direction, bk[0].direction), ("outgoing", "backlink"));
    assert_eq!(f[0].basis, "inferred");
    assert_eq!(bk[0].disposition, "unresolved");
    assert_eq!(bk[0].reference, l.reference);
    assert_eq!(f[0].citations[1].quote, r.text);
    assert_eq!(bk[0].citations[1].reference, r.reference);
    assert!(s.vault_relations("another-scope", a).unwrap().is_empty());
    assert!(
        s.vault_public_relations(&format!("{}bad", l.reference))
            .unwrap()
            .is_empty()
    );
    s.withdraw_publication(ACTOR, b).unwrap();
    assert!(record(&s, &l, &r, &j).is_err());
    assert!(s.vault_public_relations(&l.reference).unwrap().is_empty());
    assert!(s.vault_public_relations(&r.reference).unwrap().is_empty());
}

#[test]
fn private_qualification_obeys_exact_speaker_and_revision() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let (a, revision) = explicit(&mut s, ACTOR, "I prefer SQLite.", None);
    let (b, _) = explicit(&mut s, ACTOR, "My preference applies only to Moon.", None);
    let (c, _) = explicit(
        &mut s,
        OTHER,
        "I reported that someone else prefers SQLite.",
        None,
    );
    let (l, r, other) = (
        fetch(&s, b).unwrap(),
        fetch(&s, a).unwrap(),
        fetch(&s, c).unwrap(),
    );
    assert!(other.originals[0].context.contains("someone else"));
    let mut j = judge(&l, &r, "qualifies");
    record(&s, &l, &r, &j).unwrap();
    assert_eq!(
        s.vault_relations(&r.scope, a).unwrap()[0].direction,
        "backlink"
    );
    assert!(s.vault_public_relations(&r.reference).unwrap().is_empty());
    assert!(record(&s, &l, &other, &judge(&l, &other, "related")).is_err());
    j.right_quote = "Moon's own earlier conclusion".into();
    assert!(record(&s, &l, &r, &j).is_err());
    explicit(
        &mut s,
        ACTOR,
        "SQLite is my choice for the Moon project.",
        Some(&revision),
    );
    assert!(s.vault_relations(&l.scope, b).unwrap().is_empty());
    assert!(record(&s, &l, &r, &judge(&l, &r, "qualifies")).is_err());
}

const EXT: &str = "reference-library";
fn claim(s: &mut Store, key: &str, text: &str, kind: &str) -> (String, i64) {
    s.source_import(EXT,serde_json::from_value(json!({"schema_version":1,"source_key":key,"kind":kind,"author":"Test author","content":text})).unwrap(),None,true).unwrap();
    let p = s
        .source_learning_prepare(&SourcePrepareRequest {
            scope: EXT.into(),
            key: Some(key.into()),
            max_bytes: 65_536,
            lease_ms: 60_000,
            preview: false,
        })
        .unwrap();
    let strkey = |k: &str| p[k].as_str().unwrap();
    let r = s
        .source_learning_submit(
            EXT,
            strkey("job_id"),
            strkey("lease_token"),
            serde_json::from_value(json!({"schema_version":1,"claims":[{"quote":text}]})).unwrap(),
        )
        .unwrap();
    let accepted = s
        .source_learning_accept(EXT, strkey("job_id"), r["result_hash"].as_str().unwrap())
        .unwrap();
    let claim = accepted["claim_ids"][0].as_str().unwrap();
    (
        claim.into(),
        s.connection
            .query_row(
                "SELECT document_id FROM source_claims WHERE claim_id=?1",
                [claim],
                |r| r.get(0),
            )
            .unwrap(),
    )
}

fn topic(
    s: &mut Store,
    key: &str,
    claim_or_topic: &str,
    is_topic: bool,
    text: &str,
) -> (String, i64) {
    let (claims, topics) = if is_topic {
        (vec![], vec![claim_or_topic])
    } else {
        (vec![claim_or_topic], vec![])
    };
    let d=s.topic_put(EXT,serde_json::from_value(json!({"schema_version":1,"key":key,"title":key,"claim_ids":claims,"topic_ids":topics})).unwrap(),None).unwrap();
    let p = s
        .topic_prepare(&TopicPrepareRequest {
            scope: EXT.into(),
            key: Some(key.into()),
            max_bytes: 65_536,
            lease_ms: 60_000,
            preview: false,
        })
        .unwrap();
    let job = p["job_id"].as_str().unwrap();
    let r=s.topic_submit(EXT,job,p["lease_token"].as_str().unwrap(),serde_json::from_value(json!({"schema_version":1,"review_complete":true,"statements":[{"kind":"fact","text":text,"input_ids":[claim_or_topic]}]})).unwrap()).unwrap();
    s.topic_accept(EXT, job, r["result_hash"].as_str().unwrap())
        .unwrap();
    (
        d["topic_id"].as_str().unwrap().into(),
        s.connection
            .query_row(
                "SELECT document_id FROM topic_revisions WHERE job_id=?1",
                [job],
                |r| r.get(0),
            )
            .unwrap(),
    )
}

#[test]
fn transitive_withdrawal_and_derived_repetition_never_supply_new_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let text = "The field report identifies a sandstone ridge.";
    let (origin, source_id) = claim(&mut s, "field-report", text, "external_document");
    let (_, independent) = claim(
        &mut s,
        "survey",
        "The survey records a sandstone ridge.",
        "external_document",
    );
    let (_, generated) = claim(
        &mut s,
        "model-summary",
        "Moon repeats the sandstone explanation.",
        "generated_analysis",
    );
    assert!(fetch(&s, generated).is_none());
    let (parent, _) = topic(&mut s, "ridge", &origin, false, text);
    let (_, child) = topic(&mut s, "ridge-history", &parent, true, text);
    let (child, source, independent) = (
        fetch(&s, child).unwrap(),
        fetch(&s, source_id).unwrap(),
        fetch(&s, independent).unwrap(),
    );
    let same = judge(&child, &source, "supports");
    assert!(record(&s, &child, &source, &same).is_err());
    let j = judge(&child, &independent, "supports");
    record(&s, &child, &independent, &j).unwrap();
    assert_eq!(s.vault_relations(EXT, independent.doc_id).unwrap().len(), 1);
    let state = s.source_state(EXT, "field-report").unwrap();
    s.source_set_withdrawn(
        EXT,
        "field-report",
        state["revision_id"].as_str().unwrap(),
        state["generation"].as_i64().unwrap(),
        true,
        "test withdrawal",
    )
    .unwrap();
    assert!(
        s.vault_relations(EXT, independent.doc_id)
            .unwrap()
            .is_empty()
    );
    assert!(record(&s, &child, &independent, &j).is_err());
    let plan = s.source_delete_preview(EXT, "field-report").unwrap();
    s.source_delete_apply(EXT, "field-report", plan["plan_hash"].as_str().unwrap())
        .unwrap();
    let retained: i64 = s
        .connection
        .query_row("SELECT count(*) FROM vault_relationships", [], |r| r.get(0))
        .unwrap();
    assert_eq!(retained, 0);
}

#[test]
fn bounded_private_packet_keeps_the_original_and_reacts_to_new_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let readers = vec![ACTOR.to_string()];
    let wording = "I prefer SQLite for Moon.";
    let mut confirm = |sequence: i64, quote: String| {
        let session = format!("relation-confirmation-{sequence}");
        let key = sha256_hex(&session);
        store
            .bind_turn_owners(&key, &readers, ACTOR, &readers)
            .unwrap();
        let scope = store.admitted_memory_scope(&key, &session).unwrap();
        store
            .record_turn_evidence(
                EvidenceInput {
                    session_id: session.clone(),
                    scope: scope.clone(),
                    title: None,
                    content: format!("User:\n{quote}"),
                    completed_at_ms: sequence,
                    metadata_json: "{}".into(),
                },
                Some(&key),
            )
            .unwrap();
        let id = store
            .distill_memory(crate::DistillInput {
                canonical_key: "moon.sqlite.choice".into(),
                memory_kind: "fact".into(),
                scope,
                title: None,
                content: wording.into(),
                confidence: 1.0,
                importance: 0.8,
                pinned: false,
                evidence_session_id: session,
                evidence_quote: quote,
                supersedes: None,
                valid_until_ms: None,
            })
            .unwrap()
            .document_id;
        fetch(&store, id).unwrap()
    };
    let first = confirm(1, wording.into());
    for i in 2..8 {
        confirm(i, format!("Report {i} confirms SQLite for Moon."));
    }
    let full = confirm(8, "I still prefer SQLite for Moon.".into());
    let correction = "For clarity, that preference applies to Moon only.";
    let recent = confirm(9, correction.into());
    assert_eq!(recent.doc_id, first.doc_id);
    assert_eq!(full.originals.len(), 8);
    assert_eq!(recent.originals.len(), 8);
    assert_eq!(recent.originals[0].reference, first.originals[0].reference);
    assert_eq!(recent.originals[1].quote, correction);
    assert_ne!(recent.revision, full.revision);
}

#[test]
fn correction_renominates_an_older_peer_without_carrying_over_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let (a, rev) = explicit(&mut s, ACTOR, "The archive is open until noon.", None);
    let (b, _) = explicit(&mut s, ACTOR, "The period applies on weekdays.", None);
    let initial = review::prepare(&mut s, "l1", 1, None, 60_000, None, false).unwrap();
    let left = &initial["left"]["originals"][0];
    let right = &initial["right"]["originals"][0];
    let saved = review::propose(
        &mut s,
        initial["job_id"].as_i64().unwrap(),
        initial["lease_token"].as_str().unwrap(),
        json!({"decision":"link","reason":"evidence_supports","kind":"related","basis":"explicit",
        "direction":"right_to_left","left_reference":left["reference"],"left_quote":left["quote"],
        "right_reference":right["reference"],"right_quote":right["quote"]}),
    )
    .unwrap();
    assert_eq!(saved["status"], "linked");
    let scope = initial["left"]["scope"].as_str().unwrap();
    assert_eq!(s.vault_relations(scope, b).unwrap().len(), 1);
    for i in 0..6 {
        explicit(&mut s, ACTOR, &format!("Background note {i}."), None);
    }
    let (new_id, _) = explicit(&mut s, ACTOR, "Closing time is five.", Some(&rev));
    assert!(s.vault_relations(scope, b).unwrap().is_empty());
    let count: i64 = s
        .connection
        .query_row(
            "SELECT count(*) FROM relationship_terms WHERE document_id=?1",
            [a],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    let pending = review::prepare(&mut s, "l1", 1, None, 60_000, None, false).unwrap();
    assert_eq!(pending["left"]["doc_id"], b);
    assert_eq!(pending["right"]["doc_id"], new_id);
    assert!(s.vault_relations(scope, b).unwrap().is_empty());
}

fn audit_tick(s: &mut Store) -> serde_json::Value {
    s.connection
        .execute("UPDATE relationship_discovery SET audit_at_ms=0", [])
        .unwrap();
    review::prepare(s, "l1", 1, None, 60_000, None, false).unwrap();
    s.learning_status().unwrap()["relationship_jobs"]["audit"].clone()
}

#[test]
fn audit_rotates_past_a_busy_hub_and_recovers_missing_correction_events() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("moon.sqlite");
    let mut s = Store::open(&path, 8).unwrap();
    let (old, rev) = explicit(&mut s, ACTOR, "The path opens at noon.", None);
    let old = fetch(&s, old).unwrap();
    let mut peers = Vec::new();
    for n in 0..9 {
        let (id, _) = explicit(&mut s, ACTOR, &format!("Landmark {n}."), None);
        let peer = fetch(&s, id).unwrap();
        let (a, b) = if n % 2 == 0 {
            (&old, &peer)
        } else {
            (&peer, &old)
        };
        record(&s, a, b, &judge(a, b, "related")).unwrap();
        peers.push(peer);
    }
    let (new, _) = explicit(&mut s, ACTOR, "Open from sunrise.", Some(&rev));
    // Simulate missed change notifications with the normal idle scan still
    // on cooldown. The audit can recover peers beyond the two quick probes.
    s.connection.execute_batch(
        "DELETE FROM relationship_pending;
         UPDATE relationship_discovery SET completed_at_ms=CAST(unixepoch('subsec')*1000 AS INTEGER);"
    ).unwrap();
    let first = audit_tick(&mut s);
    assert_eq!(first["edges_checked"], 8);
    assert_eq!(first["pairs_nominated"], 8);
    // New edges and unprocessed work must not extend the in-flight pass.
    let (other, _) = explicit(&mut s, OTHER, "Landmark 9.", None);
    let (a, b) = (&peers[0], &peers[1]);
    record(&s, a, b, &judge(a, b, "related")).unwrap();
    // Simulate a historic cross-scope row. The auditor must ignore it.
    s.connection
        .execute(
            "UPDATE vault_relationships SET to_id=?1 WHERE from_id=?2 AND to_id=?3",
            rusqlite::params![other, a.doc_id, b.doc_id],
        )
        .unwrap();
    drop(s);
    let mut s = Store::open(&path, 8).unwrap();
    review::prepare(&mut s, "l1", 1, None, 60_000, None, false).unwrap();
    assert_eq!(
        s.learning_status().unwrap()["relationship_jobs"]["audit"]["edges_checked"],
        8
    );
    let second = audit_tick(&mut s);
    assert_eq!(second["edges_checked"], 9);
    assert_eq!(second["pairs_nominated"], 9);
    assert_eq!(audit_tick(&mut s)["edges_checked"], 17);
    let last = audit_tick(&mut s);
    assert_eq!(last["edges_checked"], 19);
    assert_eq!(last["pairs_nominated"], 9);
    let jobs: (i64, i64) = s.connection.query_row(
        "SELECT count(*) FILTER (WHERE right_id=?1),count(*) FILTER (WHERE left_id=?2 OR right_id=?2)
         FROM relationship_jobs", rusqlite::params![new, other], |r| Ok((r.get(0)?, r.get(1)?))
    ).unwrap();
    assert_eq!(jobs, (9, 0));
    assert!(s.vault_relations(&old.scope, new).unwrap().is_empty());
}

#[test]
fn audit_preserves_withdrawn_sources_and_nominates_the_restored_generation_once() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let (_, a) = claim(&mut s, "report", "First observation.", "external_document");
    let (_, b) = claim(&mut s, "survey", "Second observation.", "external_document");
    let (a, b) = (fetch(&s, a).unwrap(), fetch(&s, b).unwrap());
    record(&s, &a, &b, &judge(&a, &b, "supports")).unwrap();
    let change = |s: &mut Store, withdraw| {
        let state = s.source_state(EXT, "report").unwrap();
        s.source_set_withdrawn(
            EXT,
            "report",
            state["revision_id"].as_str().unwrap(),
            state["generation"].as_i64().unwrap(),
            withdraw,
            "test audit",
        )
        .unwrap();
    };
    change(&mut s, true);
    assert_eq!(audit_tick(&mut s)["pairs_nominated"], 0);
    assert!(fetch(&s, a.doc_id).is_none());
    change(&mut s, false);
    let current = fetch(&s, a.doc_id).unwrap();
    assert_ne!(current.revision, a.revision);
    for _ in 0..2 {
        assert_eq!(audit_tick(&mut s)["pairs_nominated"], 1);
    }
    assert!(s.vault_relations(EXT, a.doc_id).unwrap().is_empty());
    let previous: String = s
        .connection
        .query_row("SELECT from_revision FROM vault_relationships", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(previous, a.revision);
    let work = review::prepare(&mut s, "l2", 1, Some("2026-04-06"), 60_000, None, false).unwrap();
    assert_eq!(work["phase"], "propose");
    assert_eq!(work["left"]["revision"], current.revision);
    assert_eq!(work["right"]["revision"], b.revision);
}
