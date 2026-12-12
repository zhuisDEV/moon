//! Independent, bounded nightly review of explicitly enrolled library proposals.
use crate::{Store, chunking::sha256_hex, store::now_ms};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

const PACKET_BYTES: usize = 65_536;
const NIGHTLY_LIMIT: i64 = 4;

// A topic's recorded source dependencies include those inherited from every
// parent. Check and supply the entire original set; a generated summary cannot
// stand in for a withdrawn, generated or oversized premise.
fn packet(conn: &Connection, job: &str, scope: &str) -> Result<Option<Value>> {
    let source = job.starts_with("slj_");
    let header = if source {
        crate::source_learning::review_header(conn, scope, job)?
    } else {
        crate::topics::review_header(conn, scope, job)?
    };
    let Some(header) = header else {
        return Ok(None);
    };
    let ReviewEvidence::Complete(originals) = review_originals(
        conn,
        job,
        scope,
        source,
        PACKET_BYTES.saturating_sub(serde_json::to_vec(&header)?.len()),
    )?
    else {
        return Ok(None);
    };
    let exact = json!({"job_id":job,"kind":if source {"source"} else {"topic"},"review":header,"originals":originals});
    Ok(
        (!originals.is_empty() && serde_json::to_vec(&exact)?.len() <= PACKET_BYTES)
            .then_some(exact),
    )
}

pub(crate) enum ReviewEvidence<T> {
    Complete(T),
    TooLarge,
    Unavailable,
}

/// Returns the complete original set or its omission reason. Topic dependencies already
/// include sources inherited from parent topics.
pub(crate) fn review_originals(
    conn: &Connection,
    job: &str,
    scope: &str,
    source: bool,
    budget: usize,
) -> Result<ReviewEvidence<Vec<Value>>> {
    let revisions_sql = if source {
        "SELECT revision_id FROM source_learning_jobs WHERE job_id=?1"
    } else {
        // Weekly revisions can carry extra permission/erasure dependencies for
        // records a reviewer saw. Only originals selected by the topic and its
        // declared parents may be presented as evidence for its explanation.
        "WITH jobs(job_id) AS (
             SELECT ?1 UNION SELECT r.job_id FROM topic_dependencies p
             JOIN topic_revisions r ON r.revision_id=p.revision_id
             WHERE p.job_id=?1 AND p.kind='topic')
         SELECT DISTINCT d.revision_id FROM jobs
         JOIN topic_jobs j USING(job_id)
         JOIN json_each(j.snapshot_json,'$.inputs') i
         JOIN json_each(i.value,'$.citations') c
         JOIN topic_dependencies d ON d.job_id=?1 AND d.kind='source'
             AND d.revision_id=json_extract(c.value,'$.revision_id')
         WHERE json_extract(i.value,'$.kind')='claim'"
    };
    let mut query = conn.prepare(&format!(
        "SELECT r.revision_id,r.kind,r.author,r.title,r.origin,r.content,r.published_at_ms,r.captured_at_ms,r.redactions
         FROM source_revisions r JOIN sources s ON s.source_id=r.source_id
         WHERE s.scope=?2 AND r.revision_id IN ({revisions_sql}) ORDER BY r.revision_id"
    ))?;
    let mut rows = query.query(params![job, scope])?;
    let mut originals = Vec::new();
    let mut bytes = 0usize;
    let mut oversized = false;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(1)?;
        if kind == "generated_analysis" || row.get::<_, i64>(8)? > 0 {
            return Ok(ReviewEvidence::Unavailable);
        }
        if oversized {
            continue;
        }
        let content = row.get_ref(5)?.as_str()?;
        if bytes.saturating_add(content.len()) > budget {
            oversized = true;
            continue;
        }
        let original = json!({"revision":row.get::<_,String>(0)?,"kind":kind,"author":row.get::<_,Option<String>>(2)?,
            "title":row.get::<_,Option<String>>(3)?,"origin":row.get::<_,Option<String>>(4)?,"published_at_ms":row.get::<_,Option<i64>>(6)?,"captured_at_ms":row.get::<_,i64>(7)?,"text":content});
        bytes += serde_json::to_vec(&original)?.len();
        if bytes > budget {
            oversized = true;
            continue;
        }
        originals.push(original);
    }
    Ok(if oversized {
        ReviewEvidence::TooLarge
    } else if originals.is_empty() {
        ReviewEvidence::Unavailable
    } else {
        ReviewEvidence::Complete(originals)
    })
}

