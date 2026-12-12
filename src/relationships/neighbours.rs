//! Small, current neighbourhoods for automatic work. The public traversal
//! can search deeper, but an automatic pass must stay bounded even at a hub.
use super::{Endpoint, Relation, project};
use anyhow::Result;
use rusqlite::{Transaction, params};

const PER_DIRECTION: i64 = 8;

/// The caller must resolve the anchor in this same snapshot. Each edge is
/// checked against that fingerprint and its peer's current originals.
pub(crate) fn current_neighbours(
    tx: &Transaction<'_>,
    anchor: &Endpoint,
    limit: usize,
) -> Result<Vec<(Endpoint, Relation)>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    // Each index has rowid as its tie-break. Cap both scans before sorting
    // so an arbitrary number of outgoing edges cannot crowd out backlinks.
    let mut stmt = tx.prepare_cached(
        "WITH outgoing AS MATERIALIZED (
            SELECT * FROM vault_relationships INDEXED BY vault_relationship_from
            WHERE from_id=?1 ORDER BY rowid DESC LIMIT ?2
         ), incoming AS MATERIALIZED (
            SELECT * FROM vault_relationships INDEXED BY vault_relationship_to
            WHERE to_id=?1 ORDER BY rowid DESC LIMIT ?2
         )
         SELECT from_id,to_id,from_revision,to_revision,kind,basis,disposition,
                from_reference,from_start,from_end,to_reference,to_start,to_end
         FROM (SELECT * FROM outgoing UNION ALL SELECT * FROM incoming)
         ORDER BY (kind='contradicts' AND disposition='unresolved') DESC,
                  (disposition='unresolved') DESC, (kind='qualifies') DESC,
                  min(from_id,to_id),max(from_id,to_id)",
    )?;
    let mut rows = stmt.query(params![anchor.doc_id, PER_DIRECTION])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(link) = project(tx, anchor, row)? {
            result.push(link);
            if result.len() == limit {
                break;
            }
        }
    }
    Ok(result)
}

/// The caller has already admitted this document for retrieval. Most hits
/// have no edges, so look up two index entries before rebuilding any originals.
pub(crate) fn linked_neighbours(
    tx: &Transaction<'_>,
    id: i64,
    limit: usize,
) -> Result<Vec<(Endpoint, Relation)>> {
    let linked: bool = tx
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM vault_relationships WHERE from_id=?1)
             OR EXISTS(SELECT 1 FROM vault_relationships WHERE to_id=?1)",
        )?
        .query_row([id], |r| r.get(0))?;
    if linked && let Some(anchor) = super::endpoint(tx, id)? {
        return current_neighbours(tx, &anchor, limit);
    }
    Ok(Vec::new())
}
