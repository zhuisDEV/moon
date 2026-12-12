//! Private on-demand reads for a single verified human. Recheck current head,
//! original admissions, ownership and byte ranges in the same SQLite snapshot.
use crate::privacy::validate_reader;
use crate::recall::citation_sources_verified;
use crate::redaction::redact_text;
use crate::relationships::review::reviewed_peers;
use crate::vault::{SEARCH_LIMIT, VaultMatch, VaultQuery};
use crate::{Store, chunking::sha256_hex};
use anyhow::Result;
use rusqlite::{Transaction, params};
use serde::Serialize;

const HEADS: &str = "
    SELECT h.document_id,d.source_uri,d.body,m.memory_kind,v.revision_nonce
    FROM speaker_memory_scopes s
    JOIN privacy_audiences a ON a.scope=s.audience_scope AND a.kind='private'
    JOIN memory_heads h ON h.scope=s.scope
    JOIN documents d ON d.id=h.document_id AND d.scope=h.scope AND d.active=1 AND d.source_kind='memory'
    JOIN memory_items m ON m.document_id=d.id AND m.identity_scope=h.scope AND m.canonical_key=h.canonical_key
    LEFT JOIN vault_write_revisions v ON v.document_id=d.id
    WHERE s.sender=?1 AND EXISTS (SELECT 1 FROM json_each(a.readers_json) WHERE value=?1)
      AND (m.valid_from_ms IS NULL OR m.valid_from_ms<=unixepoch('subsec')*1000)
      AND EXISTS (SELECT 1 FROM chat_recallable_memories r WHERE r.document_id=d.id AND r.scope=d.scope)
      AND length(CAST(d.body AS BLOB)) BETWEEN 1 AND 8192
      AND NOT EXISTS (SELECT 1 FROM learning_reviews r WHERE r.document_id=d.id OR
                   (r.document_id IS NULL AND r.scope=h.scope AND r.canonical_key=h.canonical_key))";

struct Head {
    id: i64,
    uri: String,
    text: String,
    kind: String,
    revision: Option<String>,
}

impl Head {
    fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            uri: r.get(1)?,
            text: r.get(2)?,
            kind: r.get(3)?,
            revision: r.get(4)?,
        })
    }

    fn reference(&self) -> Result<String> {
        if let Some(v) = &self.revision {
            return Ok(format!("moon:rev:{v}"));
        }
        // Learned revisions predate explicit-write receipts. Bind the private
        // reference to the canonical revision URI and exact returned fields.
        learned_reference(&self.uri, &self.kind, &self.text)
    }

    fn citation(&self, tx: &Transaction<'_>, reader: &str) -> Result<Option<PrivateCitation>> {
        if !citation_sources_verified(tx, self.id, reader)?
            || redact_text(&self.text).count != 0
            || redact_text(&self.kind).count != 0
        {
            return Ok(None);
        }
        // Reconciliation may insert the primary (latest) source first and
        // earlier context last. A managed write still cites its own receipt.
        let mut q = tx.prepare_cached(
            "SELECT c.id,ed.body,c.start_byte,c.end_byte,c.quote,w.citation_nonce,c.prior_reply IS NOT NULL
             FROM memory_citations c JOIN documents ed ON ed.id=c.evidence_document_id
             JOIN evidence_sessions e ON e.id=c.evidence_session_id
             LEFT JOIN vault_write_receipts w ON w.citation_id=c.id AND w.evidence_id=c.evidence_session_id
                  AND w.document_id=c.memory_document_id
             WHERE c.memory_document_id=?1
             ORDER BY w.citation_nonce IS NULL,e.completed_at_ms DESC,e.id DESC,c.id DESC")?;
        let mut rows = q.query([self.id])?;
        let mut selected = None;
        while let Some(r) = rows.next()? {
            // A reply-dependent claim needs separately authorised assistant
            // context. This tool cites only the verified human's original.
            if r.get::<_, bool>(6)? {
                return Ok(None);
            }
            let body: String = r.get(1)?;
            let Some(user) = body.strip_prefix("User:\n") else {
                return Ok(None);
            };
            let user = user.split_once("\n\nAssistant:\n").map_or(user, |(u, _)| u);
            let quote: String = r.get(4)?;
            let offset = |i| -> rusqlite::Result<Option<usize>> {
                Ok(usize::try_from(r.get::<_, i64>(i)?)
                    .ok()
                    .and_then(|n| n.checked_sub("User:\n".len())))
            };
            let Some((start, end)) = offset(2)?.zip(offset(3)?) else {
                return Ok(None);
            };
            if user.get(start..end) != Some(quote.as_str())
                || quote.trim().is_empty()
                || quote.len() > 8192
                || redact_text(user).count != 0
            {
                return Ok(None);
            }
            let receipt: Option<String> = r.get(5)?;
            if receipt.is_some() && explicit_wording(user) != Some(self.text.as_str()) {
                return Ok(None);
            }
            if selected.is_none() {
                // A managed revision must still have its own original receipt.
                if self.revision.is_some() && receipt.is_none() {
                    return Ok(None);
                }
                let reference = match receipt {
                    Some(nonce) => format!("moon:evidence:{nonce}"),
                    None => learned_citation_reference(&self.uri, r.get(0)?, start, end, &quote)?,
                };
                selected = Some(PrivateCitation { reference, quote });
            }
        }
        Ok(selected)
    }
}

