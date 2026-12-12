//! Read-only agent access to explicitly published wording.
use crate::Store;
use crate::chunking::sha256_hex;
use crate::memory::chat_fallback_score;
use crate::publication::MAX_PUBLICATION_BYTES;
use crate::relationships::{Relation, linked_neighbours};
use crate::store::safe_fts_queries;
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;
use std::collections::BTreeSet;

const SEARCH_LIMIT: usize = 5;
const EXCERPT_CHARS: usize = 320;
const PUBLICATION_URI: &str = "memory://publication/";
// Shared by search, fuzzy fallback and exact reads. A matching scope or a
// publication-shaped URI alone cannot grant access.
// CROSS JOIN keeps SQLite from starting with every fact and skill, then
// sorting them. The fuzzy fallback can walk the URI index in order and stop
// after 2,000 eligible publications. FTS and exact reads still seek by ID/URI.
const PUBLIC_RECORDS: &str = "
    SELECT d.id,d.source_uri,d.body,m.memory_kind FROM documents d
    JOIN memory_publications p ON p.document_id=d.id
    CROSS JOIN memory_items m ON m.document_id=d.id AND m.identity_scope=d.scope
    JOIN privacy_audiences a ON a.scope=d.scope AND a.kind='public'
    WHERE d.source_kind='memory' AND m.memory_kind IN ('fact','skill')
      AND length(CAST(d.body AS BLOB)) BETWEEN 1 AND ?1
      AND (m.valid_from_ms IS NULL OR m.valid_from_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER))
      AND EXISTS (SELECT 1 FROM chat_recallable_memories visible
                  WHERE visible.document_id=d.id AND visible.scope=d.scope)";

#[derive(Debug, Serialize)]
pub struct VaultMatch {
    pub reference: String,
    pub kind: String,
    pub excerpt: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Relation>,
}

#[derive(Debug, Serialize)]
pub struct VaultRecord {
    pub reference: String,
    pub kind: String,
    pub text: String,
}

impl Store {
    pub fn vault_search(&self, query: &str) -> Result<Vec<VaultMatch>> {
        let query = query.trim();
        ensure!(
            (1..=512).contains(&query.chars().count()),
            "vault query must contain 1 to 512 characters"
        );
        let snapshot = self.connection.unchecked_transaction()?;
        let (strict, relaxed) = safe_fts_queries(query)?;
        let mut hits = public_fts(&snapshot, &strict)?;
        if hits.is_empty() && relaxed != strict {
            hits = public_fts(&snapshot, &relaxed)?;
        }
        if hits.is_empty() {
            hits = public_fuzzy(&snapshot, query)?;
        }
        let mut records = Vec::new();
        for (uri, chunk) in hits {
            if let Some(nonce) = uri.strip_prefix(PUBLICATION_URI)
                && let Some((id, record)) = public_record_with_id(&snapshot, nonce)?
                && record.text.contains(&chunk)
            {
                records.push(VaultMatch {
                    reference: record.reference,
                    kind: record.kind,
                    excerpt: match_excerpt(&chunk, query),
                    links: linked_neighbours(&snapshot, id, 2)?
                        .into_iter()
                        .map(|(_, relation)| relation)
                        .collect(),
                });
            }
        }
        snapshot.commit()?;
        Ok(records)
    }

    pub fn vault_read(&self, reference: &str) -> Result<Option<VaultRecord>> {
        let Some((nonce, digest)) = reference
            .strip_prefix("moon:pub:")
            .and_then(|s| s.split_once(':'))
        else {
            return Ok(None);
        };
        if !lower_hex(digest, 64) {
            return Ok(None);
        }
        let snapshot = self.connection.unchecked_transaction()?;
        let record = public_record(&snapshot, nonce)?.filter(|r| r.reference == reference);
        snapshot.commit()?;
        Ok(record)
    }
}

