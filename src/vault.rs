//! Read-only agent access to explicitly published wording.
use crate::Store;
use crate::chunking::sha256_hex;
use crate::memory::{
    chat_fallback_score, identifier_tokens, is_cjk, is_question_word, question_subject,
};
use crate::publication::MAX_PUBLICATION_BYTES;
use crate::relationships::{Relation, linked_neighbours};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;
use std::collections::BTreeSet;

pub(crate) const SEARCH_LIMIT: usize = 5;
const LITERAL_SCORE: usize = 100;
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

// Keep query processing independent of the contents and size of other audiences.
pub(crate) struct VaultQuery {
    raw: String,
    codes: BTreeSet<String>,
    words: Vec<String>,
    han_phrases: Vec<String>,
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| (!c.is_alphanumeric() && c != '-' && c != '_') || is_cjk(c))
        .map(|word| word.trim_matches('-'))
        .filter(|w| w.chars().count() >= 2)
}

impl VaultQuery {
    pub(crate) fn new(query: &str) -> Result<Self> {
        let query = query.trim();
        ensure!(
            (1..=512).contains(&query.chars().count()),
            "vault query must contain 1 to 512 characters"
        );
        let mut han_phrases: Vec<_> = query
            .split(|c| !is_cjk(c))
            .filter(|phrase| phrase.chars().count() >= 2)
            .chain(question_subject(query))
            .map(str::to_owned)
            .collect();
        han_phrases.sort();
        han_phrases.dedup();
        han_phrases.truncate(24);
        let mut words: Vec<_> = words(query).map(str::to_lowercase).collect();
        words.sort();
        words.dedup();
        const FUNCTION_WORDS: &[&str] = &[
            "am", "an", "as", "at", "be", "by", "did", "do", "he", "in", "is", "it", "my", "of",
            "on", "or", "our", "to", "us", "was", "we",
        ];
        let is_subject = |word: &str| !is_question_word(word) && !FUNCTION_WORDS.contains(&word);
        // Preserve literal searches for a short identifier or a stopword alone.
        if !han_phrases.is_empty() || words.iter().any(|w| is_subject(w)) {
            words.retain(|w| is_subject(w));
        }
        words.truncate(24);
        ensure!(
            !words.is_empty() || !han_phrases.is_empty(),
            "search query contains no searchable terms"
        );
        Ok(Self {
            raw: query.to_owned(),
            codes: identifier_tokens(query)
                .map(str::to_ascii_lowercase)
                .collect(),
            words,
            han_phrases,
        })
    }

    pub(crate) fn score(&self, text: &str) -> Option<usize> {
        if !self.codes.is_empty() {
            let present: BTreeSet<_> = identifier_tokens(text)
                .map(str::to_ascii_lowercase)
                .collect();
            if !self.codes.is_subset(&present) {
                return None;
            }
        }
        let body_words: BTreeSet<_> = words(text).map(str::to_lowercase).collect();
        let matched = self
            .words
            .iter()
            .filter(|w| body_words.contains(*w))
            .count()
            + self
                .han_phrases
                .iter()
                .filter(|p| text.contains(p.as_str()))
                .count();
        if matched != 0 || !self.codes.is_empty() {
            Some(LITERAL_SCORE + matched)
        } else {
            chat_fallback_score(&self.raw, text)
                .map(|s| (s * (LITERAL_SCORE - 1) as f64).round() as usize)
        }
    }

    pub(crate) fn excerpt(&self, text: &str) -> String {
        match_excerpt(text, self.words.iter().chain(&self.han_phrases))
    }

    pub(crate) fn allows_associations(&self, score: usize) -> bool {
        self.codes.is_empty() && score >= LITERAL_SCORE
    }
}

