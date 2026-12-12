//! Model-judged connections between two current records in one exact scope.
//! Reads project both directions of the same judgement under a single snapshot.
mod endpoints;
mod neighbours;
pub mod review;
#[cfg(test)]
mod tests;

use crate::Store;
use anyhow::{Context, Result, ensure};
pub(crate) use endpoints::endpoint;
pub(crate) use neighbours::{current_neighbours, linked_neighbours};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

const MAX_RESULTS: usize = 16;
const MAX_QUOTE: usize = 512;

#[derive(Clone, Debug, Serialize)]
pub(super) struct Endpoint {
    pub doc_id: i64,
    pub scope: String,
    pub kind: String,
    pub reference: String,
    pub revision: String,
    pub text: String,
    pub originals: Vec<Original>,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Original {
    pub reference: String,
    pub origin: String,
    pub attribution: String,
    pub recorded_at_ms: i64,
    pub context: String,
    pub quote: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Judgement {
    pub kind: String,
    pub basis: String,
    pub disposition: String,
    pub left_reference: String,
    pub left_quote: String,
    pub right_reference: String,
    pub right_quote: String,
}

#[derive(Debug, Serialize)]
pub struct Relation {
    pub direction: &'static str,
    pub kind: String,
    pub basis: String,
    pub disposition: String,
    pub reference: String,
    pub citations: [Citation; 2],
}

#[derive(Debug, Serialize)]
pub struct Citation {
    pub reference: String,
    pub quote: String,
}

fn anchored<'a>(
    e: &'a Endpoint,
    reference: &str,
    quote: &str,
) -> Result<(&'a Original, usize, usize)> {
    ensure!(
        !quote.trim().is_empty() && quote.len() <= MAX_QUOTE,
        "invalid relationship evidence quote"
    );
    let original = e
        .originals
        .iter()
        .find(|o| o.reference == reference)
        .context("unknown relationship evidence reference")?;
    let mut hits = original.quote.match_indices(quote);
    let (start, _) = hits
        .next()
        .context("quote missing from relationship evidence")?;
    ensure!(
        hits.next().is_none(),
        "ambiguous relationship evidence quote"
    );
    Ok((original, start, start + quote.len()))
}

pub(super) fn record_link(
    tx: &Transaction<'_>,
    left: &Endpoint,
    right: &Endpoint,
    j: &Judgement,
) -> Result<()> {
    ensure!(
        left.doc_id != right.doc_id && left.compatible(right),
        "ineligible relationship pair"
    );
    ensure!(
        matches!(
            j.kind.as_str(),
            "supports" | "qualifies" | "related" | "contradicts"
        ) && matches!(j.basis.as_str(), "explicit" | "inferred")
            && matches!(j.disposition.as_str(), "supported" | "unresolved")
            && (j.kind != "contradicts" || j.disposition == "unresolved"),
        "invalid relationship judgement"
    );
    let fresh = |e: &Endpoint| -> Result<Endpoint> {
        endpoint(tx, e.doc_id)?
            .filter(|current| current.revision == e.revision && current.scope == e.scope)
            .context("relationship endpoint is stale")
    };
    let left = fresh(left)?;
    let right = fresh(right)?;
    let (a, a_start, a_end) = anchored(&left, &j.left_reference, &j.left_quote)?;
    let (b, b_start, b_end) = anchored(&right, &j.right_reference, &j.right_quote)?;
    ensure!(
        j.kind != "supports" || a.origin != b.origin,
        "repeated original is not independent corroboration"
    );
    tx.execute("INSERT INTO vault_relationships
        (from_id,to_id,from_revision,to_revision,kind,basis,disposition,from_reference,from_start,from_end,to_reference,to_start,to_end)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
        ON CONFLICT DO UPDATE SET from_id=excluded.from_id,to_id=excluded.to_id,
        from_revision=excluded.from_revision,to_revision=excluded.to_revision,kind=excluded.kind,
        basis=excluded.basis,disposition=excluded.disposition,
        from_reference=excluded.from_reference,from_start=excluded.from_start,from_end=excluded.from_end,
        to_reference=excluded.to_reference,to_start=excluded.to_start,to_end=excluded.to_end",
        params![left.doc_id,right.doc_id,left.revision,right.revision,j.kind,j.basis,j.disposition,
                a.reference,a_start as i64,a_end as i64,b.reference,b_start as i64,b_end as i64])?;
    Ok(())
}

pub(crate) fn citation(e: &Endpoint, reference: String, start: i64, end: i64) -> Option<Citation> {
    let original = e.originals.iter().find(|o| o.reference == reference)?;
    let quote = original
        .quote
        .get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)?;
    if quote.trim().is_empty() || quote.len() > MAX_QUOTE {
        return None;
    }
    Some(Citation {
        reference,
        quote: quote.into(),
    })
}

