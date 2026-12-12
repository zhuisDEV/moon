//! Scoped memory history. Each revision must independently prove its ownership
//! and cited originals, even when a later revision is still readable.
use crate::{
    chunking::sha256_hex, memory::load_evidence, redaction::redact_text, vault::public_record,
};
use anyhow::Result;
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Records = BTreeMap<String, Value>;

fn publications(tx: &Transaction<'_>, scope: &str, out: &mut Records) -> Result<()> {
    let mut stmt = tx.prepare(
        "SELECT d.source_uri,d.modified_at_ms FROM memory_publications p
         JOIN documents d ON d.id=p.document_id AND d.scope=?1
         JOIN privacy_audiences a ON a.scope=d.scope AND a.kind='public'",
    )?;
    let mut rows = stmt.query([scope])?;
    while let Some(row) = rows.next()? {
        let uri: String = row.get(0)?;
        let Some(nonce) = uri.strip_prefix("memory://publication/") else {
            continue;
        };
        if let Some(r) = public_record(tx, nonce)?
            && redact_text(&r.text).count == 0
        {
            out.insert(
                r.reference.clone(),
                json!({"id":r.reference,"kind":"publication",
                "memory_kind":r.kind,"text":r.text,"recorded_at_ms":row.get::<_,i64>(1)?,
                "attribution":"explicit_publication","references":[]}),
            );
        }
    }
    Ok(())
}

struct Revision {
    doc: i64,
    uri: String,
    next: Option<i64>,
    id: String,
    record: Option<String>,
    kind: String,
    text: String,
    observed: Option<i64>,
    until: Option<i64>,
}

