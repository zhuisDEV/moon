//! A changed record nominates a small set of peers. A nomination is never an
//! edge. Only an evidence-backed judgement can write vault_relationships.
use super::{Endpoint, endpoint, pair_hash};
use crate::memory::{filtered_relationship_terms, identifier_tokens, relationship_terms};
use crate::relationships::current_neighbours;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

const ANCHORS: usize = 8;
const MAX_PEERS: usize = 6;
const POSTINGS: usize = 32;
const MAX_TERMS: usize = 48;

struct Term {
    key: i64,
    identifier: bool,
}

fn has_separator(code: &str) -> bool {
    code.contains(['-', '_'])
}

// Each scope has a separate vocabulary. Use the same stemmer, stop words and
// Chinese bigrams as retrieval. There is no extra plaintext copy of the record.
fn terms(scope: &str, text: &str) -> Vec<Term> {
    let prefix = Sha256::new()
        .chain_update(scope.as_bytes())
        .chain_update([0]);
    // Use a single, unstemmed term for RM-728. Its fragments are neither
    // independent subject words nor evidence of a match with RM_728.
    let mut codes = BTreeSet::new();
    for code in identifier_tokens(text).filter(|code| has_separator(code)) {
        codes.insert(code.to_ascii_lowercase());
        if codes.len() == MAX_TERMS {
            break;
        }
    }
    let words = if codes.is_empty() {
        relationship_terms(text)
    } else {
        filtered_relationship_terms(text, has_separator)
    };
    let mut terms: Vec<_> = codes
        .into_iter()
        .chain(words)
        .filter(|t| t.len() <= 64 && !t.chars().all(char::is_numeric))
        .map(|t| {
            let identifier =
                t.bytes().any(|b| b.is_ascii_digit()) && t.bytes().any(|b| b.is_ascii_alphabetic());
            let hash = prefix.clone().chain_update(t.as_bytes()).finalize();
            Term {
                key: i64::from_le_bytes(hash[..8].try_into().unwrap()),
                identifier,
            }
        })
        .collect();
    if terms.len() > MAX_TERMS {
        terms.sort_by_key(|t| !t.identifier);
        terms.truncate(MAX_TERMS);
    }
    terms
}

fn index(
    tx: &Transaction<'_>,
    id: i64,
    revision: &str,
    terms: &[Term],
    distant: bool,
) -> Result<()> {
    let keys: Vec<_> = terms.iter().map(|t| t.key).collect();
    tx.execute("DELETE FROM relationship_terms WHERE document_id=?1", [id])?;
    tx.execute(
        "INSERT OR IGNORE INTO relationship_terms(term,document_id)
                SELECT value,?1 FROM json_each(?2)",
        params![id, serde_json::to_string(&keys)?],
    )?;
    tx.execute(
        "INSERT INTO relationship_discovery_windows(document_id,before_id,indexed_revision)
                VALUES(?1,?3,?2) ON CONFLICT(document_id) DO UPDATE SET
                before_id=excluded.before_id,indexed_revision=excluded.indexed_revision",
        params![id, revision, if distant { id } else { 0 }],
    )?;
    Ok(())
}

#[derive(Default)]
struct LexicalScore {
    weight: i64,
    rare_code: bool,
    unique_terms: i64,
    uncommon_terms: i64,
    shared_code: bool,
    distinctive: bool,
}