impl Store {
    pub fn vault_search(&self, query: &str) -> Result<Vec<VaultMatch>> {
        let query = VaultQuery::new(query)?;
        let snapshot = self.connection.unchecked_transaction()?;
        let mut hits = public_matches(&snapshot, &query)?;
        if hits.is_empty() && query.codes.is_empty() {
            hits = public_fuzzy(&snapshot, &query.raw)?;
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
                    excerpt: query.excerpt(&chunk),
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

// Order by publication and chunk before taking five different records.
// Grouping the entire join in SQLite is expensive even for selective lookups.
fn indexed_matches(
    snapshot: &Transaction<'_>,
    query: &VaultQuery,
    expression: &str,
) -> Result<Vec<(String, String)>> {
    let sql = format!(
        "WITH published AS ({PUBLIC_RECORDS})
             SELECT p.source_uri,c.content FROM chunk_fts
             JOIN chunks c ON c.id=chunk_fts.rowid
             JOIN published p ON p.id=c.document_id AND instr(p.body,c.content)>0
             WHERE chunk_fts MATCH ?2 ORDER BY p.source_uri,c.ordinal"
    );
    let mut stmt = snapshot.prepare_cached(&sql)?;
    let mut rows = stmt.query(params![MAX_PUBLICATION_BYTES as i64, expression])?;
    let mut full = Vec::new();
    while let Some(row) = rows.next()? {
        let uri: String = row.get(0)?;
        if full.last().is_some_and(|(last, _)| *last == uri) {
            continue;
        }
        let chunk: String = row.get(1)?;
        if (!query.codes.is_empty() || !query.han_phrases.is_empty())
            && query.score(&chunk)
                != Some(LITERAL_SCORE + query.words.len() + query.han_phrases.len())
        {
            continue;
        }
        full.push((uri, chunk));
        if full.len() == SEARCH_LIMIT {
            break;
        }
    }
    Ok(full)
}

fn public_matches(snapshot: &Transaction<'_>, query: &VaultQuery) -> Result<Vec<(String, String)>> {
    // Prefer complete matches. A lone Han phrase needs a literal search: an
    // indexed word must not hide the same phrase in an unsegmented sentence.
    // Leave identifiers out of the index intersection and check them in the
    // original wording, including ones directly adjacent to Han characters.
    let terms = query
        .words
        .iter()
        .filter(|w| !query.codes.contains(*w))
        .chain(&query.han_phrases)
        .map(|w| format!("\"{w}\""))
        .collect::<Vec<_>>();
    if !terms.is_empty() && (query.han_phrases.is_empty() || terms.len() > 1) {
        let full = indexed_matches(snapshot, query, &terms.join(" AND "))?;
        if !full.is_empty() || (query.codes.is_empty() && terms.len() == 1) {
            return Ok(full);
        }
    }
    // unicode61 conflates RM-728 with RM_728 and can hide identifiers next
    // to Han text. Check whole codes in approved wording before limiting hits.
    if let Some(code) = query.codes.first() {
        let sql = format!(
            "WITH published AS ({PUBLIC_RECORDS})
             SELECT source_uri,body FROM published WHERE instr(lower(body),?2)>0"
        );
        let mut stmt = snapshot.prepare_cached(&sql)?;
        let mut rows = stmt.query(params![MAX_PUBLICATION_BYTES as i64, code])?;
        let mut best = Vec::new();
        while let Some(row) = rows.next()? {
            let body: String = row.get(1)?;
            if let Some(score) = query.score(&body) {
                let hit = (std::cmp::Reverse(score), row.get::<_, String>(0)?, body);
                let pos = best.partition_point(|prev| prev < &hit);
                if pos < SEARCH_LIMIT {
                    best.insert(pos, hit);
                    best.truncate(SEARCH_LIMIT);
                }
            }
        }
        return Ok(best.into_iter().map(|(_, uri, body)| (uri, body)).collect());
    }
    // Count different subject terms per eligible record. Repetitions in a chunk or across
    // overlapping chunks get one vote, and private documents never contribute statistics.
    // unicode61 indexes an unspaced Chinese sentence as one token. Match a literal Han
    // phrase against the approved body, including publications outside the fuzzy sample.
    // A phrase alone (ordinal -1) cannot satisfy a mixed query that also
    // contains searchable words. Require at least one indexed word in that case.
    let sql = format!(
        "WITH published AS NOT MATERIALIZED ({PUBLIC_RECORDS}), hits AS (
            SELECT p.id,p.source_uri,c.ordinal,term.value FROM json_each(?2) term
            CROSS JOIN chunk_fts('\"' || term.value || '\"') f
            JOIN chunks c ON c.id=f.rowid
            JOIN published p ON p.id=c.document_id AND instr(p.body,c.content)>0
            UNION ALL
            SELECT p.id,p.source_uri,-1,term.value FROM json_each(?3) term
            CROSS JOIN published p WHERE instr(p.body,term.value)>0
         ), ranked AS (
            SELECT id,source_uri,min(ordinal) AS first_chunk,count(DISTINCT value) AS coverage
            FROM hits GROUP BY id,source_uri
            HAVING json_array_length(?2)=0 OR max(ordinal)>=0
            ORDER BY coverage DESC,source_uri LIMIT ?4
         )
         SELECT r.source_uri,coalesce(c.content,d.body) FROM ranked r
         JOIN documents d ON d.id=r.id
         LEFT JOIN chunks c ON c.document_id=r.id AND c.ordinal=r.first_chunk
         ORDER BY r.coverage DESC,r.source_uri"
    );
    let mut statement = snapshot.prepare_cached(&sql)?;
    let rows = statement.query_map(
        params![
            MAX_PUBLICATION_BYTES as i64,
            serde_json::to_string(&query.words)?,
            serde_json::to_string(&query.han_phrases)?,
            SEARCH_LIMIT as i64
        ],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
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

fn match_excerpt<'a>(chunk: &str, terms: impl Iterator<Item = &'a String>) -> String {
    if chunk.chars().count() <= EXCERPT_CHARS {
        return chunk.to_owned();
    }
    // ASCII case folding keeps byte offsets valid for the original UTF-8.
    let lower = chunk.to_ascii_lowercase();
    let anchor = terms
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
