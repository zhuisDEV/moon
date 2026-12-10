use super::*;
use crate::{EvidenceInput, Store, memory::IntakeMode, vault_write::VaultWriteInput};

const A: &str = "discord:10000000000000001";
const B: &str = "discord:10000000000000002";
fn save(
    store: &mut Store,
    n: i64,
    sender: &str,
    owners: &[&str],
    text: &str,
    previous: Option<&str>,
) -> (String, Value) {
    let owners: Vec<_> = owners.iter().map(|s| s.to_string()).collect();
    let key = format!("{n:064x}");
    let session = format!("audit-fixture-session-{n}");
    store
        .bind_turn_owners(&key, &owners, sender, &owners)
        .unwrap();
    let scope = store.admitted_memory_scope(&key, &session).unwrap();
    let message = previous.map_or_else(
        || format!("Remember: {text}"),
        |s| format!("  Correct {s}: {text}"),
    );
    store
        .record_turn_intake(
            EvidenceInput {
                session_id: session,
                scope: scope.clone(),
                title: None,
                content: format!("User:\n{message}"),
                completed_at_ms: n,
                metadata_json: "{}".into(),
            },
            Some(&key),
            IntakeMode::ExplicitWrite,
        )
        .unwrap();
    let input = VaultWriteInput {
        admission_key: key,
        text: text.into(),
        evidence_quote: text.into(),
        expected_revision: previous.map(str::to_string),
    };
    let receipt = store.vault_write(&input).unwrap();
    assert_eq!(store.vault_write(&input).unwrap(), receipt);
    (scope, receipt)
}
fn dump(store: &Store, scope: &str) -> BTreeMap<String, Value> {
    let tx = store.connection.unchecked_transaction().unwrap();
    let records = collect(&tx, scope)
        .unwrap()
        .into_iter()
        .map(|r| (r["id"].as_str().unwrap().into(), r))
        .collect::<BTreeMap<_, _>>();
    for record in records.values() {
        for id in record["references"].as_array().unwrap() {
            assert!(
                records.contains_key(id.as_str().unwrap()),
                "unresolved reference {id}"
            );
        }
    }
    records
}

#[test]
fn scoped_originals_reconstruct_corrections_without_other_speakers_or_assistant_text() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Store::open(temp.path().join("audit.sqlite"), 8).unwrap();
    let text = "轨道标尺用红色。";
    let replacement = "轨道标尺改用蓝色。";
    let (scope, first) = save(&mut s, 1, A, &[A, B], text, None);
    let old = first["record"]["revision"].as_str().unwrap();
    let (_, second) = save(&mut s, 2, A, &[A, B], replacement, Some(old));
    let new = second["record"]["revision"].as_str().unwrap();
    let (foreign, _) = save(&mut s, 3, B, &[A, B], "Private second-owner wording.", None);
    let (dm, _) = save(
        &mut s,
        4,
        A,
        &[A],
        "Same speaker in a different audience.",
        None,
    );
    let audience = s.register_private_audience(&[A.into(), B.into()]).unwrap();
    assert_ne!(scope, foreign);
    assert_ne!(scope, audience);
    assert!(dump(&s, &audience).is_empty());
    assert!(!dump(&s, &dm).is_empty());
    // Historical transcripts may contain an assistant answer after admitted speech.
    s.connection.execute("UPDATE documents SET body=body||char(10)||char(10)||'Assistant:'||char(10)||'Private assistant suffix'
        WHERE id=(SELECT document_id FROM evidence_sessions WHERE session_id='audit-fixture-session-1')",[]).unwrap();
    let rows = dump(&s, &scope);
    let all = serde_json::to_string(&rows).unwrap();
    for hidden in [
        "Private second-owner",
        "different audience",
        "Private assistant",
        "audit-fixture-session",
    ] {
        assert!(!all.contains(hidden));
    }
    assert_eq!(rows[old]["current"], false);
    assert_eq!(rows[old]["superseded_by"], new);
    assert_eq!(rows[new]["current"], true);
    assert_eq!(rows[old]["record_identity"], rows[new]["record_identity"]);
    for (edition, quote, receipt) in [(old, text, &first), (new, replacement, &second)] {
        let revision = &rows[edition];
        assert_eq!(revision["text"], quote);
        let c = &rows[revision["citations"][0].as_str().unwrap()];
        let original = &rows[c["original"].as_str().unwrap()];
        let bytes = original["text"].as_str().unwrap();
        assert_eq!(
            bytes.get(
                c["start_byte"].as_u64().unwrap() as usize
                    ..c["end_byte"].as_u64().unwrap() as usize
            ),
            Some(quote)
        );
        assert_eq!(original["sender"], A);
        let w = &rows[receipt["citation"]["reference"].as_str().unwrap()];
        assert_eq!(
            w["operation"],
            if edition == old { "save" } else { "correct" }
        );
        assert_eq!(w["revision"], edition);
        assert_eq!(w["citation"], c["id"]);
    }
    assert_eq!(
        rows.values()
            .filter(|r| r["kind"] == "write_receipt")
            .count(),
        2
    );
    s.connection
        .execute(
            "UPDATE documents SET active=0 WHERE id=(SELECT document_id FROM evidence_sessions
        WHERE session_id='audit-fixture-session-1')",
            [],
        )
        .unwrap();
    let withdrawn = dump(&s, &scope);
    assert!(!withdrawn.contains_key(old));
    assert!(!serde_json::to_string(&withdrawn).unwrap().contains(text));
    assert!(withdrawn.contains_key(new));
    s.connection
        .execute(
            "UPDATE documents SET active=0 WHERE id=(SELECT document_id FROM evidence_sessions
        WHERE session_id='audit-fixture-session-2')",
            [],
        )
        .unwrap();
    assert!(dump(&s, &scope).is_empty());
}