fn public_fts(snapshot: &Transaction<'_>, expression: &str) -> Result<Vec<(String, String)>> {
    // FTS5's BM25 uses corpus-wide statistics, including private documents.
    // Each pair of one-byte highlight markers counts one matching span here.
    // Only that public chunk's matches influence its score.
    let sql = format!(
        "WITH published AS ({PUBLIC_RECORDS})
         SELECT p.source_uri,c.content FROM chunk_fts
         JOIN chunks c ON c.id=chunk_fts.rowid
         JOIN published p ON p.id=c.document_id
         WHERE chunk_fts MATCH ?2
         ORDER BY length(CAST(highlight(chunk_fts,1,'<','>') AS BLOB))
                  - length(CAST(chunk_fts.content AS BLOB)) DESC,
                  p.source_uri,c.ordinal"
    );
    let mut statement = snapshot.prepare_cached(&sql)?;
    let mut rows = statement.query(params![MAX_PUBLICATION_BYTES as i64, expression])?;
    let mut seen = BTreeSet::new();
    let mut matches = Vec::new();
    // Group before applying the public record limit. Later hits from the same
    // publication cannot hide another record or replace its best chunk.
    while let Some(row) = rows.next()? {
        let uri: String = row.get(0)?;
        if seen.insert(uri.clone()) {
            matches.push((uri, row.get(1)?));
            if matches.len() == SEARCH_LIMIT {
                break;
            }
        }
    }
    Ok(matches)
}

fn public_fuzzy(snapshot: &Transaction<'_>, query: &str) -> Result<Vec<(String, String)>> {
    let sql = format!(
        "WITH published AS ({PUBLIC_RECORDS})
         SELECT source_uri,body FROM published WHERE source_uri GLOB '{PUBLICATION_URI}*'
         ORDER BY source_uri LIMIT 2000"
    );
    let mut statement = snapshot.prepare_cached(&sql)?;
    let mut rows = statement.query([MAX_PUBLICATION_BYTES as i64])?;
    let mut scored = Vec::new();
    while let Some(row) = rows.next()? {
        let body: String = row.get(1)?;
        if let Some(score) = chat_fallback_score(query, &body) {
            scored.push((score, (row.get(0)?, body)));
        }
    }
    // Stable sort keeps the public URI as the tie-break for equal scores.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(scored
        .into_iter()
        .take(SEARCH_LIMIT)
        .map(|(_, row)| row)
        .collect())
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(crate) fn public_record(
    snapshot: &Transaction<'_>,
    nonce: &str,
) -> Result<Option<VaultRecord>> {
    Ok(public_record_with_id(snapshot, nonce)?.map(|(_, record)| record))
}

fn public_record_with_id(
    snapshot: &Transaction<'_>,
    nonce: &str,
) -> Result<Option<(i64, VaultRecord)>> {
    if !lower_hex(nonce, 32) {
        return Ok(None);
    }
    let uri = format!("{PUBLICATION_URI}{nonce}");
    // Reapply the current chat visibility predicate even for a previously issued
    // citation. Only the approved wording and kind may cross the tool boundary.
    // The URI is already text. The cast stops SQLite from recompiling the
    // cached visibility query on every changed binding.
    let sql = format!(
        "WITH published AS ({PUBLIC_RECORDS})
        SELECT id,memory_kind,body FROM published WHERE source_uri=CAST(?2 AS TEXT)"
    );
    let row: Option<(i64, String, String)> = snapshot
        .prepare_cached(&sql)?
        .query_row(params![MAX_PUBLICATION_BYTES as i64, uri], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    let Some((id, kind, text)) = row else {
        return Ok(None);
    };
    // Use the publication nonce instead of the vault-wide sequential row ID.
    // Bind the revision to this publication and its exact kind and wording.
    let digest = sha256_hex(&serde_json::to_string(&(&uri, &kind, &text))?);
    Ok(Some((
        id,
        VaultRecord {
            reference: format!("moon:pub:{nonce}:{digest}"),
            kind,
            text,
        },
    )))
}

fn match_excerpt(chunk: &str, query: &str) -> String {
    if chunk.chars().count() <= EXCERPT_CHARS {
        return chunk.to_owned();
    }
    // ASCII case folding keeps byte offsets valid for the original UTF-8.
    let lower = chunk.to_ascii_lowercase();
    let anchor = query
        .split_whitespace()
        .filter_map(|term| {
            lower
                .find(&term.to_ascii_lowercase())
                .map(|offset| (term.len(), offset))
        })
        .max_by_key(|&(length, _)| length)
        .map_or(0, |(_, offset)| offset);
    let start = chunk[..anchor]
        .char_indices()
        .rev()
        .nth(EXCERPT_CHARS / 3)
        .map_or(0, |(index, _)| index);
    chunk[start..].chars().take(EXCERPT_CHARS).collect()
}
