//! Durable, evidence-bound model judgements. Only a local worker receives the
//! original evidence. Stored proposals use offsets so deletion cannot leave a
//! copy of an original behind.
use super::{Endpoint, Judgement, anchored, endpoint, record_link};
use crate::Store;
use crate::chunking::sha256_hex;
use crate::store::{now_ms, random_nonce};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
mod audit;
mod discovery;
#[cfg(test)]
fn discover(tx: &Transaction<'_>, now: i64) -> Result<()> {
    discovery::discover(tx, now, false)
}
pub(crate) use discovery::hints_for_query;

fn digest(value: &impl Serialize) -> Result<String> {
    Ok(sha256_hex(&serde_json::to_string(value)?))
}

pub(crate) fn pair_hash(left_revision: &str, right_revision: &str) -> Result<String> {
    digest(&(left_revision, right_revision))
}

/// Personal tools can follow one supported edge after a separate approval.
/// Projecting an edge validates both original quotes. The caller must still
/// check whether the reader can open the returned heads in this snapshot.
pub(crate) fn reviewed_peers(tx: &Transaction<'_>, id: i64) -> Result<Vec<i64>> {
    let Some(anchor) = endpoint(tx, id)? else {
        return Ok(Vec::new());
    };
    let mut approved = tx.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM relationship_jobs j
         JOIN relationship_receipts r ON r.job_id=j.id
         WHERE j.left_id=?1 AND j.right_id=?2 AND j.snapshot_hash=?3
           AND j.state='linked' AND r.command='review' AND r.outcome='linked')",
    )?;
    let mut ids = Vec::new();
    for (peer, link) in super::current_neighbours(tx, &anchor, 2)? {
        if link.disposition != "supported" {
            continue;
        }
        let (a, b) = if id < peer.doc_id {
            (&anchor, &peer)
        } else {
            (&peer, &anchor)
        };
        let hash = pair_hash(&a.revision, &b.revision)?;
        if approved.query_row(params![a.doc_id, b.doc_id, hash], |r| r.get::<_, bool>(0))? {
            ids.push(peer.doc_id);
        }
    }
    Ok(ids)
}

struct Pair {
    left: Endpoint,
    right: Endpoint,
    hash: String,
}

impl Pair {
    fn load(tx: &Transaction<'_>, left: i64, right: i64) -> Result<Option<Self>> {
        let (Some(left), Some(right)) = (endpoint(tx, left)?, endpoint(tx, right)?) else {
            return Ok(None);
        };
        if !left.compatible(&right) {
            return Ok(None);
        }
        let hash = pair_hash(&left.revision, &right.revision)?;
        Ok(Some(Self { left, right, hash }))
    }

