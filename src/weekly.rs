//! Recoverable weekly organisation. Only a separate reviewer can commit a
//! proposed set, against the same originals and revisions that it inspected.
pub mod categories;
use crate::topics::weekly as topics;
use crate::{
    Store,
    chunking::sha256_hex,
    relationships::{Endpoint, endpoint},
    store::{now_ms, random_nonce},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod selection;
mod sizes;
#[cfg(test)]
mod tests;
use selection::{new_batch, snapshot};

const MAX_SNAPSHOT_BYTES: usize = 128 * 1024;
const MAX_PROPOSAL_BYTES: usize = 24 * 1024;

fn digest(value: &impl Serialize) -> Result<String> {
    Ok(sha256_hex(&serde_json::to_string(value)?))
}

#[derive(Serialize)]
struct Snapshot {
    scope: String,
    records: Vec<Endpoint>,
    categories: Vec<Value>,
    topics: Vec<Value>,
}

#[derive(Debug)]
struct Batch {
    id: i64,
    scope: String,
    docs: Vec<i64>,
    hash: String,
    state: String,
    proposal: Option<String>,
    proposal_hash: Option<String>,
}

fn load_batch(tx: &Transaction<'_>, id: i64) -> Result<Batch> {
    let (scope,raw,hash,state,proposal,proposal_hash):(String,String,String,String,Option<String>,Option<String>)=tx.query_row(
        "SELECT scope,documents_json,snapshot_hash,state,proposal_json,proposal_hash FROM weekly_batches WHERE id=?1",
        [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
    Ok(Batch {
        id,
        scope,
        docs: serde_json::from_str(&raw)?,
        hash,
        state,
        proposal,
        proposal_hash,
    })
}

fn current(tx: &Transaction<'_>, batch: &Batch) -> Result<Option<Snapshot>> {
    let selected_at: String = tx.query_row(
        "SELECT min(occurrence) FROM weekly_slots WHERE batch_id=?1",
        [batch.id],
        |r| r.get(0),
    )?;
    let Some(snap) = snapshot(tx, &batch.scope, &batch.docs, &selected_at)? else {
        return Ok(None);
    };
    Ok((digest(&snap)? == batch.hash).then_some(snap))
}

fn finish(tx: &Transaction<'_>, id: i64, status: &str, changes: usize) -> Result<()> {
    tx.execute(
        "UPDATE weekly_batches SET state=?1,proposal_json=NULL,changed_count=?2 WHERE id=?3",
        params![status, changes as i64, id],
    )?;
    Ok(())
}

mod proof;
pub(crate) use proof::{purge_source, source_delete_impact};

#[derive(Clone, Copy)]
struct Limits {
    size: usize,
    batches: usize,
    calls: usize,
    cutoff: i64,
}

fn allocated(tx: &Transaction<'_>, date: &str) -> Result<(usize, usize)> {
    Ok(tx.query_row(
        "SELECT (SELECT count(*) FROM weekly_slots WHERE occurrence=?1),
        (SELECT count(*) FROM weekly_attempts WHERE occurrence=?1)",
        [date],
        |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
    )?)
}

pub fn prepare(
    store: &mut Store,
    occurrence: &str,
    before_ms: i64,
    batch_size: usize,
    max_batches: usize,
    max_calls: usize,
    lease_ms: i64,
) -> Result<Value> {
    ensure!(
        chrono::NaiveDate::parse_from_str(occurrence, "%Y-%m-%d")
            .is_ok_and(|d| d.to_string() == occurrence),
        "invalid weekly occurrence"
    );
    let now = now_ms();
    ensure!(
        (1..=now).contains(&before_ms) && (1000..=3_600_000).contains(&lease_ms),
        "invalid weekly review window"
    );
    ensure!(
        (1..=32).contains(&batch_size)
            && (1..=64).contains(&max_batches)
            && (1..=128).contains(&max_calls),
        "invalid weekly review bounds"
    );
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM weekly_occurrences WHERE occurrence>?1)",
        [occurrence],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(json!({"status":"idle"}));
    }
    tx.execute(
        "INSERT OR IGNORE INTO weekly_occurrences VALUES(?1,?2,?3,?4,?5)",
        params![
            occurrence,
            before_ms,
            batch_size as i64,
            max_batches as i64,
            max_calls as i64
        ],
    )?;
    let limits=tx.query_row("SELECT batch_size,max_batches,max_calls,cutoff_ms FROM weekly_occurrences WHERE occurrence=?1",[occurrence],
        |r|Ok(Limits{size:r.get::<_,u32>(0)? as usize,batches:r.get::<_,u32>(1)? as usize,calls:r.get::<_,u32>(2)? as usize,cutoff:r.get(3)?}))?;
    tx.execute(
        "UPDATE weekly_attempts SET status='expired' WHERE status='leased' AND lease_until_ms<=?1",
        [now],
    )?;
    let result = claim(&tx, occurrence, limits, lease_ms, now)?;
    if result["status"] == "prepared"
        && !crate::learning::budget::claim(
            &tx,
            store.worker_budget,
            crate::learning::budget::Kind::Review,
        )?
    {
        return Ok(crate::learning::budget::exhausted());
    }
    tx.commit()?;
    Ok(result)
}

fn claim(
    tx: &Transaction<'_>,
    date: &str,
    limits: Limits,
    lease_ms: i64,
    now: i64,
) -> Result<Value> {
    let (used_batches, used_calls) = allocated(tx, date)?;
    if used_calls >= limits.calls {
        return Ok(json!({"status":"budget"}));
    }
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM weekly_attempts WHERE status='leased')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(json!({"status":"busy"}));
    }
    // A review may span weeks, e.g. if the proposal consumed the final model
    // slot. Resuming it spends a slot in the new week and preserves its hash.
    let pending = tx
        .query_row(
            "SELECT b.id FROM weekly_batches b WHERE b.state IN ('propose','review')
        AND (?2 OR EXISTS(SELECT 1 FROM weekly_slots s WHERE s.batch_id=b.id AND s.occurrence=?1))
        ORDER BY (b.state='review') DESC,b.id LIMIT 1",
            params![date, used_batches < limits.batches],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    let (batch, snap) = if let Some(id) = pending {
        let batch = load_batch(tx, id)?;
        let Some(snap) = current(tx, &batch)? else {
            finish(tx, id, "stale", 0)?;
            return Ok(json!({"status":"busy"}));
        };
        (batch, snap)
    } else {
        if used_batches >= limits.batches {
            return Ok(json!({"status":"budget"}));
        }
        let Some(pair) = new_batch(tx, date, limits, used_batches)? else {
            return Ok(json!({"status":"idle"}));
        };
        pair
    };
    let (attempt,fallback):(i64,bool)=tx.query_row("SELECT count(*)+1,coalesce((SELECT outcome='retry_fallback' FROM weekly_attempts
       WHERE batch_id=?1 AND phase=?2 ORDER BY rowid DESC LIMIT 1),0) FROM weekly_attempts WHERE batch_id=?1 AND phase=?2",
       params![batch.id,batch.state],|r|Ok((r.get(0)?,r.get(1)?)))?;
    if attempt > 2 {
        finish(tx, batch.id, "failed", 0)?;
        return Ok(json!({"status":"busy"}));
    }
    let fresh_slot = tx.execute(
        "INSERT OR IGNORE INTO weekly_slots VALUES(?1,?2)",
        params![date, batch.id],
    )?;
    if pending.is_some() && fresh_slot == 1 {
        for &id in &batch.docs {
            selection::visit(tx, id, date, limits.cutoff)?;
        }
    }
    let token = random_nonce(tx)?;
    tx.execute(
        "INSERT INTO weekly_attempts(token,batch_id,occurrence,phase,status,lease_until_ms)
        VALUES(?1,?2,?3,?4,'leased',?5)",
        params![token, batch.id, date, batch.state, now + lease_ms],
    )?;
    let mut out = json!({"status":"prepared","phase":batch.state,"job_id":batch.id,"lease_token":token,
        "snapshot":snap,"attempt":attempt,"use_fallback":fallback});
    if let Some(raw) = batch.proposal {
        let proposal: Value = serde_json::from_str(&raw)?;
        ensure!(
            Some(digest(&(&batch.hash, &proposal))?) == batch.proposal_hash,
            "weekly proposal fingerprint mismatch"
        );
        out["proposal"] = proposal;
        out["proposal_hash"] = json!(batch.proposal_hash);
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    reason: String,
    changes: Vec<Value>,
}