impl Store {
    pub fn knowledge_review_prepare(
        &mut self,
        occurrence: &str,
        before_ms: i64,
        lease_ms: i64,
    ) -> Result<Value> {
        ensure!(
            chrono::NaiveDate::parse_from_str(occurrence, "%Y-%m-%d").is_ok()
                && occurrence.len() == 10,
            "invalid nightly occurrence"
        );
        let now = now_ms();
        ensure!(
            (1..=now).contains(&before_ms) && (1000..=3_600_000).contains(&lease_ms),
            "invalid nightly review window"
        );
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM knowledge_review_attempts WHERE occurrence=?1",
            [occurrence],
            |row| row.get(0),
        )?;
        if count >= NIGHTLY_LIMIT {
            return Ok(json!({"status":"daily_limit"}));
        }
        let next:Option<(String,String)> = tx.query_row(
            "SELECT k.job_id,coalesce(s.scope,t.scope) FROM knowledge_review_jobs k
             LEFT JOIN source_learning_jobs sj ON sj.job_id=k.source_job LEFT JOIN sources s ON s.source_id=sj.source_id
             LEFT JOIN topic_jobs tj ON tj.job_id=k.topic_job LEFT JOIN topics t ON t.topic_id=tj.topic_id
             WHERE coalesce(sj.status,tj.status)='review' AND k.created_at_ms<=?1
             AND NOT EXISTS(SELECT 1 FROM knowledge_review_attempts a WHERE a.job_id=k.job_id
               AND (a.status<>'leased' OR a.occurrence=?2 OR a.lease_until_ms>?3))
             ORDER BY k.created_at_ms,k.job_id LIMIT 1",params![before_ms,occurrence,now], |r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let Some((job, scope)) = next else {
            return Ok(json!({"status":"idle"}));
        };
        let evidence = packet(&tx, &job, &scope)?;
        if evidence.is_some()
            && !crate::learning::budget::claim(
                &tx,
                self.worker_budget,
                crate::learning::budget::Kind::Review,
            )?
        {
            return Ok(crate::learning::budget::exhausted());
        }
        let token = format!("{:032x}", rand::random::<u128>());
        let fingerprint = sha256_hex(&serde_json::to_string(&evidence)?);
        tx.execute("INSERT INTO knowledge_review_attempts(job_id,occurrence,lease_token,lease_until_ms,packet_hash,status)
            VALUES(?1,?2,?3,?4,?5,?6)",params![job,occurrence,token,now+lease_ms,fingerprint,if evidence.is_some() {"leased"} else {"ineligible"}])?;
        tx.commit()?;
        Ok(match evidence {
            Some(data) => {
                json!({"status":"prepared","lease_token":token,"packet_hash":fingerprint,"evidence":data})
            }
            None => json!({"status":"ineligible"}),
        })
    }

    pub fn knowledge_review_decide(
        &mut self,
        token: &str,
        fingerprint: &str,
        decision: &str,
    ) -> Result<Value> {
        ensure!(
            matches!(decision, "hold" | "accept"),
            "invalid knowledge review decision"
        );
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (job,scope,status,until):(String,String,String,i64)=tx.query_row(
            "SELECT a.job_id,coalesce(s.scope,t.scope),a.status,a.lease_until_ms FROM knowledge_review_attempts a
             JOIN knowledge_review_jobs k ON k.job_id=a.job_id
             LEFT JOIN source_learning_jobs sj ON sj.job_id=k.source_job LEFT JOIN sources s ON s.source_id=sj.source_id
             LEFT JOIN topic_jobs tj ON tj.job_id=k.topic_job LEFT JOIN topics t ON t.topic_id=tj.topic_id
             WHERE a.lease_token=?1 AND a.packet_hash=?2",params![token,fingerprint],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))
             .optional()?.context("unknown knowledge review attempt")?;
        let disposition = if decision == "hold" {
            "held"
        } else {
            "accepted"
        };
        if status == disposition {
            return Ok(json!({"status":disposition}));
        }
        ensure!(
            status == "leased" && until > now_ms(),
            "knowledge review lease is stale"
        );
        let exact =
            packet(&tx, &job, &scope)?.context("knowledge review inputs are unavailable")?;
        ensure!(
            sha256_hex(&serde_json::to_string(&exact)?) == fingerprint,
            "knowledge review inputs changed"
        );
        if decision == "accept" {
            let proposal_hash = exact["review"]["result_hash"]
                .as_str()
                .context("missing proposal fingerprint")?;
            if job.starts_with("slj_") {
                Self::source_learning_accept_in(&tx, &scope, &job, proposal_hash)?;
            } else {
                Self::topic_accept_in(&tx, &scope, &job, proposal_hash)?;
            }
        }
        tx.execute(
            "UPDATE knowledge_review_attempts SET status=?1 WHERE lease_token=?2",
            params![disposition, token],
        )?;
        tx.commit()?;
        Ok(json!({"status":disposition}))
    }
}
