//! Offline projection of reviewed, original-backed knowledge. A source scope
//! and a host-issued audience with the same spelling confer different rights.
use crate::{chunking::sha256_hex, topics::TopicContextStatement};
use anyhow::{Context, Result, ensure};
use rusqlite::{Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

type Records = BTreeMap<String, Value>;

pub(super) fn collect(tx: &Transaction<'_>, scope: &str) -> Result<Vec<Value>> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM memory_audiences WHERE scope=?1)",
        [scope],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(Vec::new());
    }
    let originals = originals(tx, scope)?;
    let mut records = Records::new();
    claims(tx, scope, &originals, &mut records)?;
    topics(tx, scope, &originals, &mut records)?;
    // Unreviewed imports and sources whose only claims have expired supply
    // no audit trail. Include each referenced original exactly once.
    let mut evidence_ids = BTreeSet::new();
    for record in records.values() {
        for reference in record["references"]
            .as_array()
            .context("missing audit references")?
        {
            evidence_ids.insert(reference.as_str().context("invalid audit reference")?);
        }
    }
    let evidence = originals
        .into_iter()
        .filter(|(id, _)| evidence_ids.contains(id.as_str()))
        .map(|(_, r)| r)
        .collect::<Vec<_>>();
    Ok(records.into_values().chain(evidence).collect())
}

fn originals(tx: &Transaction<'_>, scope: &str) -> Result<Records> {
    let mut q = tx.prepare(
        "SELECT s.source_id,s.source_key,r.revision_id,r.revision,l.generation,r.kind,
            r.origin,r.title,r.author,r.format,r.content,r.content_hash,r.revision_hash,
            r.published_at_ms,r.captured_at_ms
         FROM sources s JOIN source_lifecycle l ON l.source_id=s.source_id
         JOIN source_revisions r ON r.source_id=s.source_id
         WHERE s.scope=?1 AND l.status='active' AND r.kind<>'generated_analysis'
           AND r.learning_eligibility='eligible' AND r.redactions=0
           AND r.revision=(SELECT max(h.revision) FROM source_revisions h WHERE h.source_id=s.source_id)
           AND EXISTS(SELECT 1 FROM source_claim_supports x WHERE x.revision_id=r.revision_id)",
    )?;
    let mut rows = q.query([scope])?;
    let mut result = Records::new();
    while let Some(row) = rows.next()? {
        let content: String = row.get(10)?;
        let hash: String = row.get(11)?;
        ensure!(
            sha256_hex(&content) == hash,
            "source evidence digest mismatch"
        );
        let revision: String = row.get(2)?;
        let id = format!("moon:source:{revision}");
        result.insert(id.clone(),json!({"id":id,"kind":"source_revision","references":[],
            "source_id":row.get::<_,String>(0)?,"source_key":row.get::<_,String>(1)?,
            "revision":row.get::<_,i64>(3)?,"generation":row.get::<_,i64>(4)?,
            "source_kind":row.get::<_,String>(5)?,"origin":row.get::<_,Option<String>>(6)?,
            "title":row.get::<_,Option<String>>(7)?,"author":row.get::<_,Option<String>>(8)?,
            "format":row.get::<_,String>(9)?,"text":content,"content_sha256":hash,
            "revision_sha256":row.get::<_,String>(12)?,"published_at_ms":row.get::<_,Option<i64>>(13)?,
            "captured_at_ms":row.get::<_,i64>(14)?}));
    }
    Ok(result)
}

fn review_attempts(tx: &Transaction<'_>, job: &str) -> Result<Vec<Value>> {
    let mut q = tx.prepare_cached(
        "SELECT occurrence,status,packet_hash FROM knowledge_review_attempts
        WHERE job_id=?1 AND status IN ('accepted','held') ORDER BY occurrence",
    )?;
    Ok(q.query_map([job], |r| {
        Ok(json!({"occurrence":r.get::<_,String>(0)?,
        "decision":r.get::<_,String>(1)?,"packet_sha256":r.get::<_,String>(2)?}))
    })?
    .collect::<rusqlite::Result<_>>()?)
}

