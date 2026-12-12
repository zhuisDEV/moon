//! Rotate through existing edges independently of the dirty document queue.
//! An audit can nominate work, never publish an edge or erase its provenance.
use super::{Job, Pair, discovery::enqueue, endpoint, job_row};
use crate::relationships::project;
use anyhow::Result;
use rusqlite::{OptionalExtension, Transaction, params};

const EDGES: i64 = 8;
const INTERVAL_MS: i64 = 60_000;
const PRIORITY: i64 = 1500;

pub(super) fn run(tx: &Transaction<'_>, now: i64) -> Result<()> {
    let (mut cursor, mut through, last): (i64, i64, i64) = tx.query_row(
        "SELECT audit_cursor,audit_through,audit_at_ms FROM relationship_discovery",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if last > 0 && now >= last && now - last < INTERVAL_MS {
        return Ok(());
    }
    // Freeze the end of each pass. Even a steady stream of new links must
    // leave time for the oldest edges to be checked again.
    if through == 0 {
        through = tx.query_row(
            "SELECT coalesce(max(rowid),0) FROM vault_relationships",
            [],
            |r| r.get(0),
        )?;
    }
    let mut stmt = tx.prepare_cached(
        "SELECT from_id,to_id,from_revision,to_revision,kind,basis,disposition,
                from_reference,from_start,from_end,to_reference,to_start,to_end,rowid
         FROM vault_relationships WHERE rowid>?1 AND rowid<=?2 ORDER BY rowid LIMIT ?3",
    )?;
    let mut rows = stmt.query(params![cursor, through, EDGES])?;
    let (mut checked, mut nominated) = (0, 0_i64);
    while let Some(row) = rows.next()? {
        cursor = row.get(13)?;
        checked += 1;
        nominated += i64::from(check(tx, row, now)?);
    }
    if checked < EDGES || cursor >= through {
        cursor = 0;
        through = 0;
    }
    tx.execute(
        "UPDATE relationship_discovery SET audit_cursor=?1,audit_through=?2,audit_at_ms=?3,
         audit_checked=audit_checked+?4,audit_nominated=audit_nominated+?5",
        params![cursor, through, now, checked, nominated],
    )?;
    Ok(())
}

// Follow only a canonical scoped identity. A second correction can arrive
// before the first one was reviewed. Claims retain their own document IDs.
fn successor(tx: &Transaction<'_>, id: i64) -> Result<i64> {
    Ok(tx.prepare_cached(
        "SELECT h.document_id FROM memory_items m
         JOIN memory_heads h ON h.scope=m.identity_scope AND h.canonical_key=m.canonical_key
         WHERE m.document_id=?1 AND m.superseded_by IS NOT NULL
         UNION ALL
         SELECT latest.document_id FROM topic_revisions old
         JOIN topic_revisions latest ON latest.topic_id=old.topic_id
           AND latest.revision=(SELECT max(r.revision) FROM topic_revisions r WHERE r.topic_id=old.topic_id)
         WHERE old.document_id=?1 AND latest.revision>old.revision AND latest.redacted=0
         LIMIT 1",
    )?.query_row([id], |r| r.get(0)).optional()?.unwrap_or(id))
}

// A proposed link can lose its endpoint before its first review.
// Reuse the nomination only, never its former text or judgement.
pub(super) fn nominate_successors(tx: &Transaction<'_>, job: &Job, now: i64) -> Result<()> {
    if job.state != "review" {
        return Ok(());
    }
    let a = successor(tx, job.left)?;
    let b = successor(tx, job.right)?;
    if a != b
        && let Some(current) = Pair::load(tx, a.min(b), a.max(b))?
        && current.hash != job.hash
    {
        enqueue(
            tx,
            &current.left,
            &current.right,
            &current.hash,
            PRIORITY,
            now,
        )?;
    }
    Ok(())
}

fn check(tx: &Transaction<'_>, row: &rusqlite::Row<'_>, now: i64) -> Result<bool> {
    let from = row.get(0)?;
    let to = row.get(1)?;
    if let Some(anchor) = endpoint(tx, from)?
        && project(tx, &anchor, row)?.is_some()
    {
        return Ok(false);
    }
    let a = successor(tx, from)?;
    let b = successor(tx, to)?;
    if a == b {
        return Ok(false);
    }
    let Some(pair) = Pair::load(tx, a.min(b), a.max(b))? else {
        // Withdrawn, expired, incomplete or incompatible evidence. Leave it
        // alone: the owner can restore a source in a subsequent generation.
        return Ok(false);
    };
    let job = tx
        .prepare_cached(
            "SELECT id,left_id,right_id,snapshot_hash,state,proposal_json,proposal_hash
         FROM relationship_jobs WHERE left_id=?1 AND right_id=?2 AND snapshot_hash=?3",
        )?
        .query_row(
            params![pair.left.doc_id, pair.right.doc_id, pair.hash],
            job_row,
        )
        .optional()?;
    let Some(job) = job else {
        return enqueue(tx, &pair.left, &pair.right, &pair.hash, PRIORITY, now);
    };
    // A superseded edge can point at a pair that has already received its
    // own judgement. Never reopen that pair on the old edge's authority.
    if (a, b) != (from, to) || job.state != "linked" {
        return Ok(false);
    }
    // Invalid offsets with an unchanged snapshot cannot create a second job.
    // Reuse only a verifiable proposal for a fresh independent review. A bad
    // proposal must not poison the queue or block the next edge in this pass.
    if job.verified_proposal(&pair).is_none() {
        return Ok(false);
    }
    Ok(tx.execute(
        "UPDATE relationship_jobs SET state='review',ready_since_ms=?2,
         after_night=last_night,priority=max(priority,?3)
         WHERE id=?1 AND state='linked' AND lease_token IS NULL",
        params![job.id, now, PRIORITY],
    )? == 1)
}