fn lexical(
    db: &Connection,
    exclude: Option<i64>,
    terms: &[Term],
    bounded: bool,
) -> Result<Vec<(i64, i64)>> {
    let mut lookup = db.prepare_cached(
        "SELECT document_id FROM relationship_terms WHERE term=?1 AND document_id IS NOT ?2
         ORDER BY document_id DESC LIMIT ?3",
    )?;
    let mut scores = BTreeMap::<i64, LexicalScore>::new();
    for term in terms {
        let hits = lookup
            .query_map(params![term.key, exclude, POSTINGS as i64 + 1], |r| {
                r.get::<_, i64>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Saturated postings often describe a repeated template. They can
        // refine a match on a code or name, but cannot alone trigger a model
        // call. Plain query hints do not enqueue work and keep their overlap.
        let rare = hits.len() <= 4;
        let distinctive = hits.len() <= POSTINGS || term.identifier;
        let weight = if rare {
            8
        } else if distinctive {
            3
        } else {
            1
        };
        let unique = hits.len() == 1;
        for id in hits.into_iter().take(POSTINGS) {
            let score = scores.entry(id).or_default();
            score.weight += weight;
            score.rare_code |= rare && term.identifier;
            score.unique_terms += i64::from(unique);
            score.uncommon_terms += i64::from(rare && !unique);
            score.shared_code |= term.identifier;
            score.distinctive |= distinctive;
        }
    }
    // A shared, uncommon code should outrank even a long repeated template
    // on a cold index. A correction still takes precedence.
    let mut ranked: Vec<_> = scores
        .into_iter()
        .filter(|(_, score)| score.distinctive || (exclude.is_none() && score.weight >= 3))
        .map(|(id, score)| {
            // Repeated sentence frames must not outrank two unusual
            // subject words just because the frame has many bigrams.
            let lexical = if bounded {
                let common = score.weight - (score.unique_terms + score.uncommon_terms) * 8;
                (score.unique_terms * 20
                    + (score.uncommon_terms * 4).min(12)
                    + common.min(6)
                    + i64::from(score.shared_code) * 20)
                    .min(64)
            } else {
                score.weight.min(64)
            };
            (id, lexical + if score.rare_code { 80 } else { 0 })
        })
        .collect();
    ranked.sort_unstable_by_key(|&(id, score)| Reverse((score, id)));
    Ok(ranked)
}

/// Hints only. As with discovery, a caller must check current scope, eligibility
/// and actual wording before offering any record as evidence.
pub(crate) fn hints_for_query(db: &Connection, scope: &str, query: &str) -> Result<Vec<i64>> {
    Ok(lexical(db, None, &terms(scope, query), false)?
        .into_iter()
        .take(POSTINGS)
        .map(|(id, _)| id)
        .collect())
}

// A template can score highly on wording even for two different records.
// The capped worker skips this lexical signal. Previously reviewed paths
// still take precedence. Uncapped discovery keeps the low-priority job.
// Multiple codes may describe a relationship in their own right.
fn single_code(text: &str) -> Option<&str> {
    let mut codes = identifier_tokens(text);
    let first = codes.next()?;
    codes
        .all(|code| first.eq_ignore_ascii_case(code))
        .then_some(first)
}

#[derive(Default)]
struct Priority {
    lexical: i64,
    graph: i64,
}

impl Priority {
    fn score(&self) -> i64 {
        self.lexical.max(self.graph)
    }
}

fn nominate(
    tx: &Transaction<'_>,
    anchor: &Endpoint,
    id: i64,
    priority: Priority,
    now: i64,
    bounded: bool,
) -> Result<()> {
    if anchor.doc_id == id {
        return Ok(());
    }
    let Some(peer) = endpoint(tx, id)? else {
        return Ok(());
    };
    if !anchor.compatible(&peer) {
        return Ok(());
    }
    let priority = match (single_code(&anchor.text), single_code(&peer.text)) {
        (Some(a), Some(b)) if priority.lexical > 0 && !a.eq_ignore_ascii_case(b) => {
            if bounded && priority.graph == 0 {
                return Ok(());
            }
            priority.graph.max(1)
        }
        _ => priority.score(),
    };
    let (left, right) = if id < anchor.doc_id {
        (&peer, anchor)
    } else {
        (anchor, &peer)
    };
    let hash = pair_hash(&left.revision, &right.revision)?;
    enqueue(tx, left, right, &hash, priority, now)?;
    Ok(())
}

pub(super) fn enqueue(
    tx: &Transaction<'_>,
    left: &Endpoint,
    right: &Endpoint,
    hash: &str,
    priority: i64,
    now: i64,
) -> Result<bool> {
    let derived = [left, right]
        .iter()
        .any(|e| matches!(e.kind.as_str(), "source_claim" | "topic_summary"));
    // Discovery can improve the order of an unclaimed job. It cannot revive
    // a dismissed proposal, overwrite a lease, or hijack an existing review.
    let changed = tx.execute(
        "INSERT INTO relationship_jobs(left_id,right_id,snapshot_hash,state,ready_since_ms,priority)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(left_id,right_id,snapshot_hash) DO UPDATE SET priority=excluded.priority
         WHERE state='l1' AND l1_attempts=0 AND priority<excluded.priority",
        params![left.doc_id,right.doc_id,hash,if derived {"l2"} else {"l1"},now,priority])?;
    Ok(changed == 1)
}

// A changed citation invalidates the former edge. Revisit its exact pair
// before exploring new pairs. Previous judgements convey no review authority.
fn prior_peers(tx: &Transaction<'_>, id: i64) -> Result<Vec<i64>> {
    Ok(tx
        .prepare_cached(
            "WITH origins(id) AS MATERIALIZED (
                SELECT ?1 UNION ALL SELECT document_id FROM memory_items
                WHERE superseded_by=?1 LIMIT 3
             )
             SELECT to_id FROM vault_relationships WHERE from_id IN origins
             UNION ALL SELECT from_id FROM vault_relationships WHERE to_id IN origins LIMIT 2",
        )?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn visit(
    tx: &Transaction<'_>,
    id: i64,
    now: i64,
    queued_ms: Option<i64>,
    sample: bool,
    bounded: bool,
) -> Result<()> {
    let Some(anchor) = endpoint(tx, id)? else {
        tx.execute("DELETE FROM relationship_terms WHERE document_id=?1", [id])?;
        tx.execute(
            "DELETE FROM relationship_discovery_windows WHERE document_id=?1",
            [id],
        )?;
        return Ok(());
    };
    let indexed: Option<String> = tx
        .query_row(
            "SELECT indexed_revision FROM relationship_discovery_windows WHERE document_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    // Refresh affected postings on the normal bounded scan of older vaults.
    // This marker belongs to the index only. Evidence and pair hashes stay valid.
    let tagged = identifier_tokens(&anchor.text)
        .any(has_separator)
        .then(|| format!("codes:{}", anchor.revision));
    let revision = tagged.as_deref().unwrap_or(&anchor.revision);
    let updated = indexed.as_deref() != Some(revision);
    if !updated && queued_ms.is_none() {
        if sample {
            explore(tx, &anchor, now, bounded)?;
        }
        return Ok(());
    }
    let mut peers = BTreeMap::<i64, Priority>::new();
    let boost = if queued_ms.is_some_and(|ms| ms > 0) {
        1000
    } else {
        0
    };
    // Stable across restarts even if the database allocates mostly even IDs.
    let probe = Sha256::digest(id.to_le_bytes())[0] % 8;
    if updated {
        let keys = terms(&anchor.scope, &anchor.text);
        index(tx, id, revision, &keys, !bounded || probe == 0)?;
        let ranked = lexical(tx, Some(id), &keys, bounded)?;
        for (i, (other, score)) in ranked.into_iter().take(3).enumerate() {
            // A lone common phrase merits at most one attempt, and only
            // while there is room. Keep independent evidence signals.
            if bounded && score < 12 && (i > 0 || !sample) {
                break;
            }
            peers.entry(other).or_default().lexical = boost + score;
        }
        for other in prior_peers(tx, id)? {
            peers.entry(other).or_default().graph = boost + 500;
        }
    }
    if updated && sample {
        // A small local sample still reaches the judge with zero word overlap.
        let mut stmt = tx.prepare_cached(
            "SELECT id FROM documents WHERE active=1 AND scope=?1 AND id<?2
             AND source_kind IN ('memory','source_claim','topic_summary')
             ORDER BY id DESC LIMIT 3",
        )?;
        let nearby = stmt
            .query_map(params![anchor.scope, id], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Bootstrap a small scope even without shared words. Once it grows,
        // sample a fraction of otherwise unmatched records.
        let count = if !bounded || nearby.len() <= 2 {
            2
        } else {
            usize::from(probe == 1 && peers.is_empty())
        };
        for other in nearby.into_iter().take(count) {
            peers.entry(other).or_default();
        }
    }
    // Completing A–B and B–C wakes both endpoints. Recheck both sides of
    // each hop, then ask about A–C independently. Links are not transitive.
    let direct = current_neighbours(tx, &anchor, 2)?;
    for (via, _) in &direct {
        for (other, _) in current_neighbours(tx, via, 3)? {
            if other.doc_id != id && !direct.iter().any(|(e, _)| e.doc_id == other.doc_id) {
                let peer = peers.entry(other.doc_id).or_default();
                peer.graph = peer.graph.max(boost + 20);
                break;
            }
        }
    }
    let mut ranked: Vec<_> = peers.into_iter().collect();
    ranked.sort_unstable_by_key(|(other, priority)| (Reverse(priority.score()), *other));
    for (other, priority) in ranked.into_iter().take(MAX_PEERS) {
        nominate(tx, &anchor, other, priority, now, bounded)?;
    }
    Ok(())
}

// During idle reconciliation, sample at most two distant records per
// generation (one on a sampled subset in capped mode). The cursor starts at
// the anchor, visits a midpoint, then the oldest record and stops at zero.
fn explore(tx: &Transaction<'_>, anchor: &Endpoint, now: i64, bounded: bool) -> Result<()> {
    let id = anchor.doc_id;
    let before: i64 = tx.query_row(
        "SELECT before_id FROM relationship_discovery_windows WHERE document_id=?1",
        [id],
        |r| r.get(0),
    )?;
    if before == 0 {
        return Ok(());
    }
    let oldest: Option<i64> = tx.query_row(
        "SELECT min(id) FROM documents WHERE scope=?1 AND active=1 AND id<?2
         AND source_kind IN ('memory','source_claim','topic_summary')",
        params![anchor.scope, id],
        |r| r.get(0),
    )?;
    let mut next = 0;
    if let Some(first) = oldest {
        let peer = if before == id {
            tx.query_row(
                "SELECT max(id) FROM documents WHERE scope=?1 AND active=1 AND id<=?2
                 AND source_kind IN ('memory','source_claim','topic_summary')",
                params![anchor.scope, first + (id - first) / 2],
                |r| r.get::<_, i64>(0),
            )?
        } else {
            first
        };
        if !bounded && peer > first {
            next = peer;
        }
        nominate(tx, anchor, peer, Priority::default(), now, bounded)?;
    }
    tx.execute(
        "UPDATE relationship_discovery_windows SET before_id=?2 WHERE document_id=?1",
        params![id, next],
    )?;
    Ok(())
}

// Keep indexing real signals while either queue is busy. Otherwise a large
// import alone can create weeks of zero-overlap model calls. These probes
// pause at a day's default graph capacity in capped mode, and at 128 L1
// or 32 L2 jobs for the original uncapped configuration.
fn can_sample(tx: &Transaction<'_>, bounded: bool) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM relationship_jobs WHERE state='l1' LIMIT 1 OFFSET ?1)
            AND NOT EXISTS(SELECT 1 FROM relationship_jobs WHERE state IN ('l2','review') LIMIT 1 OFFSET ?2)",
        if bounded {[23,7]} else {[127,31]},
        |r| r.get(0),
    )?)
}

pub(super) fn discover(tx: &Transaction<'_>, now: i64, bounded: bool) -> Result<()> {
    super::audit::run(tx, now)?;
    // An indexed scan from each end reserves capacity for older work under
    // sustained writes. A migrated row has queued_ms=0 until it changes.
    let mut pending = BTreeMap::new();
    for order in ["DESC", "ASC"] {
        let mut stmt = tx.prepare_cached(&format!(
            "SELECT document_id,queued_ms FROM relationship_pending
             ORDER BY queued_ms {order},document_id {order} LIMIT ?1"
        ))?;
        for row in stmt.query_map([ANCHORS as i64 / 2], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })? {
            let (id, ms) = row?;
            pending.insert(id, ms);
        }
    }
    if !pending.is_empty() {
        let sample = can_sample(tx, bounded)?;
        for (id, ms) in pending {
            visit(tx, id, now, Some(ms), sample, bounded)?;
            tx.execute(
                "DELETE FROM relationship_pending WHERE document_id=?1",
                [id],
            )?;
        }
        return Ok(());
    }
    // Recheck time-dependent validity and recover missed changes. Bound speculative
    // work even when two stages poll and many older jobs remain pending.
    let (cursor, completed_at): (i64, i64) = tx.query_row(
        "SELECT last_id,completed_at_ms FROM relationship_discovery",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if now.saturating_sub(completed_at) < 60_000 {
        return Ok(());
    }
    let sample = can_sample(tx, bounded)?;
    let ids = tx
        .prepare_cached(
            "SELECT id FROM documents WHERE id>?1 AND active=1
         AND source_kind IN ('memory','source_claim','topic_summary') ORDER BY id LIMIT ?2",
        )?
        .query_map(params![cursor, ANCHORS as i64], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for &id in &ids {
        visit(tx, id, now, None, sample, bounded)?;
    }
    let next = if ids.len() == ANCHORS {
        ids[ANCHORS - 1]
    } else {
        0
    };
    tx.execute(
        "UPDATE relationship_discovery SET last_id=?1,completed_at_ms=?2",
        params![next, now],
    )?;
    Ok(())
}