fn checked(raw: &Value) -> Result<Proposal> {
    ensure!(
        serde_json::to_vec(raw)?.len() <= MAX_PROPOSAL_BYTES,
        "weekly proposal too large"
    );
    let value: Proposal = serde_json::from_value(raw.clone()).context("invalid weekly proposal")?;
    ensure!(
        value.changes.len() <= 8
            && matches!(
                value.reason.as_str(),
                "duplicate_categories"
                    | "distinct_subjects"
                    | "clearer_navigation"
                    | "unsupported_interpretation"
                    | "clarified_scope"
                    | "unchanged"
                    | "mixed_reorganisation"
            ),
        "invalid weekly proposal"
    );
    ensure!(
        value.changes.is_empty() == (value.reason == "unchanged"),
        "weekly reason does not match proposed work"
    );
    Ok(value)
}

fn apply_changes(
    tx: &Transaction<'_>,
    batch_id: i64,
    snap: &Snapshot,
    proposal: &Proposal,
) -> Result<usize> {
    let (category_mark, topic_mark): (i64, i64) = tx.query_row(
        "SELECT (SELECT coalesce(max(rowid),0) FROM weekly_category_revisions),
                (SELECT coalesce(max(rowid),0) FROM topic_revisions)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut changed = 0;
    for op in &proposal.changes {
        let applied = if op.get("op").and_then(Value::as_str) == Some("refine_topic") {
            topics::apply(
                tx,
                &snap.scope,
                &snap.records,
                &snap.topics,
                op,
                &proposal.reason,
            )?
        } else {
            categories::apply(
                tx,
                &snap.scope,
                &snap.records,
                &snap.categories,
                &snap.topics,
                op,
                &proposal.reason,
            )?
        };
        changed += usize::from(applied);
    }
    if changed > 0 {
        proof::verify_changes(tx, category_mark, topic_mark)?;
        // The preview savepoint rolls these mappings back along with the edits.
        // On acceptance they commit together with the independent verdict.
        let category_count = tx.execute(
            "UPDATE weekly_category_revisions SET review_batch_id=?1 WHERE rowid>?2",
            params![batch_id, category_mark],
        )?;
        let topic_count = tx.execute(
            "UPDATE weekly_topic_revisions SET review_batch_id=?1 WHERE revision_id IN
            (SELECT revision_id FROM topic_revisions WHERE rowid>?2)",
            params![batch_id, topic_mark],
        )?;
        tx.execute(
            "UPDATE weekly_batches SET audit_effect_count=?2 WHERE id=?1",
            params![batch_id, (category_count + topic_count) as i64],
        )?;
    }
    Ok(changed)
}

fn submit_proposal(
    tx: &Transaction<'_>,
    batch: &Batch,
    snap: &Snapshot,
    raw: &Value,
) -> Result<&'static str> {
    let proposal = checked(raw)?;
    // Validate the whole set with the same domain operations as acceptance.
    // Roll back every effect, including indexes, mappings and derived receipts.
    tx.execute_batch("SAVEPOINT validate_weekly_changes")?;
    let preview = apply_changes(tx, batch.id, snap, &proposal);
    tx.execute_batch("ROLLBACK TO validate_weekly_changes; RELEASE validate_weekly_changes")?;
    let hash = digest(&(&batch.hash, raw))?;
    if preview? == 0 {
        finish(tx, batch.id, "unchanged", 0)?;
        tx.execute(
            "UPDATE weekly_batches SET proposal_hash=?1 WHERE id=?2",
            params![hash, batch.id],
        )?;
        return Ok("unchanged");
    }
    tx.execute(
        "UPDATE weekly_batches SET state='review',proposal_json=?2,proposal_hash=?3 WHERE id=?1",
        params![batch.id, serde_json::to_string(raw)?, hash],
    )?;
    Ok("review")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    decision: String,
    proposal_hash: String,
}