    fn derived(&self) -> bool {
        [&self.left, &self.right]
            .iter()
            .any(|e| matches!(e.kind.as_str(), "source_claim" | "topic_summary"))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Link {
    kind: String,
    direction: String,
    basis: String,
    left_reference: String,
    left_quote: String,
    right_reference: String,
    right_quote: String,
}

#[derive(Deserialize, Serialize)]
struct Span {
    original: usize,
    start: usize,
    end: usize,
}

impl Span {
    fn locate(endpoint: &Endpoint, reference: &str, quote: &str) -> Result<Self> {
        let (_, start, end) = anchored(endpoint, reference, quote)?;
        let index = endpoint
            .originals
            .iter()
            .position(|o| o.reference == reference)
            .context("relationship evidence reference unavailable")?;
        Ok(Self {
            original: index,
            start,
            end,
        })
    }
    fn read(&self, endpoint: &Endpoint) -> Result<(String, String)> {
        let original = endpoint
            .originals
            .get(self.original)
            .context("relationship evidence unavailable")?;
        Ok((
            original.reference.clone(),
            original
                .quote
                .get(self.start..self.end)
                .context("relationship evidence span unavailable")?
                .to_string(),
        ))
    }
}

#[derive(Deserialize, Serialize)]
struct SavedLink {
    reason: String,
    kind: String,
    direction: String,
    basis: String,
    left: Span,
    right: Span,
}

impl SavedLink {
    fn capture(link: Link, reason: String, pair: &Pair) -> Result<Self> {
        ensure!(
            matches!(
                link.kind.as_str(),
                "supports" | "related" | "qualifies" | "contradicts"
            ) && matches!(link.direction.as_str(), "left_to_right" | "right_to_left")
                && matches!(link.basis.as_str(), "explicit" | "inferred"),
            "invalid relationship judgement"
        );
        ensure!(
            matches!(
                reason.as_str(),
                "evidence_supports" | "qualified" | "conflicting" | "complex"
            ),
            "link reason must justify the proposed relationship"
        );
        let left = Span::locate(&pair.left, &link.left_reference, &link.left_quote)?;
        let right = Span::locate(&pair.right, &link.right_reference, &link.right_quote)?;
        ensure!(
            link.kind != "supports"
                || pair.left.originals[left.original].origin
                    != pair.right.originals[right.original].origin,
            "repeated original cannot corroborate itself"
        );
        Ok(Self {
            left,
            right,
            reason,
            kind: link.kind,
            direction: link.direction,
            basis: link.basis,
        })
    }
    fn materialise(&self, pair: &Pair) -> Result<Link> {
        let (left_reference, left_quote) = self.left.read(&pair.left)?;
        let (right_reference, right_quote) = self.right.read(&pair.right)?;
        Ok(Link {
            kind: self.kind.clone(),
            direction: self.direction.clone(),
            basis: self.basis.clone(),
            left_reference,
            left_quote,
            right_reference,
            right_quote,
        })
    }
    fn proposal(&self, pair: &Pair) -> Result<Value> {
        let mut output = serde_json::to_value(self.materialise(pair)?)?;
        output["decision"] = json!("link");
        output["reason"] = json!(self.reason);
        Ok(output)
    }
    fn apply(&self, tx: &Transaction<'_>, pair: &Pair) -> Result<()> {
        let link = self.materialise(pair)?;
        let (left, right, left_reference, left_quote, right_reference, right_quote) =
            if link.direction == "left_to_right" {
                (
                    &pair.left,
                    &pair.right,
                    link.left_reference,
                    link.left_quote,
                    link.right_reference,
                    link.right_quote,
                )
            } else {
                (
                    &pair.right,
                    &pair.left,
                    link.right_reference,
                    link.right_quote,
                    link.left_reference,
                    link.left_quote,
                )
            };
        let disposition = if link.kind == "contradicts" {
            "unresolved"
        } else {
            "supported"
        };
        record_link(
            tx,
            left,
            right,
            &Judgement {
                kind: link.kind,
                basis: link.basis,
                disposition: disposition.into(),
                left_reference,
                left_quote,
                right_reference,
                right_quote,
            },
        )
    }
}

fn valid_reason(reason: &str) -> Result<()> {
    ensure!(
        matches!(
            reason,
            "evidence_supports"
                | "insufficient_evidence"
                | "spurious_similarity"
                | "attribution"
                | "same_origin"
                | "qualified"
                | "conflicting"
                | "complex"
        ),
        "invalid relationship reason"
    );
    Ok(())
}

fn idle() -> Value {
    json!({"status":"idle"})
}

// Most queued jobs are ready. Starting with the availability index makes
// SQLite sort the entire backlog for one lease. Walk the chosen order instead,
// skipping the few leased or delayed pairs on the way to the first ready job.
fn l1_candidate_sql(oldest: bool) -> String {
    let (index, order) = if oldest {
        ("graph_oldest", "ready_since_ms,id")
    } else {
        ("graph_priority", "priority DESC,ready_since_ms,id")
    };
    format!(
        "SELECT id,left_id,right_id,snapshot_hash,state,proposal_json,proposal_hash
         FROM relationship_jobs INDEXED BY {index}
         WHERE state='l1' AND available_at_ms<=?1 ORDER BY {order} LIMIT 1"
    )
}

pub fn prepare(
    store: &mut Store,
    stage: &str,
    limit: usize,
    occurrence: Option<&str>,
    lease_ms: i64,
    before_ms: Option<i64>,
    l2_only: bool,
) -> Result<Value> {
    ensure!(
        matches!(stage, "l1" | "l2")
            && (1..=128).contains(&limit)
            && (1000..=7_320_000).contains(&lease_ms),
        "invalid relationship work limits"
    );
    let night = if stage == "l2" {
        let date = occurrence.context("nightly review needs a local occurrence")?;
        ensure!(
            NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok_and(|d| d.to_string() == date),
            "invalid nightly occurrence"
        );
        ensure!(
            before_ms.is_none_or(|ms| ms > 0 && ms <= now_ms()),
            "invalid nightly cutoff"
        );
        Some(date)
    } else {
        ensure!(
            occurrence.is_none() && before_ms.is_none() && !l2_only,
            "L1 does not take a nightly window"
        );
        None
    };
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = now_ms();
    if let Some(date) = night {
        tx.execute(
            "INSERT OR IGNORE INTO relationship_nights(occurrence,pair_limit) VALUES(?1,?2)",
            params![date, limit as i64],
        )?;
    }
    // Bound revalidation as well as discovery. If many withdrawn records are
    // waiting, subsequent polls continue past the tombstoned jobs.
    if night.is_none() || l2_only {
        discovery::discover(&tx, now, store.worker_budget.is_some())?;
    }
    let mut discovered = night.is_none() || l2_only;
    for _ in 0..10 {
        let candidate = if let Some(date) = night {
            next_nightly(&tx, date, before_ms.unwrap_or(now), now, l2_only)?
        } else {
            // Reserve every fourth claim for the oldest ready pair.
            let oldest: bool = tx.query_row(
                "SELECT l1_claims%4=3 FROM relationship_discovery",
                [],
                |r| r.get(0),
            )?;
            tx.prepare_cached(&l1_candidate_sql(oldest))?
                .query_row([now], job_row)
                .optional()?
        };
        let Some(job) = candidate else {
            if !discovered {
                discovery::discover(&tx, now, store.worker_budget.is_some())?;
                discovered = true;
                continue;
            }
            break;
        };
        // Count claims, including crashed workers. After three unsuccessful
        // immediate calls, stronger nightly review can take the same pair.
        if night.is_none()
            && tx.execute(
                "UPDATE relationship_jobs SET state='l2',ready_since_ms=?2,
            available_at_ms=0,lease_token=NULL WHERE id=?1 AND l1_attempts>=3",
                params![job.id, now],
            )? == 1
        {
            continue;
        }
        let Some(pair) = Pair::load(&tx, job.left, job.right)?.filter(|p| p.hash == job.hash)
        else {
            audit::nominate_successors(&tx, &job, now)?;
            stale(&tx, job.id)?;
            continue;
        };
        let token = random_nonce(&tx)?;
        let phase = if job.state == "review" {
            "review"
        } else {
            "propose"
        };
        let mut packet = json!({"status":"prepared","phase":phase,"job_id":job.id,"lease_token":token,"left":pair.left,"right":pair.right});
        if phase == "review" {
            let Some((_, proposal)) = job.verified_proposal(&pair) else {
                // Reject only this stored snapshot. A damaged proposal must
                // neither consume a model slot nor block a healthy neighbour.
                stale(&tx, job.id)?;
                continue;
            };
            packet["proposal"] = proposal;
            packet["proposal_hash"] = json!(job.proposal_hash);
        }
        use crate::learning::budget::{self, Kind};
        let kind = if night.is_some() {
            Kind::Review
        } else {
            Kind::Links
        };
        if !budget::claim(&tx, store.worker_budget, kind)? {
            // Keep indexing and retiring invalid work after today's quota is
            // spent. Neither the lease nor its attempt counter has changed.
            tx.commit()?;
            return Ok(budget::exhausted());
        }
        tx.execute(
            "UPDATE relationship_jobs SET lease_token=?2,lease_night=?3,available_at_ms=?4,
            l1_attempts=l1_attempts+(?3 IS NULL),last_night=coalesce(?3,last_night),
            state=CASE WHEN state='l1' AND ?3 IS NOT NULL THEN 'l2' ELSE state END WHERE id=?1",
            params![job.id, token, night, now + lease_ms],
        )?;
        if let Some(date) = night {
            tx.execute("INSERT INTO relationship_night_jobs(occurrence,job_id,proposer_calls,reviewer_calls)
                VALUES(?1,?2,?3,?4) ON CONFLICT(occurrence,job_id) DO UPDATE SET
                proposer_calls=proposer_calls+excluded.proposer_calls,reviewer_calls=reviewer_calls+excluded.reviewer_calls",
                params![date,job.id,phase=="propose",phase=="review"])?;
        }
        if night.is_none() {
            tx.execute(
                "UPDATE relationship_discovery SET l1_claims=l1_claims+1",
                [],
            )?;
        }
        tx.commit()?;
        return Ok(packet);
    }
    tx.commit()?;
    Ok(idle())
}

fn next_nightly(
    tx: &Transaction<'_>,
    date: &str,
    cutoff: i64,
    now: i64,
    l2_only: bool,
) -> Result<Option<Job>> {
    // Revisiting this night inspects only its at-most-128 admitted pairs.
    // Prefer finishing a review before spending a slot on another proposal.
    let ongoing=tx.query_row(
        "SELECT j.id,j.left_id,j.right_id,j.snapshot_hash,j.state,j.proposal_json,j.proposal_hash
         FROM relationship_night_jobs n JOIN relationship_jobs j ON j.id=n.job_id
         WHERE n.occurrence=?1 AND j.last_night=?1 AND j.available_at_ms<=?2
           AND (j.after_night IS NULL OR j.after_night<?1)
           AND ((j.state='review' AND n.reviewer_calls<2) OR (j.state='l2' AND n.proposer_calls<2))
         ORDER BY (j.state='review') DESC,j.id LIMIT 1",params![date,now],job_row).optional()?;
    if ongoing.is_some() {
        return Ok(ongoing);
    }
    let (used, limit): (u32, u32) = tx.query_row(
        "SELECT (SELECT count(*) FROM relationship_night_jobs WHERE occurrence=?1),
        pair_limit FROM relationship_nights WHERE occurrence=?1",
        [date],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if used >= limit {
        return Ok(None);
    }
    // The admission index orders NULL first, then the oldest prior night. A
    // repeatedly deferred or interrupted pair can never consume every turn.
    // Reserve the first slot in each group of four for the oldest eligible
    // job. Rank the others by evidence signals within the same prior night.
    let (chronological, ranked, states) = if l2_only {
        (
            "relationship_jobs_all_order",
            "graph_all_priority",
            "'l1','l2','review'",
        )
    } else {
        (
            "relationship_jobs_nightly_order",
            "graph_night_priority",
            "'l2','review'",
        )
    };
    let (index, order) = if used.is_multiple_of(4) {
        (chronological, "last_night,ready_since_ms,id")
    } else {
        (ranked, "last_night,priority DESC,ready_since_ms,id")
    };
    let sql = format!(
        "SELECT id,left_id,right_id,snapshot_hash,state,proposal_json,proposal_hash
        FROM relationship_jobs INDEXED BY {index} WHERE state IN ({states}) AND available_at_ms<=?2
        AND ready_since_ms<=?3 AND (last_night IS NULL OR last_night<?1)
        ORDER BY {order} LIMIT 1"
    );
    Ok(tx
        .query_row(&sql, params![date, now, cutoff], job_row)
        .optional()?)
}

struct Job {
    id: i64,
    left: i64,
    right: i64,
    hash: String,
    state: String,
    proposal: Option<String>,
    proposal_hash: Option<String>,
}

impl Job {
    // All inputs are already in memory. SQL failures must still propagate.
    fn verified_proposal(&self, pair: &Pair) -> Option<(SavedLink, Value)> {
        let saved: SavedLink = serde_json::from_str(self.proposal.as_deref()?).ok()?;
        let verified =
            SavedLink::capture(saved.materialise(pair).ok()?, saved.reason, pair).ok()?;
        let proposal = verified.proposal(pair).ok()?;
        let hash = digest(&(&pair.hash, &proposal)).ok()?;
        (self.proposal_hash.as_ref() == Some(&hash)).then_some((verified, proposal))
    }
}

fn job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: row.get(0)?,
        left: row.get(1)?,
        right: row.get(2)?,
        hash: row.get(3)?,
        state: row.get(4)?,
        // Invalid storage classes and non-UTF8 are damaged proposals too.
        // Let verification retire them instead of wedging the queue.
        proposal: row.get_ref(5)?.as_str().ok().map(str::to_owned),
        proposal_hash: row.get_ref(6)?.as_str().ok().map(str::to_owned),
    })
}

fn stale(tx: &Transaction<'_>, id: i64) -> Result<()> {
    tx.execute(
        "UPDATE relationship_jobs SET state='stale',lease_token=NULL,lease_night=NULL WHERE id=?1",
        [id],
    )?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    proposal_hash: String,
    decision: String,
    reason: String,
}

enum Action {
    Stale,
    Retry,
    Defer,
    Escalate,
    Review,
    Link,
    Dismiss,
}

fn receive_proposal(
    tx: &Transaction<'_>,
    job: &Job,
    pair: &Pair,
    mut input: Value,
    require_review: bool,
) -> Result<(Action, String)> {
    let fields = input
        .as_object_mut()
        .context("invalid relationship proposal")?;
    let decision = fields
        .remove("decision")
        .context("missing relationship decision")?;
    let reason: String = serde_json::from_value(
        fields
            .remove("reason")
            .context("missing relationship reason")?,
    )?;
    valid_reason(&reason)?;
    if decision != "link" {
        ensure!(fields.is_empty(), "unexpected relationship proposal fields");
        let action = match decision.as_str() {
            Some("none") => Action::Dismiss,
            Some("defer") if job.state == "l1" => Action::Escalate,
            Some("defer") => Action::Defer,
            _ => anyhow::bail!("invalid relationship decision"),
        };
        return Ok((action, reason));
    }
    let saved = SavedLink::capture(serde_json::from_value(input)?, reason.clone(), pair)?;
    let fingerprint = digest(&(&pair.hash, saved.proposal(pair)?))?;
    tx.execute(
        "UPDATE relationship_jobs SET proposal_json=?2,proposal_hash=?3 WHERE id=?1",
        params![job.id, serde_json::to_string(&saved)?, fingerprint],
    )?;
    if !require_review
        && job.state == "l1"
        && !pair.derived()
        && saved.basis == "explicit"
        && matches!(saved.kind.as_str(), "related" | "supports")
        && reason == "evidence_supports"
    {
        saved.apply(tx, pair)?;
        Ok((Action::Link, reason))
    } else {
        Ok((Action::Review, reason))
    }
}

fn review_proposal(
    tx: &Transaction<'_>,
    job: &Job,
    pair: &Pair,
    verdict: Verdict,
) -> Result<(Action, String)> {
    valid_reason(&verdict.reason)?;
    let Some((saved, _)) = job.verified_proposal(pair) else {
        return Ok((Action::Stale, verdict.reason));
    };
    ensure!(
        job.proposal_hash.as_deref() == Some(verdict.proposal_hash.as_str()),
        "review does not match the exact proposal and evidence"
    );
    let action = match verdict.decision.as_str() {
        "accept" => {
            ensure!(
                matches!(
                    verdict.reason.as_str(),
                    "evidence_supports" | "qualified" | "conflicting"
                ),
                "review reason must justify acceptance"
            );
            saved.apply(tx, pair)?;
            Action::Link
        }
        "reject" => Action::Dismiss,
        "defer" => Action::Defer,
        _ => anyhow::bail!("invalid relationship review verdict"),
    };
    Ok((action, verdict.reason))
}

pub fn propose(store: &mut Store, job_id: i64, lease_token: &str, input: Value) -> Result<Value> {
    submit(store, job_id, lease_token, "propose", input, false)
}

/// Use the same saved proposal and independent reviewer as complex links.
/// A replay after a configuration change must keep its first durable outcome.
pub fn propose_for_review(
    store: &mut Store,
    job_id: i64,
    lease_token: &str,
    input: Value,
) -> Result<Value> {
    submit(store, job_id, lease_token, "propose", input, true)
}

pub fn adjudicate(
    store: &mut Store,
    job_id: i64,
    lease_token: &str,
    input: Value,
) -> Result<Value> {
    submit(store, job_id, lease_token, "review", input, false)
}
pub fn fail(store: &mut Store, job_id: i64, lease_token: &str) -> Result<Value> {
    submit(store, job_id, lease_token, "fail", Value::Null, false)
}

fn submit(
    store: &mut Store,
    id: i64,
    token: &str,
    command: &str,
    input: Value,
    require_review: bool,
) -> Result<Value> {
    let hash = digest(&input)?;
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = now_ms();
    let replay: Option<(String,String)> = tx.query_row(
        "SELECT command,input_hash FROM relationship_receipts WHERE job_id=?1 AND lease_token=?2",
        params![id,token],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    if let Some((previous, previous_hash)) = replay {
        ensure!(
            previous == command && previous_hash == hash,
            "relationship lease already committed a different result"
        );
        return Ok(json!({"status":"replayed"}));
    }
    let job = tx
        .query_row(
            "SELECT id,left_id,right_id,snapshot_hash,state,proposal_json,proposal_hash
        FROM relationship_jobs WHERE id=?1 AND lease_token=?2 AND available_at_ms>?3",
            params![id, token, now],
            job_row,
        )
        .optional()?;
    let Some(job) = job else {
        return Ok(json!({"status":"stale"}));
    };
    ensure!(
        command == "fail" || (command == "review") == (job.state == "review"),
        "wrong relationship work phase"
    );
    let pair = Pair::load(&tx, job.left, job.right)?.filter(|p| p.hash == job.hash);
    let (action, reason) = match (pair, command) {
        (None, _) => {
            audit::nominate_successors(&tx, &job, now)?;
            (Action::Stale, None)
        }
        (Some(_), "fail") => (Action::Retry, None),
        (Some(pair), "propose") => {
            let (action, reason) = receive_proposal(&tx, &job, &pair, input, require_review)?;
            (action, Some(reason))
        }
        (Some(pair), "review") => {
            let (action, reason) =
                review_proposal(&tx, &job, &pair, serde_json::from_value(input)?)?;
            (action, Some(reason))
        }
        _ => unreachable!(),
    };
    // Retry keeps the same phase. A reviewer's explicit deferral waits for a
    // different local night, while transport errors use a short retry delay.
    let (state, outcome) = match action {
        Action::Stale => ("stale", "stale"),
        Action::Retry | Action::Defer => (job.state.as_str(), "retry"),
        Action::Escalate => ("l2", "queued"),
        Action::Review => ("review", "queued"),
        Action::Link => ("linked", "linked"),
        Action::Dismiss => ("dismissed", "dismissed"),
    };
    let next_night = matches!(action, Action::Defer);
    let wait = if matches!(action, Action::Retry) {
        now + 60_000
    } else {
        0
    };
    tx.execute("UPDATE relationship_jobs SET state=?2,available_at_ms=?3,
        ready_since_ms=CASE WHEN state='l1' AND ?2 IN ('l2','review') THEN ?4 ELSE ready_since_ms END,
        after_night=CASE WHEN ?5 THEN lease_night ELSE after_night END,lease_token=NULL,lease_night=NULL WHERE id=?1",
        params![id,state,wait,now,next_night])?;
    tx.execute("INSERT INTO relationship_receipts(job_id,lease_token,command,input_hash,outcome,reason,at_ms)
        VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,token,command,hash,outcome,reason,now])?;
    tx.commit()?;
    Ok(json!({"status":outcome}))
}

#[cfg(test)]
mod tests;