#[test]
fn public_scope_only_contains_current_explicit_publications() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Store::open(temp.path().join("audit.sqlite"), 8).unwrap();
    let p = s
        .publish_memory(A, "fact", "The fixture window opens at nine.", None)
        .unwrap();
    let other = s
        .publish_memory(B, "skill", "Use a calibre to inspect the fixture.", None)
        .unwrap();
    let (private, _) = save(
        &mut s,
        1,
        A,
        &[A],
        "Keep this owner's blueprints private.",
        None,
    );
    let public = s.public_memory_scope().unwrap();
    let exported = dump(&s, &public);
    assert_eq!(exported.len(), 2);
    let raw = serde_json::to_string(&exported).unwrap();
    assert!(!raw.contains("blueprints") && !raw.contains(A) && !raw.contains(B));
    for (id, rec) in exported {
        assert_eq!(s.vault_read(&id).unwrap().unwrap().text, rec["text"]);
    }
    assert!(
        !serde_json::to_string(&dump(&s, &private))
            .unwrap()
            .contains("at nine")
    );
    s.withdraw_publication(A, p["document_id"].as_i64().unwrap())
        .unwrap();
    assert_eq!(dump(&s, &public).len(), 1);
    s.withdraw_publication(B, other["document_id"].as_i64().unwrap())
        .unwrap();
    assert!(dump(&s, &public).is_empty());
}

#[test]
fn a_mixed_owner_citation_hides_the_entire_revision_and_its_receipt() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Store::open(temp.path().join("audit.sqlite"), 8).unwrap();
    let (scope, owner) = save(
        &mut s,
        1,
        A,
        &[A, B],
        "First speaker's private account.",
        None,
    );
    let (foreign, _) = save(
        &mut s,
        2,
        B,
        &[A, B],
        "Other speaker's unrelated account.",
        None,
    );
    let before = dump(&s, &foreign);
    // Exercise a retained malformed historical citation independent of the
    // modern write path, which normally prevents it entering this state.
    s.connection.execute("INSERT INTO memory_citations(memory_document_id,evidence_session_id,evidence_document_id,
            start_byte,end_byte,start_line,end_line,quote,created_at_ms)
        SELECT target.document_id,c.evidence_session_id,c.evidence_document_id,c.start_byte,c.end_byte,
            c.start_line,c.end_line,c.quote,c.created_at_ms FROM memory_citations c
        JOIN documents d ON d.id=c.memory_document_id AND d.scope=?1
        JOIN vault_write_revisions target ON ('moon:rev:'||target.revision_nonce)=?2",
        params![foreign,owner["record"]["revision"].as_str().unwrap()]).unwrap();
    assert!(dump(&s, &scope).is_empty());
    assert_eq!(dump(&s, &foreign), before);
}

#[test]
fn legacy_assignment_and_recovery_never_grant_the_original_transcript() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Store::open(temp.path().join("audit.sqlite"), 8).unwrap();
    let quote = "The legacy fixture uses a grey tile.";
    let suffix = "Assistant wording belongs to a different historical room.";
    s.record_evidence(EvidenceInput {
        session_id: "legacy-audit-original".into(),
        scope: "global".into(),
        title: None,
        content: format!("User:\n{quote}\n\nAssistant:\n{suffix}"),
        completed_at_ms: 10,
        metadata_json: "{}".into(),
    })
    .unwrap();
    let legacy = s
        .distill_memory(crate::DistillInput {
            canonical_key: "rehearsal:legacy".into(),
            scope: "global".into(),
            memory_kind: "fact".into(),
            content: quote.into(),
            title: None,
            importance: 0.9,
            confidence: 1.0,
            pinned: false,
            evidence_session_id: "legacy-audit-original".into(),
            evidence_quote: quote.into(),
            supersedes: None,
            valid_until_ms: None,
        })
        .unwrap()
        .document_id;
    s.connection
        .execute(
            "INSERT INTO privacy_legacy_documents SELECT id FROM documents WHERE scope='global'",
            [],
        )
        .unwrap();
    // Pre-admission OpenClaw captured this attribution in its legacy metadata.
    s.connection.execute("UPDATE evidence_sessions SET metadata_json=?1 WHERE session_id='legacy-audit-original'",
        [json!({"source":"openclaw","session_key":"legacy-gateway","admission_entry_id":"first","terminal_entry_id":"final"}).to_string()]).unwrap();
    let alice = s.register_private_audience(&[A.into()]).unwrap();
    let bob = s.register_private_audience(&[B.into()]).unwrap();
    assert!(dump(&s, "global").is_empty());
    assert!(dump(&s, &alice).is_empty());
    let recovered = s.recover_legacy_memory(legacy, &[A.into()], quote).unwrap();
    let rows = dump(&s, &alice);
    assert_eq!(rows[&format!("moon:document:{recovered}")]["text"], quote);
    assert_eq!(
        rows.values()
            .filter(|v| v["kind"] == "recovered_evidence")
            .count(),
        1
    );
    s.assign_legacy_collection(A).unwrap();
    let rows = dump(&s, &alice);
    assert_eq!(
        rows[&format!("moon:document:{legacy}")]["provenance"],
        "assigned_legacy_wording_only"
    );
    assert!(!serde_json::to_string(&rows).unwrap().contains(suffix));
    assert!(dump(&s, &bob).is_empty());
}
