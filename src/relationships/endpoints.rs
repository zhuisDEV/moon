//! Resolve review inputs from their canonical owners. A document with the right
//! scope or source_kind alone has no authority to enter a reviewer packet.
use super::{Endpoint, Original};
use crate::chunking::sha256_hex;
use crate::topics::TopicContextStatement;
use crate::vault::public_record;
use anyhow::Result;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;
use std::collections::BTreeSet;

const MAX_TEXT: usize = 8192;
const MAX_ORIGINALS: usize = 8;
const MAX_QUOTE_BYTES: usize = 16_384;
const MAX_ENDPOINT_PACKET_BYTES: usize = 56 * 1024;

fn context(text: &str, start: usize, end: usize) -> String {
    let start = text.floor_char_boundary(start.saturating_sub(256));
    let end = text.ceil_char_boundary(end.saturating_add(256).min(text.len()));
    text[start..end].to_owned()
}

struct Inputs {
    kind: &'static str,
    reference: String,
    originals: Vec<Original>,
}

pub(crate) fn endpoint(tx: &Transaction<'_>, doc_id: i64) -> Result<Option<Endpoint>> {
    let row = tx
        .query_row(
            "SELECT d.scope,d.source_kind,d.source_uri,d.body,d.modified_at_ms FROM documents d
         WHERE d.id=?1 AND d.active=1 AND length(CAST(d.body AS BLOB)) BETWEEN 1 AND ?2",
            params![doc_id, MAX_TEXT as i64],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((scope, kind, uri, text, modified_at_ms)) = row else {
        return Ok(None);
    };
    let input = match kind.as_str() {
        "memory" => {
            if let Some(nonce) = uri.strip_prefix("memory://publication/") {
                public_record(tx, nonce)?.map(|r| {
                    let original = Original {
                        origin: r.reference.clone(),
                        reference: r.reference.clone(),
                        quote: r.text,
                        attribution: "explicit_publication".into(),
                        recorded_at_ms: modified_at_ms,
                        context: String::new(),
                    };
                    Inputs {
                        kind: "publication",
                        reference: r.reference,
                        originals: vec![original],
                    }
                })
            } else {
                private_inputs(tx, doc_id, &scope)?
            }
        }
        "source_claim" | "topic_summary" => {
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_audiences WHERE scope=?1)",
                [&scope],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(None);
            }
            if kind == "source_claim" {
                claim_inputs(tx, doc_id, &scope)?
            } else {
                topic_inputs(tx, doc_id, &scope)?
            }
        }
        _ => None,
    };
    let Some(Inputs {
        kind,
        reference,
        originals,
    }) = input
    else {
        return Ok(None);
    };
    if originals.is_empty() {
        return Ok(None);
    }
    let revision = sha256_hex(&serde_json::to_string(&(
        doc_id, &scope, kind, &reference, &text, &originals,
    ))?);
    let endpoint = Endpoint {
        doc_id,
        scope,
        kind: kind.into(),
        reference,
        revision,
        text,
        originals,
    };
    // Bound the actual escaped wire form as well as raw source bytes. Leave
    // room for the other endpoint, proposal and receipt in the host packet.
    Ok((serde_json::to_vec(&endpoint)?.len() <= MAX_ENDPOINT_PACKET_BYTES).then_some(endpoint))
}

