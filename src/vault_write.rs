//! Explicit private writes anchored in one immutable, admitted human message.
use crate::chunking::sha256_hex;
use crate::memory::{distill_explicit_write, load_evidence};
use crate::publication::validate_admission_key;
use crate::redaction::redact_text;
use crate::store::random_nonce;
use crate::{DistillInput, Store};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_WORDING_BYTES: usize = 8_192;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VaultWriteInput {
    pub admission_key: String,
    pub text: String,
    pub evidence_quote: String,
    pub expected_revision: Option<String>,
}

fn nonce<'a>(reference: &'a str, prefix: &str) -> Result<&'a str> {
    reference
        .strip_prefix(prefix)
        .filter(|s| {
            s.len() == 32
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .context("invalid vault reference")
}

impl Store {
    pub fn vault_write(&mut self, input: &VaultWriteInput) -> Result<Value> {
        validate_admission_key(&input.admission_key)?;
        let text = input.text.as_str();
        ensure!(
            !text.is_empty()
                && text == text.trim()
                && text.len() <= MAX_WORDING_BYTES
                && !text
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t')
                && text == input.evidence_quote
                && redact_text(text).count == 0,
            "invalid private wording"
        );
        let expected = input
            .expected_revision
            .as_deref()
            .map(|r| nonce(r, "moon:rev:"))
            .transpose()?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let session: String = tx
            .query_row(
                "SELECT e.session_id FROM evidence_admissions b
             JOIN privacy_admissions a ON a.admission_key=b.admission_key
             JOIN evidence_sessions e ON e.id=b.evidence_id
             JOIN vault_explicit_intake i ON i.evidence_id=e.id
             JOIN documents d ON d.id=e.document_id AND d.active=1 AND d.source_kind='evidence'
             JOIN speaker_memory_scopes s ON s.scope=d.scope AND s.sender=a.sender
             JOIN privacy_audiences p ON p.scope=s.audience_scope AND p.kind='private'
                AND p.readers_json=a.owners_json
             WHERE b.admission_key=?1 AND a.sender_kind='human' AND e.redactions=0",
                [&input.admission_key],
                |r| r.get(0),
            )
            .optional()?
            .context("verified user evidence unavailable")?;
        let evidence = load_evidence(&tx, &session)?;
        let speaker = evidence
            .body
            .strip_prefix("User:\n")
            .context("expected an admitted user message")?
            .trim();
        let prefix = match &input.expected_revision {
            Some(rev) => format!("Correct {rev}: "),
            None => "Remember: ".to_string(),
        };
        ensure!(
            speaker.strip_prefix(&prefix).map(str::trim) == Some(text)
                && evidence.speaker_quoted(text),
            "write must match the admitted explicit request"
        );
        // The memory layer requires an exact complete utterance for short quotes.
        // The command is direct user evidence for short wording such as "茶".
        let quote = if text.chars().count() < 8 || evidence.body.matches(text).count() > 1 {
            speaker
        } else {
            text
        };

        let hash = sha256_hex(&serde_json::to_string(input)?);
        let previous: Option<String> = tx
            .query_row(
                "SELECT request_hash FROM vault_write_receipts WHERE evidence_id=?1",
                [evidence.id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(previous) = previous {
            ensure!(
                previous == hash,
                "admitted action already has a different write"
            );
        } else {
            let (record, canonical_key, previous_id) = if let Some(revision) = expected {
                tx.query_row(
                    "SELECT v.record_nonce,m.canonical_key,CASE WHEN d.body<>?3 THEN v.document_id END FROM vault_write_revisions v
                     JOIN memory_items m ON m.document_id=v.document_id
                     JOIN memory_heads h ON h.document_id=m.document_id AND h.scope=?2
                     JOIN documents d ON d.id=m.document_id AND d.active=1
                     WHERE v.revision_nonce=?1 AND m.superseded_by IS NULL
                       AND h.canonical_key=m.canonical_key AND m.identity_scope=h.scope AND d.scope=h.scope
                       AND NOT EXISTS(SELECT 1 FROM memory_heads other JOIN documents od ON od.id=other.document_id
                           JOIN memory_items om ON om.document_id=od.id
                           WHERE other.scope=h.scope AND other.document_id<>v.document_id AND od.active=1
                             AND om.memory_kind=m.memory_kind AND od.content_hash=?4 AND od.body=?3)",
                    params![revision,evidence.scope,text,sha256_hex(text)], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
                ).optional()?.context("expected revision unavailable or superseded")?
            } else {
                let record = random_nonce(&tx)?;
                let key = format!("vault.{record}");
                (record, key, None)
            };
            let outcome = distill_explicit_write(
                &tx,
                DistillInput {
                    canonical_key,
                    memory_kind: "fact".into(),
                    scope: evidence.scope.clone(),
                    title: None,
                    content: text.to_string(),
                    importance: 0.8,
                    confidence: 1.0,
                    pinned: false,
                    evidence_session_id: session,
                    evidence_quote: quote.into(),
                    supersedes: previous_id,
                    valid_until_ms: None,
                },
            )?;
            // The canonical store may confirm an existing head for identical wording.
            // Keep its original identifiers even when a different admission confirms it.
            tx.execute(
                "INSERT INTO vault_write_revisions(document_id,record_nonce,revision_nonce)
                 VALUES(?1,?2,lower(hex(randomblob(16)))) ON CONFLICT(document_id) DO NOTHING",
                params![outcome.document_id, record],
            )?;
            if expected.is_some() {
                ensure!(
                    tx.query_row(
                        "SELECT record_nonce=?2 FROM vault_write_revisions WHERE document_id=?1",
                        params![outcome.document_id, record],
                        |row| row.get::<_, bool>(0),
                    )?,
                    "correction must preserve the record identity"
                );
            }
            let citation_id: i64 = tx.query_row(
                "SELECT id FROM memory_citations WHERE memory_document_id=?1
                 AND evidence_session_id=?2 AND quote=?3",
                params![outcome.document_id, evidence.id, quote],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO vault_write_receipts(evidence_id,request_hash,document_id,citation_nonce,citation_id)
                 VALUES(?1,?2,?3,lower(hex(randomblob(16))),?4)",
                params![evidence.id,hash,outcome.document_id,citation_id],
            )?;
        }
        // An exact retry returns the committed revision even after a later correction.
        let receipt = tx.query_row(
            "SELECT v.record_nonce,v.revision_nonce,d.body,r.citation_nonce,c.quote
             FROM vault_write_receipts r JOIN vault_write_revisions v USING(document_id)
             JOIN documents d ON d.id=v.document_id JOIN memory_citations c ON c.id=r.citation_id
             WHERE r.evidence_id=?1",
            [evidence.id],
            |r| {
                Ok(json!({
                    "record": {
                        "reference":format!("moon:memory:{}",r.get::<_,String>(0)?),
                        "revision":format!("moon:rev:{}",r.get::<_,String>(1)?),
                        "text":r.get::<_,String>(2)?,
                    },
                    "citation":{
                        "reference":format!("moon:evidence:{}",r.get::<_,String>(3)?),
                        "quote":r.get::<_,String>(4)?,
                    },
                }))
            },
        )?;
        tx.commit()?;
        Ok(receipt)
    }

    /// Local administrative audit. This is independent of the public search/read surface.
    pub fn vault_write_history(&self, reference: &str) -> Result<Value> {
        let record = nonce(reference, "moon:memory:")?;
        let mut query = self.connection.prepare(
            "SELECT v.revision_nonce,d.body,c.quote,c.start_byte,c.end_byte,r.citation_nonce,
                    e.session_id,e.completed_at_ms,a.sender,a.owners_json,h.document_id IS NOT NULL,d.scope
             FROM vault_write_revisions v JOIN vault_write_receipts r USING(document_id)
             JOIN documents d ON d.id=v.document_id JOIN memory_citations c ON c.id=r.citation_id
             JOIN evidence_sessions e ON e.id=r.evidence_id
             JOIN evidence_admissions b ON b.evidence_id=e.id
             JOIN privacy_admissions a ON a.admission_key=b.admission_key
             LEFT JOIN memory_heads h ON h.document_id=v.document_id
             WHERE v.record_nonce=?1 ORDER BY v.document_id,e.id",
        )?;
        let mut rows = query.query([record])?;
        let mut revisions = Vec::new();
        while let Some(row) = rows.next()? {
            let owners: Vec<String> = serde_json::from_str(&row.get::<_, String>(9)?)?;
            revisions.push(json!({
                "revision":format!("moon:rev:{}",row.get::<_,String>(0)?),
                "text":row.get::<_,String>(1)?, "current":row.get::<_,bool>(10)?, "scope":row.get::<_,String>(11)?,
                "citation":{ "quote":row.get::<_,String>(2)?, "start_byte":row.get::<_,i64>(3)?,
                    "end_byte":row.get::<_,i64>(4)?, "reference":format!("moon:evidence:{}",row.get::<_,String>(5)?),
                    "session_id":row.get::<_,String>(6)?, "completed_at_ms":row.get::<_,i64>(7)?,
                    "sender":row.get::<_,String>(8)?, "owners":owners },
            }));
        }
        Ok(json!({"reference":reference,"writes":revisions}))
    }
}