fn revisions(tx: &Transaction<'_>, scope: &str) -> Result<Vec<Revision>> {
    // Walk backwards from a visible head. Supersession deliberately closes the
    // prior interval. A separately expired or deactivated edition stays hidden.
    let mut stmt = tx.prepare(
        "WITH RECURSIVE history(doc) AS (
           SELECT h.document_id FROM memory_heads h JOIN chat_recallable_memories v
             ON v.document_id=h.document_id AND v.scope=h.scope
           JOIN memory_items m ON m.document_id=h.document_id AND m.canonical_key=h.canonical_key
           WHERE h.scope=?1 AND (m.valid_from_ms IS NULL OR m.valid_from_ms<=unixepoch('subsec')*1000)
           UNION
           SELECT p.document_id FROM history h JOIN memory_items n ON n.document_id=h.doc
           JOIN memory_items p ON p.superseded_by=h.doc AND p.identity_scope=n.identity_scope
           JOIN documents pd ON pd.id=p.document_id AND pd.active=1 AND pd.scope=?1
           WHERE p.valid_until_ms IS NULL OR p.valid_until_ms>=n.valid_from_ms
         )
         SELECT d.id,m.superseded_by,coalesce('moon:rev:'||w.revision_nonce,'moon:document:'||d.id),
           'moon:memory:'||w.record_nonce,m.memory_kind,d.body,m.observed_at_ms,m.valid_until_ms,d.source_uri
         FROM history h JOIN documents d ON d.id=h.doc AND d.scope=?1 AND d.active=1 AND d.source_kind='memory'
         JOIN memory_items m ON m.document_id=d.id AND m.identity_scope=d.scope
         JOIN memory_audiences a ON a.scope=d.scope AND a.kind='private'
         LEFT JOIN vault_write_revisions w ON w.document_id=d.id
         WHERE NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=d.id)
         AND NOT EXISTS(SELECT 1 FROM memory_ineligible_reply_dependencies b WHERE b.memory_document_id=d.id)
         ORDER BY d.id",
    )?;
    Ok(stmt
        .query_map([scope], |r| {
            Ok(Revision {
                doc: r.get(0)?,
                uri: r.get(8)?,
                next: r.get(1)?,
                id: r.get(2)?,
                record: r.get(3)?,
                kind: r.get(4)?,
                text: r.get(5)?,
                observed: r.get(6)?,
                until: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

struct Material {
    revision: Revision,
    citations: Vec<String>,
    records: Records,
}

fn material(tx: &Transaction<'_>, scope: &str, r: Revision) -> Result<Option<Material>> {
    if redact_text(&r.text).count > 0 {
        return Ok(None);
    }
    // A partially verified set cannot authorise the derived text: it might
    // contain wording from the withheld citation. Check every support.
    let total: i64 = tx.query_row(
        "SELECT count(*) FROM memory_citations WHERE memory_document_id=?1",
        [r.doc],
        |row| row.get(0),
    )?;
    let mut stmt=tx.prepare_cached(
        "SELECT c.id,c.quote,c.start_byte,c.end_byte,c.created_at_ms,e.id,e.session_id,
           a.sender,a.sender_kind,json_extract(c.prior_reply,'$.quote'),w.citation_nonce,
           j.status,j.attempts
         FROM memory_citations c JOIN evidence_sessions e ON e.id=c.evidence_session_id
         JOIN documents ed ON ed.id=c.evidence_document_id AND ed.id=e.document_id
         JOIN evidence_admissions b ON b.evidence_id=e.id JOIN privacy_admissions a ON a.admission_key=b.admission_key
         JOIN memory_audiences readers ON readers.scope=ed.scope AND readers.kind='private'
            AND readers.readers_json=a.owners_json
         LEFT JOIN speaker_memory_scopes s ON s.scope=ed.scope
         LEFT JOIN vault_write_receipts w ON w.evidence_id=e.id AND w.document_id=c.memory_document_id AND w.citation_id=c.id
         LEFT JOIN l1_intake_jobs j ON j.evidence_id=e.id
         WHERE c.memory_document_id=?1 AND ed.scope=?2 AND ed.active=1 AND ed.source_kind='evidence'
           AND e.redactions=0 AND a.sender_kind IN ('human','bot') AND a.sender IS NOT NULL
           AND (s.sender=a.sender OR (s.scope IS NULL AND EXISTS(
               SELECT 1 FROM historic_speaker_scopes h WHERE h.scope=ed.scope)))
           AND NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=ed.id)
         ORDER BY c.id",
    )?;
    let mut citations = Vec::new();
    let mut records = Records::new();
    let mut rows = stmt.query(params![r.doc, scope])?;
    while let Some(row) = rows.next()? {
        let evidence = load_evidence(tx, &row.get::<_, String>(6)?)?;
        let sender_kind: String = row.get(8)?;
        let prefix = if sender_kind == "human" {
            "User:\n"
        } else {
            "Bot:\n"
        };
        if !evidence.body.starts_with(prefix) {
            return Ok(None);
        }
        let Some(message) = evidence.message_parts().0 else {
            return Ok(None);
        };
        let quote: String = row.get(1)?;
        let relative = |index| -> rusqlite::Result<Option<usize>> {
            Ok(usize::try_from(row.get::<_, i64>(index)?)
                .ok()
                .and_then(|n| n.checked_sub(prefix.len())))
        };
        let span = relative(2)?.zip(relative(3)?);
        let Some((start, end)) = span else {
            return Ok(None);
        };
        if message.get(start..end) != Some(&quote)
            || quote.trim().is_empty()
            || redact_text(message).count > 0
        {
            return Ok(None);
        }
        let original = format!("moon:admission:{}", row.get::<_, i64>(5)?);
        let citation = format!("moon:citation:{}", row.get::<_, i64>(0)?);
        records.entry(original.clone()).or_insert(json!({"id":original,"kind":"message_evidence","text":message,
            "sender":row.get::<_,String>(7)?,"sender_kind":sender_kind,"recorded_at_ms":evidence.completed_at_ms,
            "references":[]}));
        let mut item = json!({"id":citation,"kind":"memory_citation","original":original,
            "start_byte":start,"end_byte":end,"quote":quote,"references":[original]});
        if let Some(reply) = row.get::<_, Option<String>>(9)? {
            if redact_text(&reply).count > 0 {
                return Ok(None);
            }
            item["preceding_assistant_context"] =
                json!({"text":reply,"attribution":"verified_delivered_assistant_reply"});
        }
        if r.record.is_none() && sender_kind == "human" {
            item["private_reference"] = json!(crate::private_vault::learned_citation_reference(
                &r.uri,
                row.get(0)?,
                start,
                end,
                &quote,
            )?);
        }
        records.insert(citation.clone(), item);
        if let Some(nonce) = row.get::<_, Option<String>>(10)? {
            let id = format!("moon:evidence:{nonce}");
            let action = if message.trim_start().starts_with("Correct moon:rev:") {
                "correct"
            } else {
                "save"
            };
            records.insert(
                id.clone(),
                json!({"id":id,"kind":"write_receipt","operation":action,
                "revision":r.id,"citation":citation,"recorded_at_ms":row.get::<_,i64>(4)?,
                "references":[r.id,citation]}),
            );
        }
        if let Some(status) = row.get::<_, Option<String>>(11)? {
            let id = format!("moon:intake:{}", evidence.id);
            records.insert(
                id.clone(),
                json!({"id":id,"kind":"learning_intake_receipt","status":status,
                "attempts":row.get::<_,i64>(12)?,"original":original,"references":[original]}),
            );
        }
        citations.push(citation);
    }
    Ok(
        (total > 0 && usize::try_from(total).ok() == Some(citations.len())).then_some(Material {
            revision: r,
            citations,
            records,
        }),
    )
}

fn private_memories(tx: &Transaction<'_>, scope: &str, out: &mut Records) -> Result<()> {
    let mut entries = BTreeMap::new();
    for r in revisions(tx, scope)? {
        if let Some(entry) = material(tx, scope, r)? {
            entries.insert(entry.revision.doc, entry);
        }
    }
    // Disclose only the continuous, eligible suffix ending at an eligible
    // current revision. A missing intermediate revision cuts the chain.
    let mut children: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut current = Vec::new();
    for (id, e) in &entries {
        if let Some(next) = e.revision.next {
            children.entry(next).or_default().push(*id)
        } else {
            current.push(*id)
        }
    }
    let mut shown = BTreeSet::new();
    while let Some(id) = current.pop() {
        if shown.insert(id)
            && let Some(previous) = children.get(&id)
        {
            current.extend(previous);
        }
    }
    let ids: BTreeMap<_, _> = shown
        .iter()
        .map(|d| (*d, entries[d].revision.id.clone()))
        .collect();
    for doc in shown {
        let Some(entry) = entries.remove(&doc) else {
            continue;
        };
        let r = entry.revision;
        let next = r.next.and_then(|id| ids.get(&id));
        let mut refs = entry.citations.clone();
        refs.extend(next.cloned());
        let mut revision = json!({"id":r.id,"kind":"memory_revision","document_id":doc,
            "memory_kind":r.kind,"record_identity":r.record,"text":r.text,"current":r.next.is_none(),
            "superseded_by":next,"observed_at_ms":r.observed,"valid_until_ms":r.until,
            "citations":entry.citations,"references":refs});
        if r.record.is_none() {
            revision["private_reference"] = json!(crate::private_vault::learned_reference(
                &r.uri, &r.kind, &r.text
            )?);
        }
        out.insert(r.id, revision);
        out.extend(entry.records);
    }
    Ok(())
}

fn legacy_wording(tx: &Transaction<'_>, scope: &str, out: &mut Records) -> Result<()> {
    // Assignment grants wording only. It does not grant access to any
    // original sessions, conversation routes, authors or cross-scope IDs.
    let mut q = tx.prepare(
        "SELECT d.id,d.body,m.memory_kind FROM owned_legacy_memories l
         JOIN chat_recallable_memories v ON v.document_id=l.document_id AND v.scope=l.scope
         JOIN documents d ON d.id=l.document_id AND d.source_kind='memory'
         JOIN memory_items m ON m.document_id=d.id WHERE l.scope=?1
         AND (m.valid_from_ms IS NULL OR m.valid_from_ms<=unixepoch('subsec')*1000)",
    )?;
    let mut rows = q.query([scope])?;
    while let Some(row) = rows.next()? {
        let body: String = row.get(1)?;
        if redact_text(&body).count == 0 {
            let id = format!("moon:document:{}", row.get::<_, i64>(0)?);
            out.insert(id.clone(),json!({"id":id,"kind":"legacy_memory","text":body,"memory_kind":row.get::<_,String>(2)?,
                "provenance":"assigned_legacy_wording_only","references":[]}));
        }
    }
    Ok(())
}

// Individual recovery creates a reviewed copy in the recipient's private
// scope. Its original legacy transcript and former identity remain sealed.
fn recovered_wording(tx: &Transaction<'_>, scope: &str, out: &mut Records) -> Result<()> {
    let mut q=tx.prepare(
        "SELECT d.id,d.body,m.memory_kind,r.quote_hash,c.id,c.quote,e.completed_at_ms,ed.body
         FROM privacy_recoveries r JOIN chat_recallable_memories v
           ON v.document_id=r.document_id AND v.scope=r.scope
         JOIN documents d ON d.id=r.document_id AND d.scope=r.scope AND d.active=1
         JOIN memory_items m ON m.document_id=d.id AND m.identity_scope=r.scope
         JOIN memory_citations c ON c.memory_document_id=d.id
         JOIN evidence_sessions e ON e.id=c.evidence_session_id AND e.redactions=0
         JOIN documents ed ON ed.id=e.document_id AND ed.id=c.evidence_document_id AND ed.scope=r.scope
          AND ed.active=1 AND ed.source_kind='evidence'
         WHERE r.scope=?1 AND c.prior_reply IS NULL AND c.start_byte=0 AND c.end_byte=length(CAST(ed.body AS BLOB))
           AND (m.valid_from_ms IS NULL OR m.valid_from_ms<=unixepoch('subsec')*1000)
           AND NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id IN(d.id,ed.id))
           AND NOT EXISTS(SELECT 1 FROM memory_citations other WHERE other.memory_document_id=d.id AND other.id<>c.id)")?;
    let mut rows = q.query([scope])?;
    while let Some(row) = rows.next()? {
        let text: String = row.get(1)?;
        if sha256_hex(&text) != row.get::<_, String>(3)?
            || text != row.get::<_, String>(5)?
            || text != row.get::<_, String>(7)?
            || redact_text(&text).count != 0
        {
            continue;
        }
        let citation = format!("moon:citation:{}", row.get::<_, i64>(4)?);
        out.insert(citation.clone(),json!({"id":citation,"kind":"recovered_evidence","text":text,
          "attribution":"operator_verified_legacy_quote","recorded_at_ms":row.get::<_,i64>(6)?,"references":[]}));
        let id = format!("moon:document:{}", row.get::<_, i64>(0)?);
        out.insert(
            id.clone(),
            json!({"id":id,"kind":"memory_revision","memory_kind":row.get::<_,String>(2)?,
           "text":text,"current":true,"citations":[citation],"references":[citation]}),
        );
    }
    Ok(())
}

pub(super) fn collect(tx: &Transaction<'_>, scope: &str) -> Result<Vec<Value>> {
    let mut output = Records::new();
    let kind: Option<String> = tx
        .query_row(
            "SELECT kind FROM memory_audiences WHERE scope=?1",
            [scope],
            |r| r.get(0),
        )
        .optional()?;
    match kind.as_deref() {
        Some("public") => publications(tx, scope, &mut output)?,
        Some("private") => {
            private_memories(tx, scope, &mut output)?;
            legacy_wording(tx, scope, &mut output)?;
            recovered_wording(tx, scope, &mut output)?;
        }
        _ => {}
    }
    Ok(output.into_values().collect())
}

#[cfg(test)]
mod tests;
