//! Weekly review can revise a topic's interpretation while preserving its
//! original claims, attributed disagreements, questions and dependency closure.
use super::{
    Dependency, MAX_DEPENDENCIES, Snapshot, TopicProposalInput, TopicStatement, dependencies,
    load_job, nonce, proposal, saved_snapshot, text_bound,
};
use crate::{
    Store,
    chunking::sha256_hex,
    knowledge_review::{ReviewEvidence, review_originals},
    redaction::redact_text,
    relationships::Endpoint,
    store::now_ms,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MAX_TOPICS: usize = 4;
const TOPIC_BUDGET: usize = 48 * 1024;

struct Current {
    revision: String,
    job_id: String,
    topic_id: String,
    content: TopicProposalInput,
    statements: Value,
    snap: Snapshot,
}

fn current(tx: &Transaction<'_>, scope: &str, doc: i64) -> Result<Option<Current>> {
    let row = tx
        .query_row(
            "SELECT t.topic_id,r.revision_id,r.job_id,r.content_json
        FROM topic_valid_documents v JOIN topic_revisions r ON r.revision_id=v.revision_id
        JOIN topics t ON t.topic_id=r.topic_id WHERE v.document_id=?1 AND t.scope=?2",
            params![doc, scope],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((topic_id, revision, job_id, raw)) = row else {
        return Ok(None);
    };
    let job = load_job(tx, scope, &job_id)?;
    let proposal_raw = job
        .proposals
        .as_deref()
        .context("missing reviewed topic statements")?;
    ensure!(
        Some(sha256_hex(proposal_raw)) == job.result_hash,
        "invalid reviewed topic fingerprint"
    );
    let content = serde_json::from_str(proposal_raw)?;
    let compiled: Value = serde_json::from_str(&raw)?;
    let snap = saved_snapshot(&job)?;
    Ok(Some(Current {
        revision,
        job_id,
        topic_id,
        content,
        statements: compiled["statements"].clone(),
        snap,
    }))
}

fn offer(
    tx: &Transaction<'_>,
    scope: &str,
    doc: i64,
    entry: &Current,
    budget: usize,
) -> Result<ReviewEvidence<Value>> {
    let mut packet = json!({"topic_id":entry.topic_id,"document_id":doc,"revision":entry.revision,
        "title":entry.snap.topic["title"],"inputs":entry.snap.inputs,"statements":entry.statements,
        "review_complete":entry.content.review_complete});
    let originals = match review_originals(
        tx,
        &entry.job_id,
        scope,
        false,
        budget.saturating_sub(serde_json::to_vec(&packet)?.len()),
    )? {
        ReviewEvidence::Complete(originals) => originals,
        ReviewEvidence::TooLarge => return Ok(ReviewEvidence::TooLarge),
        ReviewEvidence::Unavailable => return Ok(ReviewEvidence::Unavailable),
    };
    packet["originals"] = json!(originals);
    Ok(if serde_json::to_vec(&packet)?.len() <= budget {
        ReviewEvidence::Complete(packet)
    } else {
        ReviewEvidence::TooLarge
    })
}

pub(crate) fn snapshot(
    tx: &Transaction<'_>,
    scope: &str,
    records: &[Endpoint],
    size_deferred: &mut BTreeSet<i64>,
) -> Result<Vec<Value>> {
    let mut docs = records
        .iter()
        .filter(|e| e.scope == scope && e.kind == "topic_summary")
        .map(|e| e.doc_id)
        .collect::<Vec<_>>();
    let mut seen: BTreeSet<i64> = docs.iter().copied().collect();
    let mut related=tx.prepare_cached("SELECT v.document_id FROM source_claims c JOIN topic_dependencies d
        ON d.kind='claim' AND d.input_id=c.claim_id JOIN topic_revisions r ON r.job_id=d.job_id
        JOIN topic_valid_documents v ON v.revision_id=r.revision_id JOIN topics t ON t.topic_id=v.topic_id
        WHERE c.document_id=?1 AND c.scope=?2 AND t.scope=?2 ORDER BY v.document_id LIMIT 4")?;
    for record in records
        .iter()
        .filter(|e| e.scope == scope && e.kind == "source_claim")
    {
        for doc in related.query_map(params![record.doc_id, scope], |row| row.get::<_, i64>(0))? {
            let doc = doc?;
            if seen.insert(doc) {
                docs.push(doc);
            }
        }
    }
    let mut topics = Vec::new();
    let mut budget = TOPIC_BUDGET;
    for doc in docs {
        if let Some(entry) = current(tx, scope, doc)? {
            match offer(tx, scope, doc, &entry, budget)? {
                ReviewEvidence::Complete(packet) => {
                    budget = budget.saturating_sub(serde_json::to_vec(&packet)?.len() + 1);
                    topics.push(packet);
                    if topics.len() == MAX_TOPICS {
                        break;
                    }
                }
                ReviewEvidence::TooLarge => {
                    size_deferred.insert(doc);
                }
                ReviewEvidence::Unavailable => {}
            }
        }
    }
    Ok(topics)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Refinement {
    op: String,
    topic_id: String,
    expected_revision: String,
    interpretations: Vec<Interpretation>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Interpretation {
    text: String,
    input_ids: Vec<String>,
}

fn interpretation_set(blocks: &[TopicStatement]) -> BTreeSet<(&str, Vec<&str>)> {
    blocks
        .iter()
        .filter(|b| b.kind == "interpretation")
        .map(|block| {
            let mut ids = block
                .input_ids
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>();
            ids.sort_unstable();
            (block.text.as_str(), ids)
        })
        .collect()
}

// Permissions and erasure follow all originals the two models saw. A context
// dependency cannot be cited by the new explanation unless it is a direct
// input of this topic. In particular an unrelated summary cannot become proof.
fn bind_context(
    tx: &Transaction<'_>,
    snap: &mut Snapshot,
    records: &[Endpoint],
    offered: &[Value],
) -> Result<()> {
    let mut deps: BTreeSet<_> = snap.dependencies.iter().cloned().collect();
    let mut topic_docs = BTreeSet::new();
    for t in offered {
        topic_docs.insert(
            t["document_id"]
                .as_i64()
                .context("missing weekly topic identity")?,
        );
    }
    for record in records {
        if record.kind == "topic_summary" {
            topic_docs.insert(record.doc_id);
        } else {
            ensure!(
                record.kind == "source_claim",
                "incompatible weekly topic context"
            );
            let claim = tx.query_row(
                "SELECT claim_id,content_hash,valid_until_ms FROM source_claims WHERE document_id=?1",
                [record.doc_id], |r| Ok(Dependency { kind:"claim".into(),input_id:r.get(0)?,
                    revision_id:r.get(1)?,generation:0,expires_at_ms:r.get(2)? }))?;
            deps.insert(claim);
            for original in &record.originals {
                let (revision, _) = original
                    .reference
                    .strip_prefix("moon:source:")
                    .and_then(|r| r.split_once(':'))
                    .context("invalid weekly source original")?;
                let generation = tx.query_row(
                    "SELECT generation FROM source_lifecycle WHERE source_id=?1 AND status='active'",
                    [&original.origin], |r| r.get(0))?;
                deps.insert(Dependency {
                    kind: "source".into(),
                    input_id: original.origin.clone(),
                    revision_id: revision.into(),
                    generation,
                    expires_at_ms: None,
                });
            }
        }
    }
    for doc in topic_docs {
        let job: String = tx.query_row(
            "SELECT job_id FROM topic_revisions WHERE document_id=?1",
            [doc],
            |r| r.get(0),
        )?;
        deps.extend(
            dependencies(tx, &job)?
                .into_iter()
                .filter(|dep| dep.kind != "topic"),
        );
    }
    ensure!(
        deps.len() <= MAX_DEPENDENCIES,
        "weekly topic dependency closure exceeds limits"
    );
    snap.dependencies = deps.into_iter().collect();
    Ok(())
}

pub(crate) fn apply(
    tx: &Transaction<'_>,
    scope: &str,
    records: &[Endpoint],
    offered: &[Value],
    op: &Value,
    reason: &str,
) -> Result<bool> {
    let edit: Refinement =
        serde_json::from_value(op.clone()).context("invalid weekly topic operation")?;
    ensure!(
        edit.op == "refine_topic" && edit.interpretations.len() <= 16,
        "invalid weekly topic operation"
    );
    let packet = offered
        .iter()
        .find(|v| v["topic_id"] == edit.topic_id && v["revision"] == edit.expected_revision)
        .context("topic revision was not offered for weekly review")?;
    let doc = packet["document_id"]
        .as_i64()
        .context("missing reviewed topic identity")?;
    let mut entry = current(tx, scope, doc)?.context("weekly topic is stale")?;
    ensure!(
        matches!(offer(tx, scope, doc, &entry, TOPIC_BUDGET)?, ReviewEvidence::Complete(fresh) if &fresh == packet),
        "weekly topic or original evidence changed"
    );
    let mut revised = entry.content.clone();
    revised.statements.retain(|b| b.kind != "interpretation");
    for mut item in edit.interpretations {
        item.input_ids.sort_unstable();
        ensure!(
            redact_text(&item.text).count == 0,
            "weekly interpretation requires redaction"
        );
        revised.statements.push(TopicStatement {
            kind: "interpretation".into(),
            text: item.text,
            input_ids: item.input_ids,
        });
    }
    entry.snap.base_revision_id = Some(entry.revision.clone());
    let (validated, _) = proposal(&entry.snap, revised)?;
    if interpretation_set(&validated.statements) == interpretation_set(&entry.content.statements) {
        return Ok(false);
    }
    // Keep the compiler's existing acceptance, citation, invalidation and
    // indexing path. The current head is the base of a new immutable job.
    text_bound(reason, 512)?;
    ensure!(
        redact_text(reason).count == 0,
        "weekly change reason requires redaction"
    );
    bind_context(tx, &mut entry.snap, records, offered)?;
    let snapshot_json = serde_json::to_string(&entry.snap)?;
    let proposal_json = serde_json::to_string(&validated)?;
    let result_hash = sha256_hex(&proposal_json);
    let job_id = nonce("tcj_");
    tx.execute("INSERT INTO topic_jobs(job_id,topic_id,generation,base_revision_id,input_fingerprint,snapshot_json,
        status,proposals_json,result_hash,created_at_ms,updated_at_ms)
        SELECT ?1,topic_id,generation,?2,?3,?4,'review',?5,?6,?7,?7 FROM topic_jobs WHERE job_id=?8",
        params![job_id,entry.revision,sha256_hex(&snapshot_json),snapshot_json,proposal_json,result_hash,now_ms(),entry.job_id])?;
    for dep in &entry.snap.dependencies {
        tx.execute("INSERT INTO topic_dependencies(job_id,kind,input_id,revision_id,generation,expires_at_ms)
            VALUES(?1,?2,?3,?4,?5,?6)",params![job_id,dep.kind,dep.input_id,dep.revision_id,dep.generation,dep.expires_at_ms])?;
    }
    let outcome = Store::topic_accept_in(tx, scope, &job_id, &result_hash)?;
    tx.execute(
        "INSERT INTO weekly_topic_revisions(revision_id,reason) VALUES(?1,?2)",
        params![
            outcome["revision_id"]
                .as_str()
                .context("missing accepted topic revision")?,
            reason
        ],
    )?;
    Ok(true)
}