fn private_inputs(tx: &Transaction<'_>, id: i64, scope: &str) -> Result<Option<Inputs>> {
    let head = tx.query_row(
        "SELECT COALESCE('moon:rev:'||v.revision_nonce,'moon:document:'||h.document_id) FROM memory_heads h
         JOIN chat_recallable_memories m ON m.document_id=h.document_id AND m.scope=h.scope
         JOIN memory_items i ON i.document_id=h.document_id AND i.identity_scope=h.scope AND i.canonical_key=h.canonical_key
         JOIN speaker_memory_scopes s ON s.scope=h.scope
         LEFT JOIN vault_write_revisions v ON v.document_id=h.document_id
         WHERE h.document_id=?1 AND h.scope=?2 AND (i.valid_from_ms IS NULL OR i.valid_from_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER))
         AND NOT EXISTS (
             SELECT 1 FROM memory_citations c
             WHERE c.memory_document_id=h.document_id AND NOT EXISTS (
                SELECT 1 FROM evidence_sessions e JOIN documents ed ON ed.id=e.document_id
                JOIN evidence_admissions b ON b.evidence_id=e.id JOIN privacy_admissions a ON a.admission_key=b.admission_key
                JOIN privacy_audiences aud ON aud.scope=s.audience_scope AND aud.readers_json=a.owners_json
                WHERE e.id=c.evidence_session_id AND ed.id=c.evidence_document_id AND ed.active=1
                  AND e.redactions=0 AND ed.scope=s.scope AND ed.source_kind='evidence'
                  AND a.sender_kind='human' AND a.sender=s.sender
             )
         )",params![id,scope],|r| r.get::<_,String>(0)
    ).optional()?;
    let Some(reference) = head else {
        return Ok(None);
    };
    const CITATIONS: &str =
        "SELECT c.id,c.evidence_session_id,c.start_byte,c.end_byte,c.quote,d.body,e.completed_at_ms
         FROM memory_citations c JOIN documents d ON d.id=c.evidence_document_id
         JOIN evidence_sessions e ON e.id=c.evidence_session_id
         WHERE c.memory_document_id=?1 AND c.prior_reply IS NULL";
    // Keep the first eligible original, then spend the remaining budget on
    // recent evidence. Both scans can walk the same memory_citations_memory
    // index. Apply the budget after checking that the quote is user speech.
    let mut originals: Vec<Original> = Vec::new();
    let mut bytes = 0;
    for order in ["ASC", "DESC"] {
        let sql = format!("{CITATIONS} ORDER BY c.created_at_ms {order}, c.id {order}");
        let mut stmt = tx.prepare_cached(&sql)?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let Some(original) = private_original(row)? else {
                continue;
            };
            if originals
                .first()
                .is_some_and(|first| first.reference == original.reference)
            {
                break;
            }
            bytes += original.quote.len();
            if bytes > MAX_QUOTE_BYTES {
                break;
            }
            originals.push(original);
            if order == "ASC" || originals.len() == MAX_ORIGINALS {
                break;
            }
        }
        if originals.is_empty() {
            break;
        }
    }
    Ok(Some(Inputs {
        kind: "memory",
        reference,
        originals,
    }))
}

fn private_original(row: &rusqlite::Row<'_>) -> Result<Option<Original>> {
    let citation: i64 = row.get(0)?;
    let evidence: i64 = row.get(1)?;
    let start = row.get::<_, i64>(2)? as usize;
    let end = row.get::<_, i64>(3)? as usize;
    let quote: String = row.get(4)?;
    let body: String = row.get(5)?;
    // An otherwise valid older memory can cite the assistant's portion of a
    // transcript. Only byte ranges wholly in the admitted user's message count.
    let Some(user) = body.strip_prefix("User:\n") else {
        return Ok(None);
    };
    let user = user
        .split_once("\n\nAssistant:\n")
        .map_or(user, |(user, _)| user);
    let Some((start, end)) = start.checked_sub(6).zip(end.checked_sub(6)) else {
        return Ok(None);
    };
    if user.get(start..end) != Some(quote.as_str())
        || quote.trim().is_empty()
        || quote.len() > MAX_TEXT
    {
        return Ok(None);
    }
    Ok(Some(Original {
        reference: format!("moon:citation:{citation}"),
        origin: format!("moon:admission:{evidence}"),
        attribution: "admitted_human".into(),
        recorded_at_ms: row.get(6)?,
        context: context(user, start, end),
        quote,
    }))
}