// Both the agent and the scoped offline audit use the same opaque references.
// The canonical revision URI includes a random nonce, so a citation does not
// expose the vault-wide sequence or a hash of the person's words alone.
pub(crate) fn learned_reference(uri: &str, kind: &str, text: &str) -> Result<String> {
    let digest = sha256_hex(&serde_json::to_string(&(uri, kind, text))?);
    Ok(format!("moon:private:{digest}"))
}

pub(crate) fn learned_citation_reference(
    uri: &str,
    id: i64,
    start: usize,
    end: usize,
    quote: &str,
) -> Result<String> {
    let digest = sha256_hex(&serde_json::to_string(&(uri, id, start, end, quote))?);
    Ok(format!("moon:evidence:{}", &digest[..32]))
}

fn explicit_wording(message: &str) -> Option<&str> {
    let message = message.trim();
    if let Some(wording) = message.strip_prefix("Remember: ") {
        return Some(wording.trim());
    }
    let (revision, wording) = message
        .strip_prefix("Correct moon:rev:")?
        .split_once(": ")?;
    lower_hex(revision, 32).then_some(wording.trim())
}

fn lower_hex(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Serialize)]
pub struct PrivateCitation {
    pub reference: String,
    pub quote: String,
}

#[derive(Serialize)]
pub struct PrivateVaultRecord {
    pub reference: String,
    pub kind: String,
    pub text: String,
    pub citation: PrivateCitation,
}

impl Store {
    pub fn private_vault_search(&self, reader: &str, query: &str) -> Result<Vec<VaultMatch>> {
        validate_reader(reader)?;
        let query = VaultQuery::new(query)?;
        let tx = self.connection.unchecked_transaction()?;
        let mut hits: Vec<(usize, i64, VaultMatch)> = Vec::new();
        {
            let mut s = tx.prepare_cached(HEADS)?;
            let mut rows = s.query([reader])?;
            while let Some(row) = rows.next()? {
                let head = Head::from_row(row)?;
                let Some(score) = query.score(&head.text) else {
                    continue;
                };
                let reference = head.reference()?;
                let position = hits.partition_point(|(other, _, r)| {
                    *other > score || (*other == score && r.reference < reference)
                });
                if position >= SEARCH_LIMIT || head.citation(&tx, reader)?.is_none() {
                    continue;
                }
                hits.insert(
                    position,
                    (
                        score,
                        head.id,
                        VaultMatch {
                            reference,
                            kind: head.kind,
                            excerpt: query.excerpt(&head.text),
                            links: Vec::new(),
                        },
                    ),
                );
                hits.truncate(SEARCH_LIMIT);
            }
        }
        // Preserve direct results and the three-field private projection.
        // Never expand a fuzzy hit, an exact code or an already expanded peer.
        if hits.len() < SEARCH_LIMIT {
            let mut open = tx.prepare_cached(&format!("{HEADS} AND h.document_id=?2"))?;
            'anchors: for i in 0..hits.len() {
                let (score, anchor, _) = hits[i];
                if !query.allows_associations(score) {
                    break;
                }
                for id in reviewed_peers(&tx, anchor)? {
                    if hits.iter().any(|(_, seen, _)| *seen == id) {
                        continue;
                    }
                    let mut rows = open.query(params![reader, id])?;
                    let Some(row) = rows.next()? else { continue };
                    let peer = Head::from_row(row)?;
                    if peer.citation(&tx, reader)?.is_none() {
                        continue;
                    }
                    hits.push((
                        0,
                        id,
                        VaultMatch {
                            reference: peer.reference()?,
                            kind: peer.kind,
                            excerpt: query.excerpt(&peer.text),
                            links: Vec::new(),
                        },
                    ));
                    if hits.len() == SEARCH_LIMIT {
                        break 'anchors;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(hits.into_iter().map(|(_, _, hit)| hit).collect())
    }

    pub fn private_vault_read(
        &self,
        reader: &str,
        reference: &str,
    ) -> Result<Option<PrivateVaultRecord>> {
        validate_reader(reader)?;
        let Some((prefix, value)) = reference.rsplit_once(':') else {
            return Ok(None);
        };
        let (filter, size) = match prefix {
            "moon:memory" => (" AND v.record_nonce=?2", 32),
            "moon:rev" => (" AND v.revision_nonce=?2", 32),
            "moon:private" => (" AND v.document_id IS NULL", 64),
            _ => return Ok(None),
        };
        if !lower_hex(value, size) {
            return Ok(None);
        }
        let tx = self.connection.unchecked_transaction()?;
        let mut s = tx.prepare_cached(&format!("{HEADS}{filter}"))?;
        let mut rows = if prefix == "moon:private" {
            s.query([reader])?
        } else {
            s.query(params![reader, value])?
        };
        while let Some(row) = rows.next()? {
            let head = Head::from_row(row)?;
            let current = head.reference()?;
            if prefix != "moon:memory" && current != reference {
                continue;
            }
            if let Some(citation) = head.citation(&tx, reader)? {
                return Ok(Some(PrivateVaultRecord {
                    reference: current,
                    kind: head.kind,
                    text: head.text,
                    citation,
                }));
            }
        }
        Ok(None)
    }
}