impl Endpoint {
    fn compatible(&self, other: &Self) -> bool {
        self.scope == other.scope
            && (self.kind == other.kind
                || matches!(
                    (self.kind.as_str(), other.kind.as_str()),
                    ("source_claim", "topic_summary") | ("topic_summary", "source_claim")
                ))
    }
}

// All read paths check the same endpoint versions and original byte ranges,
// including bounded neighbour sampling for background work.
fn project(
    tx: &Transaction<'_>,
    subject: &Endpoint,
    row: &rusqlite::Row<'_>,
) -> Result<Option<(Endpoint, Relation)>> {
    let from_id: i64 = row.get(0)?;
    let to_id: i64 = row.get(1)?;
    let outgoing = subject.doc_id == from_id;
    let (other_id, subject_revision, other_revision) = if outgoing {
        (to_id, 2, 3)
    } else if subject.doc_id == to_id {
        (from_id, 3, 2)
    } else {
        return Ok(None);
    };
    if subject.revision != row.get::<_, String>(subject_revision)? {
        return Ok(None);
    }
    let Some(other) = endpoint(tx, other_id)? else {
        return Ok(None);
    };
    if !subject.compatible(&other) || other.revision != row.get::<_, String>(other_revision)? {
        return Ok(None);
    }
    let (from, to) = if outgoing {
        (subject, &other)
    } else {
        (&other, subject)
    };
    let Some(from_quote) = citation(from, row.get(7)?, row.get(8)?, row.get(9)?) else {
        return Ok(None);
    };
    let Some(to_quote) = citation(to, row.get(10)?, row.get(11)?, row.get(12)?) else {
        return Ok(None);
    };
    let relation = Relation {
        direction: if outgoing { "outgoing" } else { "backlink" },
        kind: row.get(4)?,
        basis: row.get(5)?,
        disposition: row.get(6)?,
        reference: other.reference.clone(),
        citations: [from_quote, to_quote],
    };
    Ok(Some((other, relation)))
}

fn relations(tx: &Transaction<'_>, subject: &Endpoint) -> Result<Vec<Relation>> {
    let mut stmt=tx.prepare_cached("SELECT from_id,to_id,from_revision,to_revision,kind,basis,disposition,
        from_reference,from_start,from_end,to_reference,to_start,to_end
        FROM vault_relationships WHERE (from_id=?1 AND from_revision=?2) OR (to_id=?1 AND to_revision=?2)
        ORDER BY (kind='contradicts' AND disposition='unresolved') DESC, (disposition='unresolved') DESC, min(from_id,to_id),max(from_id,to_id)")?;
    let mut rows = stmt.query(params![subject.doc_id, subject.revision])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let Some((_, relation)) = project(tx, subject, row)? else {
            continue;
        };
        result.push(relation);
        if result.len() >= MAX_RESULTS {
            break;
        }
    }
    Ok(result)
}

impl Store {
    /// Trusted local inspection. The OpenClaw public tool uses only the opaque
    /// publication reference route below, and never accepts a caller-supplied scope.
    pub fn vault_relations(&self, scope: &str, document_id: i64) -> Result<Vec<Relation>> {
        let tx = self.connection.unchecked_transaction()?;
        let result = match endpoint(&tx, document_id)? {
            Some(e) if e.scope == scope => relations(&tx, &e)?,
            _ => Vec::new(),
        };
        tx.commit()?;
        Ok(result)
    }

    pub fn vault_public_relations(&self, reference: &str) -> Result<Vec<Relation>> {
        let Some((nonce, digest)) = reference
            .strip_prefix("moon:pub:")
            .and_then(|s| s.split_once(':'))
        else {
            return Ok(Vec::new());
        };
        if nonce.len() != 32
            || digest.len() != 64
            || ![nonce, digest].iter().all(|s| {
                s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        {
            return Ok(Vec::new());
        }
        let tx = self.connection.unchecked_transaction()?;
        let id=tx.query_row("SELECT d.id FROM documents d JOIN memory_publications p ON p.document_id=d.id WHERE d.source_uri=?1",
           [format!("memory://publication/{nonce}")],|r|r.get::<_,i64>(0)).optional()?;
        let result = if let Some(id) = id
            && let Some(e) = endpoint(&tx, id)?
            && e.kind == "publication"
            && e.reference == reference
        {
            relations(&tx, &e)?
        } else {
            Vec::new()
        };
        tx.commit()?;
        Ok(result)
    }
}