fn claims(tx: &Transaction<'_>, scope: &str, originals: &Records, out: &mut Records) -> Result<()> {
    let mut q = tx.prepare(
        "SELECT c.claim_id,c.kind,c.content,c.created_at_ms,c.valid_until_ms,x.revision_id,
             x.start_byte,x.end_byte,x.start_line,x.end_line,s.generation
         FROM source_claims c JOIN source_valid_claims v ON v.claim_id=c.claim_id
         JOIN documents d ON d.id=c.document_id AND d.scope=c.scope AND d.source_kind='source_claim'
            AND d.source_uri='moon-source-claim://'||c.claim_id AND d.active=1 AND d.body=c.content
         JOIN source_valid_supports x ON x.claim_id=c.claim_id AND x.scope=c.scope
         JOIN source_lifecycle s ON s.source_id=x.source_id
         WHERE c.scope=?1 AND c.kind<>'generated_statement'
         ORDER BY c.claim_id,x.revision_id,x.start_byte,x.end_byte",
    )?;
    let mut receipts = tx.prepare_cached(
        "SELECT j.job_id,j.result_hash,j.updated_at_ms,j.generation
         FROM source_learning_jobs j JOIN json_each(j.outcome_json,'$.claim_ids') c
         JOIN source_revisions r ON r.revision_id=j.revision_id AND r.source_id=j.source_id
         JOIN sources s ON s.source_id=j.source_id
         WHERE j.revision_id=?1 AND c.value=?2 AND s.scope=?3 AND j.status='complete'
         AND json_extract(j.outcome_json,'$.decision')='accepted' ORDER BY j.job_id",
    )?;
    let mut rows = q.query([scope])?;
    while let Some(row) = rows.next()? {
        let revision: String = row.get(5)?;
        let source_id = format!("moon:source:{revision}");
        let Some(source) = originals.get(&source_id) else {
            continue;
        };
        let text: String = row.get(2)?;
        let start = usize::try_from(row.get::<_, i64>(6)?)?;
        let end = usize::try_from(row.get::<_, i64>(7)?)?;
        ensure!(
            source["text"].as_str().and_then(|s| s.get(start..end)) == Some(text.as_str()),
            "source claim citation does not match original bytes"
        );
        let generation: i64 = row.get(10)?;
        let span = format!("{source_id}:{generation}:{start}:{end}");
        let item = json!({"id":span,"kind":"source_span","references":[source_id],"quote":text,
            "start_byte":start,"end_byte":end,"start_line":row.get::<_,i64>(8)?,"end_line":row.get::<_,i64>(9)?});
        if let Some(previous) = out.insert(span.clone(), item.clone()) {
            ensure!(previous == item, "inconsistent source evidence span");
        }
        let claim: String = row.get(0)?;
        let id = format!("moon:claim:{claim}");
        let kind: String = row.get(1)?;
        let created: i64 = row.get(3)?;
        let expiry: Option<i64> = row.get(4)?;
        let record = out.entry(id.clone()).or_insert_with(|| {
            json!({"id":id,"kind":"source_claim",
            "claim_kind":kind,"text":text,"created_at_ms":created,"valid_until_ms":expiry,
            "references":[],"reviews":[]})
        });
        record["references"]
            .as_array_mut()
            .context("invalid claim references")?
            .push(json!(span));
        let reviews = record["reviews"]
            .as_array_mut()
            .context("invalid claim reviews")?;
        let mut jobs = receipts.query(params![revision, claim, scope])?;
        while let Some(job) = jobs.next()? {
            let job_id: String = job.get(0)?;
            if !reviews.iter().any(|r| r["job_id"] == job_id) {
                reviews.push(json!({"job_id":job_id,"decision":"accepted","source":source_id,
                    "proposal_sha256":job.get::<_,String>(1)?,"accepted_at_ms":job.get::<_,i64>(2)?,
                    "source_generation":job.get::<_,i64>(3)?,"independent_reviews":review_attempts(tx,&job_id)?}));
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct TopicContent {
    review_complete: bool,
    statements: Vec<TopicContextStatement>,
}

fn topics(tx: &Transaction<'_>, scope: &str, originals: &Records, out: &mut Records) -> Result<()> {
    // A superseded revision may still be inspectable when its full set of
    // original premises and generations is current. Never follow a filtered
    // predecessor, or discover its ID through a newer revision.
    let mut q = tx.prepare(
        "SELECT r.revision_id,r.topic_id,r.revision,r.job_id,r.content_json,
        r.supersedes_revision_id,r.created_at_ms,t.topic_key,t.title,j.result_hash,w.reason,
        EXISTS(SELECT 1 FROM topic_valid_documents h WHERE h.revision_id=r.revision_id)
        FROM topic_revisions r JOIN topics t ON t.topic_id=r.topic_id
        JOIN topic_jobs j ON j.job_id=r.job_id AND j.topic_id=t.topic_id
        JOIN topic_valid_jobs v ON v.job_id=j.job_id
        JOIN documents d ON d.id=r.document_id AND d.scope=t.scope AND d.source_kind='topic_summary'
            AND d.source_uri='moon-topic://'||t.topic_id||'/'||r.revision_id
        LEFT JOIN weekly_topic_revisions w ON w.revision_id=r.revision_id
        WHERE t.scope=?1 AND r.redacted=0 AND j.status='complete'
        ORDER BY r.rowid",
    )?;
    let mut deps = tx.prepare_cached(
        "SELECT kind,input_id,revision_id FROM topic_dependencies
        WHERE job_id=?1 ORDER BY kind,input_id,revision_id",
    )?;
    let mut rows = q.query([scope])?;
    'topic: while let Some(row) = rows.next()? {
        let job: String = row.get(3)?;
        let mut known_inputs = BTreeMap::new();
        let mut visibility = BTreeSet::new();
        let mut dependencies = deps.query([&job])?;
        while let Some(dep) = dependencies.next()? {
            let input: String = dep.get(1)?;
            let revision: String = dep.get(2)?;
            let id = match dep.get::<_, String>(0)?.as_str() {
                "claim" => format!("moon:claim:{input}"),
                "topic" => format!("moon:topic:{revision}"),
                "source" => format!("moon:source:{revision}"),
                _ => continue 'topic,
            };
            if !out.contains_key(&id) && !originals.contains_key(&id) {
                continue 'topic;
            }
            known_inputs.insert(input, id.clone());
            visibility.insert(id);
        }
        let compiled: TopicContent = serde_json::from_str(row.get_ref(4)?.as_str()?)?;
        let mut references = visibility.clone();
        let mut blocks = Vec::new();
        for block in compiled.statements {
            let mut evidence = Vec::new();
            for citation in block.citations {
                let revision = format!("moon:source:{}", citation.revision_id);
                if !visibility.contains(&revision) {
                    continue 'topic;
                }
                let generation = originals[&revision]["generation"]
                    .as_i64()
                    .context("missing source generation")?;
                let span = format!(
                    "{revision}:{generation}:{}:{}",
                    citation.start_byte, citation.end_byte
                );
                let Some(original) = out.get(&span) else {
                    continue 'topic;
                };
                if original["quote"] != citation.quote {
                    continue 'topic;
                }
                evidence.push(span.clone());
                references.insert(span);
            }
            let mut inputs = Vec::new();
            for input in block.input_ids {
                let Some(id) = known_inputs.get(&input) else {
                    continue 'topic;
                };
                inputs.push(id.clone());
            }
            blocks.push(
                json!({"kind":block.kind,"text":block.text,"inputs":inputs,"evidence":evidence}),
            );
        }
        let previous: Option<String> = row.get(5)?;
        let previous = previous
            .map(|v| format!("moon:topic:{v}"))
            .filter(|id| out.contains_key(id));
        references.extend(previous.iter().cloned());
        let revision: String = row.get(0)?;
        let id = format!("moon:topic:{revision}");
        out.insert(
            id.clone(),
            json!({"id":id,"kind":"topic_revision","topic_id":row.get::<_,String>(1)?,
            "revision":row.get::<_,i64>(2)?,"supersedes":previous,"current":row.get::<_,bool>(11)?,
            "topic_key":row.get::<_,String>(7)?,"title":row.get::<_,String>(8)?,
            "review_complete":compiled.review_complete,"statements":blocks,"references":references,
            "visibility_dependencies":visibility,"accepted_at_ms":row.get::<_,i64>(6)?,
            "weekly_reason":row.get::<_,Option<String>>(10)?,
            "review":{"job_id":job,"decision":"accepted","proposal_sha256":row.get::<_,String>(9)?,
                "independent_reviews":review_attempts(tx,&job)?}}),
        );
    }
    Ok(())
}