// Both source claims and reviewed topics must trace their quotations to an
// eligible, current non-generated revision. A restore changes the generation,
// so a previously withdrawn edge cannot silently return to service.
fn source_original(
    tx: &Transaction<'_>,
    scope: &str,
    revision: &str,
    start: usize,
    end: usize,
    expected: &str,
) -> Result<Option<Original>> {
    let row=tx.query_row(
        "SELECT s.source_id,r.kind,r.author,l.generation,
            substr(CAST(r.content AS BLOB),?3+1,?4-?3),
            substr(CAST(r.content AS BLOB),max(0,?3-256)+1,?4+256-max(0,?3-256)),r.captured_at_ms
         FROM source_revisions r
         JOIN sources s ON s.source_id=r.source_id AND s.scope=?1
         JOIN source_lifecycle l ON l.source_id=s.source_id AND l.status='active'
         WHERE r.revision_id=?2 AND r.learning_eligibility='eligible' AND r.kind<>'generated_analysis'
           AND r.redactions=0 AND r.revision=(SELECT max(h.revision) FROM source_revisions h WHERE h.source_id=s.source_id)",
        params![scope,revision,start as i64,end as i64],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,i64>(3)?,r.get::<_,Vec<u8>>(4)?,r.get::<_,Vec<u8>>(5)?,r.get::<_,i64>(6)?))
    ).optional()?;
    let Some((origin, kind, author, generation, bytes, surrounding, recorded_at_ms)) = row else {
        return Ok(None);
    };
    if bytes != expected.as_bytes() || expected.trim().is_empty() || expected.len() > MAX_TEXT {
        return Ok(None);
    }
    let attribution = author.map_or(kind.clone(), |a| format!("{kind}, {a}"));
    Ok(Some(Original {
        reference: format!("moon:source:{revision}:{generation}:{start}:{end}"),
        origin,
        attribution,
        recorded_at_ms,
        // The surrounding preview may start or end inside a UTF-8 character.
        // Only the separately verified, exact quote is admissible as support.
        context: String::from_utf8_lossy(&surrounding).into_owned(),
        quote: expected.into(),
    }))
}

fn claim_inputs(tx: &Transaction<'_>, id: i64, scope: &str) -> Result<Option<Inputs>> {
    let mut stmt=tx.prepare_cached(
        "SELECT c.claim_id,c.content,v.revision_id,v.start_byte,v.end_byte FROM source_valid_claims h
         JOIN source_claims c ON h.claim_id=c.claim_id JOIN source_valid_supports v ON v.claim_id=c.claim_id
         JOIN source_revisions r ON r.revision_id=v.revision_id AND r.kind<>'generated_analysis' AND r.redactions=0
         WHERE c.document_id=?1 AND c.scope=?2 AND c.kind<>'generated_statement'
         ORDER BY v.revision_id,v.start_byte,v.end_byte LIMIT ?3")?;
    let mut rows = stmt.query(params![id, scope, MAX_ORIGINALS as i64])?;
    let mut originals = Vec::new();
    let mut bytes = 0;
    let mut reference = String::new();
    while let Some(row) = rows.next()? {
        let claim: String = row.get(0)?;
        let text: String = row.get(1)?;
        if let Some(o) = source_original(
            tx,
            scope,
            &row.get::<_, String>(2)?,
            row.get::<_, i64>(3)? as usize,
            row.get::<_, i64>(4)? as usize,
            &text,
        )? {
            bytes += o.quote.len();
            if bytes > MAX_QUOTE_BYTES {
                break;
            }
            reference = format!("moon:claim:{claim}");
            originals.push(o);
        }
    }
    Ok(Some(Inputs {
        kind: "source_claim",
        reference,
        originals,
    }))
}

#[derive(Deserialize)]
struct ReviewedTopic {
    review_complete: bool,
    statements: Vec<TopicContextStatement>,
}

fn topic_inputs(tx: &Transaction<'_>, id: i64, scope: &str) -> Result<Option<Inputs>> {
    let row = tx
        .query_row(
            "SELECT r.revision_id,r.content_json FROM topic_valid_documents v
        JOIN topic_revisions r ON r.revision_id=v.revision_id JOIN topics t ON t.topic_id=r.topic_id
        WHERE v.document_id=?1 AND t.scope=?2",
            params![id, scope],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((revision, json)) = row else {
        return Ok(None);
    };
    let topic: ReviewedTopic = serde_json::from_str(&json)?;
    if !topic.review_complete {
        return Ok(None);
    }
    let mut originals = Vec::new();
    let mut seen = BTreeSet::new();
    let mut bytes = 0;
    for c in topic.statements.into_iter().flat_map(|s| s.citations) {
        if !seen.insert((c.revision_id.clone(), c.start_byte, c.end_byte)) {
            continue;
        }
        // A synthesis containing generated premises cannot turn that wording
        // into evidence via a different, valid premise in the same topic.
        let Some(o) = source_original(
            tx,
            scope,
            &c.revision_id,
            c.start_byte,
            c.end_byte,
            &c.quote,
        )?
        else {
            return Ok(None);
        };
        bytes += o.quote.len();
        if bytes > MAX_QUOTE_BYTES || originals.len() == MAX_ORIGINALS {
            return Ok(None);
        }
        originals.push(o);
    }
    Ok(Some(Inputs {
        kind: "topic_summary",
        reference: format!("moon:topic:{revision}"),
        originals,
    }))
}
