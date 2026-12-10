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