fn accept_review(
    tx: &Transaction<'_>,
    batch: &Batch,
    snap: &Snapshot,
    raw: &Value,
) -> Result<&'static str> {
    let verdict: Verdict = serde_json::from_value(raw.clone()).context("invalid weekly verdict")?;
    let proposal: Value = serde_json::from_str(
        batch
            .proposal
            .as_deref()
            .context("missing weekly proposal")?,
    )?;
    ensure!(
        batch.proposal_hash.as_deref() == Some(&verdict.proposal_hash)
            && digest(&(&batch.hash, &proposal))? == verdict.proposal_hash,
        "weekly proposal changed"
    );
    let (status, count) = match verdict.decision.as_str() {
        "reject" => ("rejected", 0),
        "accept" => {
            let count = apply_changes(tx, batch.id, snap, &checked(&proposal)?)?;
            (if count == 0 { "unchanged" } else { "applied" }, count)
        }
        _ => anyhow::bail!("invalid weekly verdict"),
    };
    finish(tx, batch.id, status, count)?;
    Ok(status)
}

fn receipt(store: &mut Store, id: i64, token: &str, command: &str, input: Value) -> Result<Value> {
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (phase,status,until,previous):(String,String,i64,Option<String>)=tx.query_row(
        "SELECT phase,status,lease_until_ms,input_hash FROM weekly_attempts WHERE token=?1 AND batch_id=?2",params![token,id],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?.context("unknown weekly lease")?;
    let input_hash = digest(&(command, &input))?;
    if let Some(previous) = previous {
        ensure!(previous == input_hash, "weekly attempt payload changed");
        return Ok(json!({"status":"replayed"}));
    }
    let batch = load_batch(&tx, id)?;
    if status != "leased" || until <= now_ms() || phase != batch.state {
        return Ok(json!({"status":"stale"}));
    }
    ensure!(
        command == phase || command == "fail",
        "wrong weekly lease phase"
    );
    let outcome = if command == "fail" {
        "retry"
    } else if let Some(snap) = current(&tx, &batch)? {
        if command == "propose" {
            submit_proposal(&tx, &batch, &snap, &input)?
        } else {
            accept_review(&tx, &batch, &snap, &input)?
        }
    } else {
        finish(&tx, id, "stale", 0)?;
        "stale"
    };
    tx.execute(
        "UPDATE weekly_attempts SET status=?2,input_hash=?3,outcome=?4 WHERE token=?1",
        params![
            token,
            if command == "fail" {
                "failed"
            } else {
                "processed"
            },
            input_hash,
            if command == "fail" && input == true {
                "retry_fallback"
            } else {
                outcome
            }
        ],
    )?;
    tx.commit()?;
    Ok(json!({"status":outcome}))
}

pub fn propose(store: &mut Store, id: i64, token: &str, input: Value) -> Result<Value> {
    receipt(store, id, token, "propose", input)
}
pub fn review(store: &mut Store, id: i64, token: &str, input: Value) -> Result<Value> {
    receipt(store, id, token, "review", input)
}
pub fn fail(store: &mut Store, id: i64, token: &str, retry_fallback: bool) -> Result<Value> {
    receipt(store, id, token, "fail", json!(retry_fallback))
}

pub fn status(store: &Store) -> Result<Value> {
    let tx = store.connection.unchecked_transaction()?;
    let latest: Option<String> =
        tx.query_row("SELECT max(occurrence) FROM weekly_occurrences", [], |r| {
            r.get(0)
        })?;
    let pending:i64=tx.query_row("SELECT count(*) FROM weekly_seen w WHERE w.dirty=1 AND EXISTS(SELECT 1 FROM relationship_candidates c WHERE c.document_id=w.document_id)",[],|r|r.get(0))?;
    let (queued, awaiting, failed, stale, changed): (i64, i64, i64, i64, i64) = tx.query_row(
        "SELECT count(*) FILTER(WHERE state='propose'),count(*) FILTER(WHERE state='review'),
         count(*) FILTER(WHERE state='failed'),count(*) FILTER(WHERE state='stale'),
         coalesce(sum(changed_count),0) FROM weekly_batches",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let deferred_topics: i64 = tx.query_row(
        "SELECT count(*) FROM weekly_topic_sizes s JOIN topic_valid_documents v
         ON v.document_id=s.document_id WHERE s.offered=0",
        [],
        |r| r.get(0),
    )?;
    let deferred_categories = categories::count_size_deferred(&tx)?;
    let occurrences = if let Some(date) = latest {
        let (b, c) = allocated(&tx, &date)?;
        let (max_b, max_c): (i64, i64) = tx.query_row(
            "SELECT max_batches,max_calls FROM weekly_occurrences WHERE occurrence=?1",
            [&date],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        json!({"occurrence":date,"batches":b,"calls":c,"max_batches":max_b,"max_calls":max_c})
    } else {
        Value::Null
    };
    Ok(
        json!({"dirty_records":pending,"pending_batches":queued,"awaiting_review":awaiting,"accepted_changes":changed,
               "failed_batches":failed,"stale_batches":stale,"deferred_topics":deferred_topics,
               "deferred_categories":deferred_categories,"last_week":occurrences}),
    )
}
