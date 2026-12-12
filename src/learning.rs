//! Durable, bounded L2 reconciliation. The host runs the model; this module owns
//! evidence selection, leases and atomic validation of the resulting changes.
pub mod budget;
mod l1;
pub use l1::DistillBatchProposal;

use crate::chunking::sha256_hex;
use crate::memory::{
    distill_in_transaction, fuzzy_context_score, identifier_tokens, insert_citation, load_evidence,
    reference_terms, relationship_terms, sync_memory_indexes,
};
use crate::model::{DeliveredReply, DistillInput};
use crate::redaction::redact_text;
use crate::store::{Store, now_ms, random_nonce};
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const RELATED_CANDIDATE_LIMIT: usize = 512;
const RELATED_CITATION_LIMIT: usize = 8;

#[derive(Debug, Clone)]
pub struct PrepareRequest {
    pub run_key: String,
    pub rule_version: String,
    pub review_session: Option<String>,
    pub occurrence: Option<String>,
    pub limit: usize,
    pub max_chars: usize,
    pub lease_ms: i64,
    pub max_attempts: usize,
    pub before_ms: Option<i64>,
    pub after_ms: Option<i64>,
    pub preview: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LearningEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_sender: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_reply: Option<DeliveredReply>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_context: bool,
    pub session_id: String,
    pub document_id: i64,
    pub completed_at_ms: i64,
    pub content: String,
    /// Only selected evidence advances the processing ledger. Supporting older
    /// evidence is included so the model can inspect the original context.
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceQuote {
    pub session_id: String,
    pub quote: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_reply: Option<DeliveredReply>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LearningMemory {
    pub document_id: i64,
    pub canonical_key: String,
    pub kind: String,
    pub title: Option<String>,
    pub content: String,
    pub importance: f64,
    pub confidence: f64,
    pub observed_at_ms: Option<i64>,
    pub last_confirmed_at_ms: Option<i64>,
    pub valid_until_ms: Option<i64>,
    pub review_required: bool,
    pub citations: Vec<EvidenceQuote>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub citations_limited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyInput {
    pub actions: Vec<LearningAction>,
    #[serde(default)]
    pub deferred_evidence: Vec<String>,
    #[serde(default)]
    pub metadata: Option<LearningMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LearningMetadata {
    pub model: String,
    pub reasoning: String,
    pub prompt_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<ModelExecution>,
}

/// Requested settings and host observations are deliberately separate. Missing
/// host metadata is unknown; it is never filled from the request as evidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelExecution {
    pub requested: RequestedModel,
    pub observed: ObservedModel,
    pub identity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedModel {
    pub provider: String,
    pub model: String,
    pub reasoning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedModel {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub backend: Option<String>,
    pub reasoning: Option<String>,
    pub fallback_attempts: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LearningAction {
    pub action: String,
    pub canonical_key: String,
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    pub content: String,
    pub importance: f64,
    pub confidence: f64,
    #[serde(default)]
    pub target_document_id: Option<i64>,
    #[serde(default)]
    pub merge_document_ids: Vec<i64>,
    pub evidence: Vec<EvidenceQuote>,
    #[serde(default)]
    pub valid_until_ms: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Snapshot {
    #[serde(default)]
    occurrence: String,
    #[serde(default)]
    rule_version: String,
    // Sources captured during a model call were absent at prepare. Match those
    // arrivals against newly indexed deferrals before committing the result.
    #[serde(default)]
    evidence_high_water: Option<i64>,
    // Only consume a wake-up that was actually present in the model packet.
    #[serde(default)]
    retry_support: BTreeMap<String, i64>,
    // Bind exactly the assistant messages actually presented before inference.
    #[serde(default)]
    delivered_replies: BTreeMap<String, String>,
    scope_hash: String,
    selected_sessions: Vec<String>,
    evidence_sessions: Vec<String>,
    memory_ids: Vec<i64>,
}

struct Candidate {
    scope: String,
    session: String,
    chars: usize,
    support: Option<RetrySupport>,
}

struct RetrySupport {
    id: i64,
    session: String,
    chars: usize,
}

struct RelatedMemories {
    recent_only: bool,
    memories: Vec<LearningMemory>,
    omitted_matches: usize,
    candidate_scan_limited: bool,
}

impl Store {
    pub fn learning_prepare(&mut self, request: &PrepareRequest) -> Result<Value> {
        validate_identifier(&request.run_key, "run key", 128)?;
        let occurrence = request.occurrence.as_deref().unwrap_or(&request.run_key);
        validate_identifier(occurrence, "learning occurrence", 128)?;
        if !request.rule_version.is_empty() {
            validate_identifier(&request.rule_version, "rule version", 128)?;
        }
        if let Some(session) = &request.review_session {
            crate::memory::validate_session_id(session)?;
        }
        if !(1..=128).contains(&request.limit) || !(1024..=2_097_152).contains(&request.max_chars) {
            anyhow::bail!(
                "learning limits must be 1..128 evidence records and 1024..2097152 characters"
            );
        }
        if !(1_000..=86_400_000).contains(&request.lease_ms)
            || request.before_ms.is_some_and(|v| v <= 0)
            || request.after_ms.is_some_and(|v| v <= 0)
            || matches!((request.after_ms,request.before_ms),(Some(after),Some(before)) if after>before)
            || !(1..=10).contains(&request.max_attempts)
        {
            anyhow::bail!(
                "learning lease must be 1000..86400000 milliseconds, after_ms/before_ms positive and ordered, and max_attempts 1..10"
            );
        }
        let transaction = self
            .connection
            .transaction_with_behavior(if request.preview {
                TransactionBehavior::Deferred
            } else {
                TransactionBehavior::Immediate
            })?;
        if !request.preview {
            if let Some((run_id, deferred_evidence)) = transaction.query_row(
                "SELECT run_id,coalesce(json_extract(outcome_json,'$.deferred_evidence'),0)
                 FROM learning_runs WHERE run_key = ?1 AND status = 'committed' ORDER BY created_at_ms DESC LIMIT 1",
                [&request.run_key], |row| Ok((row.get::<_, String>(0)?,row.get::<_, i64>(1)?)),
            ).optional()? {
                return Ok(json!({"status":"committed", "run_key": request.run_key, "run_id":run_id,"deferred_evidence":deferred_evidence}));
            }
            if transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM learning_runs WHERE status = 'prepared' AND run_id NOT IN (SELECT run_id FROM privacy_legacy_runs) AND lease_until_ms > ?1)",
                [now_ms()], |row| row.get::<_, bool>(0),
            )? {
                return Ok(json!({"status":"busy", "run_key":request.run_key}));
            }
            transaction.execute(
                "UPDATE learning_runs SET status = 'failed', lease_until_ms = NULL, completed_at_ms = ?1 WHERE status = 'prepared' AND run_id NOT IN (SELECT run_id FROM privacy_legacy_runs) AND lease_until_ms <= ?1",
                [now_ms()],
            )?;
            let failed: i64 = transaction.query_row(
                "SELECT count(*) FROM learning_runs WHERE run_key=?1 AND status='failed'",
                [&request.run_key],
                |row| row.get(0),
            )?;
            if failed >= request.max_attempts as i64 {
                transaction.commit()?;
                return Ok(
                    json!({"status":"exhausted","run_key":request.run_key,"failed_attempts":failed}),
                );
            }
        }
        // Old runs had no rule fingerprint. Bind it on the first real versioned
        // prepare, without making every legacy deferral eligible on upgrade.
        if !request.preview && !request.rule_version.is_empty() {
            transaction.execute(
                "UPDATE learning_evidence_retries SET rule_version=?1 WHERE rule_version=''",
                [&request.rule_version],
            )?;
        }
        let mut statement = transaction.prepare(
            "WITH eligible AS (
                SELECT e.session_id, d.scope, e.document_id, e.completed_at_ms, e.id,
                       r.attempts IS NOT NULL AS retry, support.session_id AS support_session,
                       support.id AS support_id, sd.id AS support_document_id
                FROM evidence_sessions e JOIN documents d ON d.id=e.document_id
                LEFT JOIN learning_processed_evidence p ON p.evidence_session_id=e.id
                LEFT JOIN learning_evidence_retries r ON r.evidence_session_id=e.id
                LEFT JOIN evidence_sessions support ON support.id=r.support_id
                    AND NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=support.document_id)
                    AND (?1 IS NULL OR support.completed_at_ms<=?1)
                LEFT JOIN documents sd ON sd.id=support.document_id AND sd.active=1 AND sd.scope=d.scope
                WHERE p.evidence_session_id IS NULL AND d.active=1
                  AND NOT EXISTS(SELECT 1 FROM vault_explicit_intake i WHERE i.evidence_id=e.id)
                  AND NOT EXISTS(SELECT 1 FROM historic_speaker_scopes h WHERE h.scope=d.scope)
                  AND NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=d.id)
                  AND (?1 IS NULL OR e.completed_at_ms<=?1) AND (?2 IS NULL OR e.completed_at_ms>=?2)
                  AND (?3 IS NULL OR (r.attempts IS NOT NULL AND e.session_id=?3))
                  AND (?3 IS NOT NULL OR r.attempts IS NULL OR
                       (r.attempts=1 AND r.last_occurrence<>?4) OR
                       (r.rule_version<>'' AND ?5<>'' AND r.rule_version<>?5) OR sd.id IS NOT NULL)
            ), batch AS MATERIALIZED (
                SELECT * FROM eligible WHERE scope=(SELECT scope FROM eligible ORDER BY retry,completed_at_ms,id LIMIT 1)
                ORDER BY retry,completed_at_ms,id LIMIT ?6
            )
            SELECT b.scope, b.session_id, length(d.body), b.support_session, b.support_id, length(sd.body)
            FROM batch b JOIN documents d ON d.id=b.document_id
            LEFT JOIN documents sd ON sd.id=b.support_document_id ORDER BY b.retry,b.completed_at_ms,b.id",
        )?;
        let candidates = statement
            .query_map(
                params![
                    request.before_ms,
                    request.after_ms,
                    request.review_session,
                    occurrence,
                    request.rule_version,
                    request.limit as i64
                ],
                |row| {
                    let support = match row.get::<_, Option<i64>>(5)? {
                        Some(chars) => Some(RetrySupport {
                            session: row.get(3)?,
                            id: row.get(4)?,
                            chars: chars as usize,
                        }),
                        None => None,
                    };
                    Ok(Candidate {
                        scope: row.get(0)?,
                        session: row.get(1)?,
                        chars: row.get::<_, i64>(2)? as usize,
                        support,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        let Some(scope) = candidates.first().map(|item| item.scope.clone()) else {
            transaction.commit()?;
            return Ok(json!({"status":"empty", "run_key":request.run_key}));
        };
        let mut evidence = Vec::new();
        let mut memories = Vec::new();
        // Measure the complete envelope as well as data. A long scope or run
        // key must not silently push a supposedly bounded packet over budget.
        let envelope_chars = serde_json::to_string(&json!({
            "status":"prepared","run_id":"0".repeat(32),"run_key":request.run_key,
            "scope":scope,"snapshot_hash":"0".repeat(64),"evidence":[],"memories":[],
            "context_limited":false,"omitted_memory_count":RELATED_CANDIDATE_LIMIT,
            "candidate_scan_limited":false
        }))?
        .chars()
        .count()
        .saturating_sub(input_chars(&[], &[])?);
        let budget = request.max_chars.saturating_sub(envelope_chars);
        let mut retry_support = BTreeMap::new();
        for candidate in candidates {
            let session = candidate.session;
            // Keep both sides of a wake-up inside the same bounded packet. The
            // supporting turn may already have been processed, or selected here.
            let missing_support = candidate.support.as_ref().filter(|support| {
                !evidence
                    .iter()
                    .any(|e: &LearningEvidence| e.session_id == support.session)
            });
            if candidate.chars > budget || missing_support.is_some_and(|item| item.chars > budget) {
                if evidence.is_empty() {
                    anyhow::bail!(
                        "oldest pending evidence exceeds max_chars; increase the learning input budget or review that evidence explicitly"
                    );
                }
                break;
            }
            let previous_len = evidence.len();
            let existing = evidence.iter().position(|e| e.session_id == session);
            if let Some(index) = existing {
                evidence[index].selected = true;
            } else {
                let mut item = read_learning_evidence(&transaction, &session)?;
                item.selected = true;
                evidence.push(item);
            }
            if let Some(support) = missing_support {
                evidence.push(read_learning_evidence(&transaction, &support.session)?);
            }
            let mut used = input_chars(&evidence, &memories)?;
            if previous_len == 0 && used > budget {
                // Optional context cannot prevent the original being processed.
                // A reply omitted here can never validate against this snapshot.
                for item in &mut evidence {
                    item.prior_reply = None;
                }
                used = input_chars(&evidence, &memories)?;
            }
            // Reserve half for prior claims and their evidence except for the
            // first complete selection (including any required supporting turn).
            if used > budget || (previous_len > 0 && used > budget / 2) {
                evidence.truncate(previous_len);
                if let Some(index) = existing {
                    evidence[index].selected = false;
                }
                if evidence.is_empty() {
                    anyhow::bail!(
                        "oldest pending evidence exceeds max_chars; increase the learning input budget or review that evidence explicitly"
                    );
                }
                break;
            }
            if let Some(support) = candidate.support {
                retry_support.insert(session, support.id);
            }
        }
        let query = evidence
            .iter()
            .flat_map(|e| {
                std::iter::once(e.content.as_str())
                    .chain(e.prior_reply.iter().map(|reply| reply.quote.as_str()))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let selected_documents: Vec<i64> = evidence
            .iter()
            .filter(|e| e.selected)
            .map(|e| e.document_id)
            .collect();
        let related =
            related_memories(&transaction, &scope, &query, 128, &selected_documents, None)?;
        let mut omitted_memory_count = related.omitted_matches;
        for memory in related.memories {
            let previous_len = evidence.len();
            for citation in &memory.citations {
                if !evidence.iter().any(|e| e.session_id == citation.session_id) {
                    let citation_scope:String=transaction.query_row("SELECT d.scope FROM evidence_sessions e JOIN documents d ON d.id=e.document_id WHERE e.session_id=?1",[&citation.session_id],|row|row.get(0))?;
                    if citation_scope != scope {
                        anyhow::bail!(
                            "stored memory citation crosses learning scopes; review its evidence before reconciliation"
                        );
                    }
                    let item = read_learning_evidence(&transaction, &citation.session_id)?;
                    evidence.push(item);
                }
            }
            memories.push(memory);
            if input_chars(&evidence, &memories)? > budget {
                evidence.truncate(previous_len);
                memories.pop();
                omitted_memory_count += 1;
            }
        }
        if memories.is_empty() && omitted_memory_count > 0 {
            anyhow::bail!(
                "related memory and original evidence cannot fit max_chars; increase the input budget before reconciliation"
            );
        }
        let evidence_high_water: i64 = transaction.query_row(
            "SELECT coalesce(max(id),0) FROM evidence_sessions",
            [],
            |row| row.get(0),
        )?;
        let snapshot = Snapshot {
            delivered_replies: evidence
                .iter()
                .filter_map(|e| {
                    e.prior_reply
                        .as_ref()
                        .map(|reply| (e.session_id.clone(), reply.message_id.clone()))
                })
                .collect(),
            evidence_high_water: Some(evidence_high_water),
            occurrence: occurrence.to_owned(),
            rule_version: request.rule_version.clone(),
            retry_support,
            scope_hash: scope_hash(&transaction, &scope)?,
            selected_sessions: evidence
                .iter()
                .filter(|e| e.selected)
                .map(|e| e.session_id.clone())
                .collect(),
            evidence_sessions: evidence.iter().map(|e| e.session_id.clone()).collect(),
            memory_ids: memories.iter().map(|m| m.document_id).collect(),
        };
        let snapshot_json = serde_json::to_string(&snapshot)?;
        let snapshot_hash = sha256_hex(&snapshot_json);
        let run_id = if request.preview {
            None
        } else {
            if !crate::learning::budget::claim(
                &transaction,
                self.worker_budget,
                crate::learning::budget::Kind::Review,
            )? {
                return Ok(crate::learning::budget::exhausted());
            }
            let run_id = random_nonce(&transaction)?;
            transaction.execute(
                "INSERT INTO learning_runs(run_id,run_key,scope,status,created_at_ms,lease_until_ms,snapshot_hash,snapshot_json)
                 VALUES(?1,?2,?3,'prepared',?4,?5,?6,?7)",
                params![run_id, request.run_key, scope, now_ms(), now_ms() + request.lease_ms, snapshot_hash, snapshot_json],
            )?;
            Some(run_id)
        };
        transaction.commit()?;
        Ok(
            json!({"status":if request.preview {"preview"} else {"prepared"}, "run_id":run_id,
            "run_key":request.run_key,"scope":scope,"snapshot_hash":snapshot_hash,
            "evidence":evidence,"memories":memories,
            "context_limited":omitted_memory_count>0 || related.candidate_scan_limited,
            "omitted_memory_count":omitted_memory_count,"candidate_scan_limited":related.candidate_scan_limited}),
        )
    }

    pub fn learning_related(
        &self,
        scope: &str,
        query: &str,
        limit: usize,
        max_chars: usize,
    ) -> Result<Value> {
        self.learning_related_for_turn(scope, query, limit, max_chars, None)
    }

    pub fn learning_related_for_turn(
        &self,
        scope: &str,
        query: &str,
        limit: usize,
        max_chars: usize,
        lease: Option<(&str, &str)>,
    ) -> Result<Value> {
        if scope.is_empty()
            || query.is_empty()
            || query.len() > 64_000
            || !(1..=128).contains(&limit)
            || !(1024..=128_000).contains(&max_chars)
        {
            anyhow::bail!("invalid related-memory scope, query or limits");
        }
        // Resolve index hints, active heads and their citations together.
        let snapshot = self.connection.unchecked_transaction()?;
        // Only a leased, admitted turn can supply a recency window. In
        // particular this never broadens ordinary recall or L2's input.
        let recent_at = if let Some((session, token)) = lease {
            snapshot
                .query_row(
                    "SELECT e.completed_at_ms FROM evidence_sessions e
                 JOIN l1_intake_jobs j ON j.evidence_id=e.id
                 JOIN evidence_admissions a ON a.evidence_id=e.id
                 JOIN documents d ON d.id=e.document_id
                 WHERE e.session_id=?1 AND d.active=1 AND d.scope=?2
                   AND j.status='leased' AND j.available_at_ms>?3
                   AND substr(d.body,7,1000)=?4 AND j.lease_token=?5",
                    params![session, scope, now_ms(), query, token],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
        } else {
            None
        };
        let related = related_memories(&snapshot, scope, query, limit, &[], recent_at)?;
        snapshot.commit()?;
        let mut memories = Vec::new();
        for memory in related.memories {
            memories.push(memory);
            if serde_json::to_string(&memories)?.chars().count() > max_chars.saturating_sub(64) {
                memories.pop();
            }
        }
        let mut result = json!({"memories":memories});
        if related.recent_only && !memories.is_empty() {
            result["recent_only"] = json!(true);
        }
        Ok(result)
    }

    pub fn learning_apply(
        &mut self,
        run_id: &str,
        input: ApplyInput,
        dry_run: bool,
    ) -> Result<Value> {
        validate_identifier(run_id, "run id", 128)?;
        if input.actions.len() > 32 {
            anyhow::bail!("learning apply accepts at most 32 actions");
        }
        if input.deferred_evidence.len() > 128 {
            anyhow::bail!("learning apply accepts at most 128 deferred evidence sessions");
        }
        if let Some(metadata) = &input.metadata {
            validate_metadata(metadata)?;
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (status, scope, lease, snapshot_json, outcome) = transaction.query_row(
            "SELECT status,scope,lease_until_ms,snapshot_json,outcome_json FROM learning_runs WHERE run_id = ?1 AND run_id NOT IN (SELECT run_id FROM privacy_legacy_runs)",
            [run_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<i64>>(2)?, row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?)),
        ).optional()?.context("learning run does not exist")?;
        if status == "committed" {
            return serde_json::from_str(
                &outcome.context("committed learning outcome is missing")?,
            )
            .context("invalid stored learning outcome");
        }
        if status != "prepared" || lease.is_none_or(|until| until <= now_ms()) {
            anyhow::bail!("learning run lease is no longer active; prepare a fresh run");
        }
        let snapshot: Snapshot = serde_json::from_str(&snapshot_json)?;
        let mut deferred_sessions = input.deferred_evidence;
        let mut deferred = BTreeSet::new();
        for session in &deferred_sessions {
            if !deferred.insert(session.clone()) {
                anyhow::bail!("deferred evidence sessions must be unique");
            }
            if !snapshot.selected_sessions.contains(session) {
                anyhow::bail!("deferred evidence must belong to the selected prepared sessions");
            }
        }
        if snapshot.scope_hash != scope_hash(&transaction, &scope)? {
            anyhow::bail!(
                "memory changed after learning prepare; fail this run and prepare a fresh snapshot"
            );
        }
        let mut outcomes = Vec::new();
        let mut touched = BTreeSet::new();
        for action in &input.actions {
            let primary = validate_action(&transaction, &scope, &snapshot, action)?;
            if !touched.insert(action.canonical_key.clone()) {
                anyhow::bail!("a learning batch may change each canonical key only once");
            }
            outcomes.push(apply_action(&transaction, run_id, &scope, action, primary)?);
        }
        let cited: BTreeSet<_> = input
            .actions
            .iter()
            .filter(|action| action.action != "review")
            .flat_map(|action| {
                action
                    .evidence
                    .iter()
                    .map(|citation| citation.session_id.as_str())
            })
            .collect();
        // An empty or unrelated successful batch can close ordinary fresh
        // turns. Previously rejected evidence needs an accepted, cited claim.
        let mut newly_deferred = false;
        for session in &snapshot.selected_sessions {
            let (id, prior_attempts): (i64, Option<u8>) = transaction.query_row(
                "SELECT e.id,r.attempts FROM evidence_sessions e LEFT JOIN learning_evidence_retries r
                 ON r.evidence_session_id=e.id WHERE e.session_id=?1", [session], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if prior_attempts.is_some()
                && !cited.contains(session.as_str())
                && deferred.insert(session.clone())
            {
                deferred_sessions.push(session.clone());
            }
            if deferred.contains(session) {
                let occurrence = if snapshot.occurrence.is_empty() {
                    run_id
                } else {
                    &snapshot.occurrence
                };
                // A concurrent capture may have supplied a newer trigger since
                // prepare. Consume only the support included in this snapshot.
                transaction.execute(
                    "INSERT INTO learning_evidence_retries(evidence_session_id,attempts,last_occurrence,rule_version,support_after_id)
                     VALUES(?1,1,?2,?3,coalesce(?5,(SELECT max(id) FROM evidence_sessions))) ON CONFLICT(evidence_session_id) DO UPDATE SET
                     attempts=2,last_occurrence=excluded.last_occurrence,
                     rule_version=CASE WHEN excluded.rule_version='' THEN rule_version ELSE excluded.rule_version END,
                     support_after_id=max(support_after_id,coalesce(?4,0)),
                     support_id=CASE WHEN support_id=?4 THEN NULL ELSE support_id END",
                    params![id,occurrence,snapshot.rule_version,snapshot.retry_support.get(session),snapshot.evidence_high_water],
                )?;
                if prior_attempts.is_none() {
                    index_retry_terms(&transaction, id)?;
                    newly_deferred = true;
                }
            } else {
                transaction.execute(
                    "DELETE FROM learning_evidence_retries WHERE evidence_session_id=?1",
                    [id],
                )?;
                // L2 may finish while a detached L1 worker is unavailable.
                // Its completed reconciliation fences any outstanding L1 lease.
                transaction.execute(
                    "UPDATE l1_intake_jobs SET status='reconciled',lease_token=NULL
                     WHERE evidence_id=?1 AND status IN ('pending','leased')",
                    [id],
                )?;
                transaction.execute(
                    "INSERT INTO learning_processed_evidence(evidence_session_id,run_id,processed_at_ms)
                     VALUES(?1,?2,?3)", params![id,run_id,now_ms()],
                )?;
            }
        }
        if newly_deferred && let Some(high_water) = snapshot.evidence_high_water {
            match_arrivals_since(&transaction, high_water, Some(&scope))?;
        }
        let outcome = json!({"status":if dry_run {"dry_run"} else {"committed"},"run_id":run_id,
            "action_count":outcomes.len(), "processed_evidence":if dry_run {0} else {snapshot.selected_sessions.len()-deferred.len()},
            "selected_evidence":snapshot.selected_sessions.len(), "outcomes":outcomes,
            "deferred_evidence":deferred.len(),"deferred_session_ids":deferred_sessions,
            "metadata":input.metadata});
        if dry_run {
            transaction.rollback()?;
        } else {
            transaction.execute(
                "UPDATE learning_runs SET status='committed',lease_until_ms=NULL,completed_at_ms=?2,outcome_json=?3 WHERE run_id=?1",
                params![run_id,now_ms(),serde_json::to_string(&outcome)?],
            )?;
            transaction.commit()?;
        }
        Ok(outcome)
    }

    pub fn learning_fail(&mut self, run_id: &str) -> Result<Value> {
        validate_identifier(run_id, "run id", 128)?;
        let changed = self.connection.execute(
            "UPDATE learning_runs SET status='failed',lease_until_ms=NULL,completed_at_ms=?2 WHERE run_id=?1 AND status='prepared'",
            params![run_id,now_ms()],
        )?;
        // Never accept an arbitrary provider error body for persistence.
        let status: String = self
            .connection
            .query_row(
                "SELECT status FROM learning_runs WHERE run_id=?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?
            .context("learning run does not exist")?;
        Ok(json!({"status":status,"run_id":run_id,"changed":changed == 1}))
    }

    pub fn learning_deferred(&self, after_id: i64, limit: usize) -> Result<Value> {
        anyhow::ensure!(
            after_id >= 0 && (1..=128).contains(&limit),
            "after-id must be nonnegative and limit must be between 1 and 128"
        );
        let mut statement = self.connection.prepare(
            "SELECT e.id,e.session_id,d.scope,r.attempts
             FROM learning_evidence_retries r JOIN evidence_sessions e ON e.id=r.evidence_session_id
             JOIN documents d ON d.id=e.document_id
             WHERE r.evidence_session_id>?1 AND d.active=1
               AND NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=d.id)
             ORDER BY r.evidence_session_id LIMIT ?2",
        )?;
        let mut rows = statement.query_map(params![after_id,(limit+1) as i64], |row| {
            let attempts: i64 = row.get(3)?;
            Ok(json!({"id":row.get::<_,i64>(0)?, "session_id":row.get::<_,String>(1)?,
                "scope":row.get::<_,String>(2)?, "state":if attempts == 1 {"retry_pending"} else {"parked"}}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        let next_after_id = if rows.len() > limit {
            rows.truncate(limit);
            rows.last().and_then(|row| row["id"].as_i64())
        } else {
            None
        };
        Ok(json!({"deferred":rows, "next_after_id":next_after_id}))
    }

    pub fn learning_status(&self) -> Result<Value> {
        let mut statement = self.connection.prepare(
            "SELECT run_id,run_key,scope,status,created_at_ms,completed_at_ms,lease_until_ms,
                    coalesce(json_extract(outcome_json,'$.deferred_evidence'),0)
             FROM learning_runs ORDER BY created_at_ms DESC,rowid DESC LIMIT 20",
        )?;
        let runs = statement.query_map([], |row| Ok(json!({
            "run_id":row.get::<_,String>(0)?,"run_key":row.get::<_,String>(1)?,"scope":row.get::<_,String>(2)?,
            "status":row.get::<_,String>(3)?,"created_at_ms":row.get::<_,i64>(4)?,"completed_at_ms":row.get::<_,Option<i64>>(5)?,"lease_until_ms":row.get::<_,Option<i64>>(6)?,
            "deferred_evidence":row.get::<_,i64>(7)?
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let pending: i64 = self.connection.query_row("SELECT count(*) FROM evidence_sessions e JOIN documents d ON d.id=e.document_id LEFT JOIN learning_processed_evidence p ON p.evidence_session_id=e.id WHERE p.evidence_session_id IS NULL AND NOT EXISTS(SELECT 1 FROM vault_explicit_intake i WHERE i.evidence_id=e.id) AND NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=e.document_id) AND NOT EXISTS(SELECT 1 FROM historic_speaker_scopes h WHERE h.scope=d.scope)", [], |row| row.get(0))?;
        let (retry_pending, parked): (i64, i64) = self.connection.query_row(
            "SELECT count(*) FILTER (WHERE attempts=1),count(*) FILTER (WHERE attempts=2)
             FROM learning_evidence_retries r JOIN evidence_sessions e ON e.id=r.evidence_session_id JOIN documents d ON d.id=e.document_id
             WHERE NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=e.document_id) AND NOT EXISTS(SELECT 1 FROM historic_speaker_scopes h WHERE h.scope=d.scope)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let processed: i64 = self.connection.query_row(
            "SELECT count(*) FROM learning_processed_evidence",
            [],
            |row| row.get(0),
        )?;
        let mut statement = self.connection.prepare("SELECT id,run_id,document_id,scope,canonical_key,created_at_ms,reason,evidence_ids_json FROM learning_reviews ORDER BY id DESC LIMIT 100")?;
        let reviews = statement.query_map([], |row| Ok(json!({"review_id":row.get::<_,i64>(0)?,"run_id":row.get::<_,String>(1)?,"document_id":row.get::<_,Option<i64>>(2)?,"scope":row.get::<_,String>(3)?,"canonical_key":row.get::<_,String>(4)?,"created_at_ms":row.get::<_,i64>(5)?,"reason":row.get::<_,String>(6)?,"evidence_session_ids":serde_json::from_str::<Value>(&row.get::<_,String>(7)?).unwrap_or(Value::Null)})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        // Content-free operator counters. The public traversal has its own
        // audience-filtered projection, including when returning an empty list.
        let audit = self.connection.query_row(
            "SELECT audit_at_ms,audit_checked,audit_nominated FROM relationship_discovery WHERE singleton=1",
            [],
            |row| Ok(json!({"last_checked_at_ms":row.get::<_,i64>(0)?,
                            "edges_checked":row.get::<_,i64>(1)?,
                            "pairs_nominated":row.get::<_,i64>(2)?})),
        )?;
        let relationship_jobs = self.connection.query_row(
            "SELECT count(*) FILTER(WHERE state='l1'), count(*) FILTER(WHERE state='l2'),
                    count(*) FILTER(WHERE state='review'), (SELECT max(occurrence) FROM relationship_night_jobs),
                    (SELECT count(*) FROM relationship_pending)
             FROM relationship_jobs",
            [], |row| Ok(json!({"awaiting_l1":row.get::<_,i64>(0)?, "awaiting_l2":row.get::<_,i64>(1)?,
               "awaiting_reviewer":row.get::<_,i64>(2)?, "last_occurrence":row.get::<_,Option<String>>(3)?,
               "pending_discovery":row.get::<_,i64>(4)?, "audit":audit})),
        )?;
        Ok(
            json!({"relationship_jobs":relationship_jobs,"l1_jobs":self.l1_status()?,"pending_evidence":pending,"retry_pending_evidence":retry_pending,"parked_evidence":parked,"processed_evidence":processed,"runs":runs,"reviews":reviews}),
        )
    }
}

// Use Moon's existing multilingual reference tokenisation, excluding role
// labels and generic conversation words. Two distinct terms are the minimum
// trigger; longer turns need additional overlap. The model still has to ground
// any eventual claim in the original evidence.
fn retry_terms(content: &str) -> Vec<String> {
    reference_terms(content)
        .into_iter()
        .filter(|term| {
            term.len() <= 64
                && !term.chars().all(char::is_numeric)
                && !matches!(
                    term.as_str(),
                    "user"
                        | "assistant"
                        | "system"
                        | "tool"
                        | "message"
                        | "thank"
                        | "have"
                        | "will"
                        | "want"
                        | "need"
                        | "yes"
                )
        })
        .collect()
}

fn index_retry_terms(connection: &Connection, id: i64) -> Result<()> {
    let (scope, body): (String,String) = connection.query_row(
        "SELECT d.scope,d.body FROM evidence_sessions e JOIN documents d ON d.id=e.document_id WHERE e.id=?1",
        [id], |row| Ok((row.get(0)?,row.get(1)?)),
    )?;
    let terms = retry_terms(&body);
    connection.execute(
        "INSERT INTO learning_retry_terms(scope,term,evidence_session_id)
         SELECT ?1,value,?2 FROM json_each(?3)",
        params![scope, id, serde_json::to_string(&terms)?],
    )?;
    Ok(())
}

pub(crate) fn index_migrated_deferrals(connection: &Connection) -> Result<()> {
    let mut statement =
        connection.prepare("SELECT evidence_session_id FROM learning_evidence_retries")?;
    let rows = statement.query_map([], |row| row.get::<_, i64>(0))?;
    for id in rows {
        index_retry_terms(connection, id?)?;
    }
    let oldest_watermark: Option<i64> = connection.query_row(
        "SELECT min(support_after_id) FROM learning_evidence_retries",
        [],
        |row| row.get(0),
    )?;
    if let Some(id) = oldest_watermark {
        match_arrivals_since(connection, id, None)?;
    }
    Ok(())
}

fn match_arrivals_since(connection: &Connection, after: i64, scope: Option<&str>) -> Result<()> {
    // The unscoped caller is the v14 migration, before explicit intake existed.
    let exclude_explicit = if scope.is_some() {
        "AND NOT EXISTS(SELECT 1 FROM vault_explicit_intake i WHERE i.evidence_id=e.id)"
    } else {
        ""
    };
    let mut statement = connection.prepare(&format!(
        "SELECT e.id,d.scope FROM evidence_sessions e JOIN documents d ON d.id=e.document_id
         WHERE e.id>?1 AND d.active=1 AND (?2 IS NULL OR d.scope=?2) {exclude_explicit} ORDER BY e.id"
    ))?;
    let arrivals = statement.query_map(params![after, scope], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    for arrival in arrivals {
        let (new_id, scope) = arrival?;
        match_new_retry_support(connection, new_id, &scope)?;
    }
    Ok(())
}

pub(crate) fn match_new_retry_support(
    connection: &Connection,
    new_id: i64,
    scope: &str,
) -> Result<()> {
    if !connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM learning_retry_terms WHERE scope=?1)",
        [scope],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let body: String = connection.query_row(
        "SELECT d.body FROM evidence_sessions e JOIN documents d ON d.id=e.document_id WHERE e.id=?1",
        [new_id], |row| row.get(0),
    )?;
    let terms = retry_terms(&body);
    connection.execute(
        "UPDATE learning_evidence_retries SET support_id=?1
         WHERE support_after_id < ?1 AND coalesce(support_id,0) < ?1 AND evidence_session_id <> ?1
           AND evidence_session_id IN (
            SELECT t.evidence_session_id FROM json_each(?3) j
            JOIN learning_retry_terms t ON t.scope=?2 AND t.term=j.value
            GROUP BY t.evidence_session_id
            HAVING count(*) >= max(2, (min(12, ?4, (
                SELECT count(*) FROM learning_retry_terms total WHERE total.evidence_session_id=t.evidence_session_id
            )) + 2) / 3)
        )", params![new_id,scope,serde_json::to_string(&terms)?,terms.len() as i64],
    )?;
    Ok(())
}

fn input_chars(evidence: &[LearningEvidence], memories: &[LearningMemory]) -> Result<usize> {
    Ok(
        serde_json::to_string(&json!({"evidence":evidence,"memories":memories}))?
            .chars()
            .count(),
    )
}

fn read_learning_evidence(connection: &Connection, session: &str) -> Result<LearningEvidence> {
    let mut item = connection.query_row(
        "SELECT e.session_id,e.document_id,e.completed_at_ms,d.body,t.sender,
                coalesce(t.sender_kind='human' AND json_extract(e.metadata_json,'$.accepted_position.needs_context'),0)
         FROM evidence_sessions e JOIN documents d ON d.id=e.document_id
         LEFT JOIN evidence_admissions b ON b.evidence_id=e.id LEFT JOIN privacy_admissions t ON t.admission_key=b.admission_key WHERE e.session_id=?1",
        [session], |row| Ok(LearningEvidence {
            session_id: row.get(0)?,
            document_id: row.get(1)?,
            completed_at_ms: row.get(2)?,
            content: row.get(3)?,
            verified_sender: row.get(4)?,
            needs_context: row.get(5)?,
            prior_reply: None,
            selected: false,
        }),
    )?;
    if item.verified_sender.is_some() && item.content.len() <= 512 {
        item.prior_reply = preceding_delivered_reply(connection, session)?;
    }
    Ok(item)
}

/// A direct transcript parent and adjacent active message positions, sealed
/// inside one host/Discord route. Discord's creation times exclude queued
/// messages written before delivery and acknowledgements left across days.
fn preceding_delivered_reply(
    connection: &Connection,
    session: &str,
) -> Result<Option<DeliveredReply>> {
    Ok(connection
        .query_row(
            "SELECT discord_message_id,reply FROM learning_reply_pairs
         WHERE evidence_id=(SELECT id FROM evidence_sessions WHERE session_id=?1)",
            [session],
            |row| {
                Ok(DeliveredReply {
                    message_id: row.get(0)?,
                    quote: row.get(1)?,
                })
            },
        )
        .optional()?)
}

fn correction_codes(value: &str) -> BTreeSet<String> {
    identifier_tokens(value)
        .take(256)
        .map(str::to_ascii_lowercase)
        .collect()
}

fn related_score(
    query: &str,
    terms: &[String],
    codes: &BTreeSet<String>,
    single_turn: bool,
    memory: &LearningMemory,
) -> Option<f64> {
    let same_code = if codes.is_empty() {
        false
    } else {
        // A correction retains its canonical key even if the code changed.
        let mut identifiers = correction_codes(&memory.content);
        if identifiers.is_empty() {
            identifiers = correction_codes(&memory.canonical_key);
        }
        let exact = !identifiers.is_disjoint(codes);
        // The L2 query may concatenate several unrelated originals. A code
        // in one must never exclude a subject referenced in another.
        if single_turn
            && !exact
            && (!identifiers.is_empty() || identifier_tokens(query).next() == Some(query.trim()))
        {
            return None;
        }
        exact
    };
    // The graph vocabulary includes exact Han bigrams. A changed date or
    // value can break a whole-sentence match without changing the subject.
    let text = format!("{} {}", memory.canonical_key, memory.content);
    let words = relationship_terms(&text);
    let shared = words
        .iter()
        .filter(|w| terms.binary_search(w).is_ok())
        .count();
    let overlap = 2.0 * shared as f64 / (terms.len() + words.len()).max(1) as f64;
    if same_code {
        return Some(2.0 + overlap);
    }
    if shared >= 2 && shared * 4 >= words.len().min(terms.len()) {
        return Some(1.0 + overlap);
    }
    // Keep the existing spelling-tolerant fallback for sparse matches.
    fuzzy_context_score(&text, query).or_else(|| fuzzy_context_score(query, &memory.content))
}

// A prefix like ALPHA in ALPHA-123 is part of the identifier, not a
// second independent term. Preserve Han runs on both sides of a code.
fn comparison_terms(text: &str) -> Vec<String> {
    let mut stripped = String::with_capacity(text.len());
    let boundary = |c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_');
    for part in text.split_inclusive(boundary) {
        if identifier_tokens(part).next().is_none() {
            stripped.push_str(part);
        } else {
            stripped.push(' ');
            if let Some(c) = part.chars().next_back().filter(|c| boundary(*c)) {
                stripped.push(c);
            }
        }
    }
    relationship_terms(&stripped)
}

fn comparable_recent_fact(memory: &LearningMemory, at: i64, subjects: Option<&[String]>) -> bool {
    if memory.kind != "fact"
        || memory.review_required
        || memory.valid_until_ms.is_some()
        || memory.content.len() > 512
        || !memory
            .last_confirmed_at_ms
            .or(memory.observed_at_ms)
            .is_some_and(|last| (at.saturating_sub(86_400_000)..at).contains(&last))
    {
        return false;
    }
    let Some(subjects) = subjects else {
        return true;
    };
    identifier_tokens(&memory.content).next().is_some()
        && comparison_terms(&memory.content)
            .iter()
            .filter(|term| !term.contains(char::is_numeric) && subjects.binary_search(term).is_ok())
            .nth(1)
            .is_some()
}

fn related_memories(
    connection: &Connection,
    scope: &str,
    query: &str,
    limit: usize,
    selected_documents: &[i64],
    recent_at: Option<i64>,
) -> Result<RelatedMemories> {
    let selected = (!selected_documents.is_empty())
        .then(|| serde_json::to_string(selected_documents))
        .transpose()?;
    // Indexed nominations can rescue older heads outside the recency window.
    // Do not pay for posting lookups if every head can already fit. A hint
    // only changes scan order; scope, eligibility and actual text still apply.
    let large_scope: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM memory_heads WHERE scope=?1 LIMIT 1 OFFSET ?2)",
        params![scope, RELATED_CANDIDATE_LIMIT as i64],
        |row| row.get(0),
    )?;
    let hints = if large_scope {
        Some(serde_json::to_string(
            &crate::relationships::review::hints_for_query(connection, scope, query)?,
        )?)
    } else {
        None
    };
    // Reconciliation can revise an expired head. Keep the publication and
    // citation checks from audience recall, independent of the expiry clock.
    let mut statement = connection.prepare(
        "SELECT m.document_id,m.canonical_key,m.memory_kind,d.title,d.body,m.importance,m.confidence,m.observed_at_ms,m.last_confirmed_at_ms,m.valid_until_ms,
                EXISTS(SELECT 1 FROM learning_reviews r WHERE r.document_id=d.id OR (r.document_id IS NULL AND r.scope=d.scope AND r.canonical_key=m.canonical_key)),
                CASE WHEN ?3 IS NULL THEN 0 ELSE EXISTS(
                    SELECT 1 FROM memory_citations c JOIN evidence_sessions e ON e.id=c.evidence_session_id
                    WHERE c.memory_document_id=d.id AND c.evidence_document_id=e.document_id
                      AND c.evidence_document_id IN (SELECT value FROM json_each(?3))
                ) END AS cites_selected
         FROM memory_heads h JOIN memory_items m ON m.document_id=h.document_id
         JOIN documents d ON d.id=m.document_id
         LEFT JOIN memory_audiences a ON a.scope=d.scope
         WHERE h.scope=?1 AND h.canonical_key=m.canonical_key AND d.scope=?1 AND d.active=1
           AND NOT EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=d.id)
           AND NOT EXISTS(SELECT 1 FROM memory_ineligible_reply_dependencies r WHERE r.memory_document_id=d.id)
           AND (a.kind IS NULL
                OR (a.kind='public' AND EXISTS(SELECT 1 FROM memory_publications p WHERE p.document_id=d.id))
                OR (a.kind='private'
                    AND EXISTS(SELECT 1 FROM memory_citations c WHERE c.memory_document_id=d.id)
                    AND NOT EXISTS(SELECT 1 FROM memory_citations c
                        LEFT JOIN evidence_sessions e ON e.id=c.evidence_session_id
                        LEFT JOIN documents ed ON ed.id=c.evidence_document_id
                        WHERE c.memory_document_id=d.id AND (e.document_id IS NOT c.evidence_document_id
                            OR ed.scope IS NOT d.scope OR ed.source_kind IS NOT 'evidence'
                            OR EXISTS(SELECT 1 FROM privacy_legacy_documents l WHERE l.document_id=ed.id)))))
           AND NOT EXISTS(SELECT 1 FROM vault_write_revisions v WHERE v.document_id=d.id)
           AND m.superseded_by IS NULL AND m.canonical_key IS NOT NULL AND length(d.body)<=32000
         ORDER BY cites_selected DESC,d.id IN (SELECT value FROM json_each(?4)) DESC,
                  m.last_confirmed_at_ms DESC,m.document_id DESC LIMIT ?2",
    )?;
    let mut candidates = statement
        .query_map(
            params![scope, RELATED_CANDIDATE_LIMIT as i64 + 1, selected, hints],
            |row| {
                let memory = LearningMemory {
                    document_id: row.get(0)?,
                    canonical_key: row.get(1)?,
                    kind: row.get(2)?,
                    title: row.get(3)?,
                    content: row.get(4)?,
                    importance: row.get(5)?,
                    confidence: row.get(6)?,
                    observed_at_ms: row.get(7)?,
                    last_confirmed_at_ms: row.get(8)?,
                    valid_until_ms: row.get(9)?,
                    review_required: row.get(10)?,
                    citations: Vec::new(),
                    citations_limited: false,
                };
                Ok((row.get::<_, bool>(11)?, memory))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let candidate_scan_limited = candidates.len() > RELATED_CANDIDATE_LIMIT;
    candidates.truncate(RELATED_CANDIDATE_LIMIT);
    // A language switch can remove every shared term. Offer recent,
    // small, permanent facts only in the absence of lexical evidence.
    // A code can be the changed property or the identity of another
    // subject. Require two other shared terms to even invite comparison.
    let recent_at = recent_at
        .filter(|_| scope.starts_with("private:speaker:") && query.chars().take(8).count() == 8);
    let subjects = (recent_at.is_some() && identifier_tokens(query).next().is_some())
        .then(|| comparison_terms(query));
    let mut recent = Vec::new();
    let mut vocabulary = None;
    let mut rows = candidates
        .into_iter()
        .filter_map(|(cites_selected, memory)| {
            // A citation identifies the claim even when its paraphrase has no
            // lexical overlap. Rank it above every finite fuzzy score.
            if cites_selected {
                return Some((f64::INFINITY, memory));
            }
            let (terms, codes) = vocabulary
                .get_or_insert_with(|| (relationship_terms(query), correction_codes(query)));
            let score = related_score(query, terms, codes, selected.is_none(), &memory);
            if let Some(score) = score {
                return Some((score, memory));
            }
            if let Some(at) = recent_at
                && recent.len() < 3
                && comparable_recent_fact(&memory, at, subjects.as_deref())
            {
                recent.push((0.0, memory));
            }
            None
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| b.1.last_confirmed_at_ms.cmp(&a.1.last_confirmed_at_ms))
    });
    let recent_only = rows.is_empty() && !recent.is_empty();
    if recent_only {
        rows = recent;
    }
    let omitted_matches = rows.len().saturating_sub(limit);
    let mut memories = Vec::new();
    // Only L2 needs to know whether it has the full citation history. Keep
    // the learning related response and its character budget unchanged.
    let citation_fetch_limit = RELATED_CITATION_LIMIT + usize::from(selected.is_some());
    for (_, mut memory) in rows.into_iter().take(limit) {
        let mut citations = connection.prepare(
            "SELECT e.session_id,c.quote,json_extract(c.prior_reply,'$.message_id'),json_extract(c.prior_reply,'$.quote')
             FROM memory_citations c JOIN evidence_sessions e ON e.id=c.evidence_session_id
             JOIN documents evidence ON evidence.id=e.document_id
             WHERE c.memory_document_id=?1 AND evidence.scope=?2 AND c.evidence_document_id=e.document_id
             ORDER BY c.evidence_document_id IN (SELECT value FROM json_each(?3)) DESC,
                      e.completed_at_ms DESC,c.id DESC LIMIT ?4",
        )?;
        memory.citations = citations
            .query_map(
                params![
                    memory.document_id,
                    scope,
                    selected,
                    citation_fetch_limit as i64
                ],
                |row| {
                    Ok(EvidenceQuote {
                        prior_reply: row
                            .get::<_, Option<String>>(2)?
                            .zip(row.get(3)?)
                            .map(|(message_id, quote)| DeliveredReply { message_id, quote }),
                        session_id: row.get(0)?,
                        quote: row.get(1)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        memory.citations_limited = memory.citations.len() > RELATED_CITATION_LIMIT;
        memory.citations.truncate(RELATED_CITATION_LIMIT);
        memories.push(memory);
    }
    Ok(RelatedMemories {
        recent_only,
        memories,
        omitted_matches,
        candidate_scan_limited,
    })
}

fn scope_hash(connection: &Connection, scope: &str) -> Result<String> {
    let mut statement = connection.prepare(
        "SELECT m.document_id,d.content_hash,m.canonical_key,m.memory_kind,m.last_confirmed_at_ms,m.valid_until_ms,m.importance,m.confidence,m.pinned,
                (SELECT count(*) FROM memory_citations c WHERE c.memory_document_id=m.document_id)
         FROM memory_items m JOIN documents d ON d.id=m.document_id WHERE d.scope=?1 AND d.active=1 AND m.superseded_by IS NULL ORDER BY m.document_id",
    )?;
    let rows = statement
        .query_map([scope], |row| {
            Ok(json!([
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, f64>(6)?,
                row.get::<_, f64>(7)?,
                row.get::<_, bool>(8)?,
                row.get::<_, i64>(9)?
            ]))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut aliases = connection.prepare("SELECT a.canonical_key,a.document_id FROM memory_aliases a JOIN documents d ON d.id=a.document_id WHERE d.scope=?1 ORDER BY a.canonical_key")?;
    let aliases = aliases
        .query_map([scope], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(sha256_hex(&serde_json::to_string(&(rows, aliases))?))
}

fn validate_action<'a>(
    transaction: &Transaction<'_>,
    scope: &str,
    snapshot: &Snapshot,
    action: &'a LearningAction,
) -> Result<&'a EvidenceQuote> {
    validate_identifier(&action.canonical_key, "canonical key", 256)?;
    validate_identifier(&action.kind, "memory kind", 128)?;
    if !matches!(
        action.action.as_str(),
        "create" | "confirm" | "supersede" | "merge" | "review"
    ) {
        anyhow::bail!("unsupported learning action");
    }
    if action.content.trim().is_empty()
        || action.content.len() > 16_384
        || !(0.0..=1.0).contains(&action.importance)
        || !(0.0..=1.0).contains(&action.confidence)
    {
        anyhow::bail!("invalid learning content, importance or confidence");
    }
    if action.evidence.is_empty()
        || action.evidence.len() > 16
        || action.merge_document_ids.len() > 32
    {
        anyhow::bail!("learning actions need 1..16 evidence quotes and at most 32 merge targets");
    }
    let mut has_selected = false;
    let mut primary: Option<(i64, &EvidenceQuote)> = None;
    for citation in &action.evidence {
        if !snapshot.evidence_sessions.contains(&citation.session_id) {
            anyhow::bail!("learning action cites evidence outside its prepared snapshot");
        }
        has_selected |= snapshot.selected_sessions.contains(&citation.session_id);
        let evidence = load_evidence(transaction, &citation.session_id)?;
        if evidence.scope != scope {
            anyhow::bail!("learning evidence must remain within its scope");
        }
        evidence.locate_quote(&citation.quote)?;
        if let Some(reply) = &citation.prior_reply {
            anyhow::ensure!(
                snapshot.delivered_replies.get(&citation.session_id) == Some(&reply.message_id)
                    && evidence.body.strip_prefix("User:\n") == Some(citation.quote.as_str())
                    && preceding_delivered_reply(transaction, &citation.session_id)?.as_ref()
                        == Some(reply),
                "assistant reply citation must match the prepared delivery and the complete responding speaker"
            );
        } else if action.action != "review" {
            let needs_context: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM evidence_sessions e JOIN evidence_admissions b ON b.evidence_id=e.id
                 JOIN privacy_admissions t ON t.admission_key=b.admission_key AND t.sender_kind='human'
                 WHERE e.session_id=?1 AND json_extract(e.metadata_json,'$.accepted_position.needs_context')=1)",
                [&citation.session_id], |row| row.get(0))?;
            anyhow::ensure!(
                !needs_context,
                "context-dependent evidence requires its verified delivered reply"
            );
        }
        // A later assistant reply cannot make an older human correction current.
        // The writer checks this primary source against the target's confirmation time.
        if (action.action != "supersede" || evidence.speaker_quoted(&citation.quote))
            && primary.is_none_or(|(at, _)| evidence.completed_at_ms >= at)
        {
            primary = Some((evidence.completed_at_ms, citation));
        }
    }
    if !has_selected {
        anyhow::bail!(
            "learning actions must cite at least one selected, unprocessed evidence session"
        );
    }
    if action.action != "review" {
        let numbers = numeric_literals(&action.content);
        if !numbers.is_empty() {
            let evidence_numbers = action
                .evidence
                .iter()
                .flat_map(|citation| {
                    numeric_literals(&citation.quote).into_iter().chain(
                        citation
                            .prior_reply
                            .iter()
                            .flat_map(|reply| numeric_literals(&reply.quote)),
                    )
                })
                .collect::<BTreeSet<_>>();
            anyhow::ensure!(
                numbers.is_subset(&evidence_numbers),
                "learning content contains a number absent from its evidence"
            );
        }
    }
    if action.action == "create"
        && (action.target_document_id.is_some() || !action.merge_document_ids.is_empty())
    {
        anyhow::bail!("create cannot target an existing memory");
    }
    if matches!(action.action.as_str(), "confirm" | "supersede" | "merge")
        && action.target_document_id.is_none()
    {
        anyhow::bail!("this learning action requires target_document_id");
    }
    if action.action != "merge" && !action.merge_document_ids.is_empty() {
        anyhow::bail!("merge_document_ids are valid only for merge");
    }
    for target in action
        .target_document_id
        .iter()
        .chain(action.merge_document_ids.iter())
    {
        if !snapshot.memory_ids.contains(target) {
            anyhow::bail!("learning target is not in the prepared memory snapshot");
        }
        crate::memory::ensure_vault_head_unmanaged(transaction, *target)?;
        let current = transaction.query_row(
            "SELECT d.scope,m.memory_kind,m.canonical_key,d.body FROM memory_items m JOIN documents d ON d.id=m.document_id WHERE m.document_id=?1 AND d.active=1 AND m.superseded_by IS NULL",
            [target], |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?)),
        ).optional()?.context("learning target is no longer active")?;
        if current.0 != scope || current.1 != action.kind {
            anyhow::bail!("learning targets must share scope and memory kind");
        }
        if Some(target) == action.target_document_id.as_ref() && current.2 != action.canonical_key {
            anyhow::bail!("target canonical key does not match the learning action");
        }
        if matches!(action.action.as_str(), "confirm" | "merge")
            && current.3 != redact_text(&action.content).value
        {
            anyhow::bail!(
                "confirm and merge must preserve exact existing content; use supersede or review for different claims"
            );
        }
    }
    primary
        .map(|(_, quote)| quote)
        .context("supersession requires evidence from the original speaker")
}

fn apply_action(
    transaction: &Transaction<'_>,
    run_id: &str,
    scope: &str,
    action: &LearningAction,
    primary: &EvidenceQuote,
) -> Result<Value> {
    if action.action == "review" {
        let reason = redact_text(&action.content)
            .value
            .chars()
            .take(2000)
            .collect::<String>();
        transaction.execute(
            "INSERT INTO learning_reviews(run_id,document_id,scope,canonical_key,reason_hash,evidence_ids_json,created_at_ms,reason) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![run_id,action.target_document_id,scope,action.canonical_key,sha256_hex(&reason),serde_json::to_string(&action.evidence.iter().map(|e|&e.session_id).collect::<Vec<_>>())?,now_ms(),reason],
        )?;
        return Ok(
            json!({"action":"review","document_id":action.target_document_id,"review_id":transaction.last_insert_rowid()}),
        );
    }
    let outcome = distill_in_transaction(
        transaction,
        DistillInput {
            canonical_key: action.canonical_key.clone(),
            memory_kind: action.kind.clone(),
            scope: scope.into(),
            title: action.title.clone(),
            content: action.content.clone(),
            importance: action.importance,
            confidence: action.confidence,
            pinned: false,
            evidence_session_id: primary.session_id.clone(),
            evidence_quote: primary.quote.clone(),
            supersedes: if action.action == "supersede" {
                action.target_document_id
            } else {
                None
            },
            valid_until_ms: action.valid_until_ms,
        },
    )?;
    for quote in &action.evidence {
        let evidence = load_evidence(transaction, &quote.session_id)?;
        let location = evidence.locate_quote(&quote.quote)?;
        insert_citation(
            transaction,
            outcome.document_id,
            &evidence,
            &location,
            &quote.quote,
        )?;
        if let Some(reply) = &quote.prior_reply {
            let written = transaction.execute(
                "UPDATE memory_citations SET prior_reply=?4 WHERE memory_document_id=?1 AND evidence_session_id=?2
                 AND quote=?3 AND (prior_reply IS NULL OR prior_reply=?4)",
                params![outcome.document_id,evidence.id,quote.quote,serde_json::to_string(reply)?],
            )?;
            anyhow::ensure!(written == 1, "conflicting delivered reply citation");
        }
    }
    if action.action == "merge" {
        if action.merge_document_ids.is_empty() {
            anyhow::bail!("merge requires at least one other memory");
        }
        let mut unique = BTreeSet::new();
        for target in &action.merge_document_ids {
            if *target == outcome.document_id || !unique.insert(*target) {
                anyhow::bail!(
                    "merge targets must be distinct from each other and the retained memory"
                );
            }
            merge_identical(transaction, *target, outcome.document_id, run_id)?;
        }
    }
    Ok(
        json!({"action":action.action,"document_id":outcome.document_id,"distill_action":outcome.action,"superseded_document_id":outcome.superseded_document_id,"merged_document_ids":action.merge_document_ids}),
    )
}

fn merge_identical(
    transaction: &Transaction<'_>,
    previous: i64,
    retained: i64,
    run_id: &str,
) -> Result<()> {
    let old_key: String = transaction.query_row(
        "SELECT canonical_key FROM memory_items WHERE document_id=?1",
        [previous],
        |row| row.get(0),
    )?;
    // Identical text does not make its confirmation dates, expiry or review
    // status interchangeable. Preserve the newest source confirmation and any
    // existing expiry; a duplicate key must not revive a temporary observation.
    transaction.execute(
        "UPDATE memory_items SET
           valid_until_ms = CASE
             WHEN valid_until_ms IS NULL THEN (SELECT valid_until_ms FROM memory_items WHERE document_id=?1)
             WHEN (SELECT coalesce(last_confirmed_at_ms,0) FROM memory_items WHERE document_id=?1)>coalesce(last_confirmed_at_ms,0)
               THEN coalesce((SELECT valid_until_ms FROM memory_items WHERE document_id=?1),valid_until_ms)
             ELSE valid_until_ms END,
           observed_at_ms = min(coalesce(observed_at_ms,(SELECT observed_at_ms FROM memory_items WHERE document_id=?1)),
               coalesce((SELECT observed_at_ms FROM memory_items WHERE document_id=?1),observed_at_ms)),
           last_confirmed_at_ms = max(coalesce(last_confirmed_at_ms,0),(SELECT coalesce(last_confirmed_at_ms,0) FROM memory_items WHERE document_id=?1)),
           importance = max(importance,(SELECT importance FROM memory_items WHERE document_id=?1)),
           confidence = max(confidence,(SELECT confidence FROM memory_items WHERE document_id=?1)),
           pinned = max(pinned,(SELECT pinned FROM memory_items WHERE document_id=?1))
         WHERE document_id=?2",
        params![previous,retained],
    )?;
    // Keep the original review immutable while carrying the unresolved conflict
    // onto the retained identity. A future supersession gets a distinct head.
    transaction.execute(
        "INSERT INTO learning_reviews(run_id,document_id,scope,canonical_key,reason_hash,reason,evidence_ids_json,created_at_ms)
         SELECT ?3,?2,r.scope,(SELECT canonical_key FROM memory_items WHERE document_id=?2),r.reason_hash,r.reason,r.evidence_ids_json,?4
         FROM learning_reviews r
         WHERE (r.document_id=?1 OR (r.document_id IS NULL AND r.canonical_key=?5
                AND r.scope=(SELECT scope FROM documents WHERE id=?1)))
           AND NOT EXISTS(SELECT 1 FROM learning_reviews retained_review WHERE retained_review.document_id=?2
                AND retained_review.reason_hash=r.reason_hash AND retained_review.evidence_ids_json=r.evidence_ids_json)",
        params![previous,retained,run_id,now_ms(),old_key],
    )?;
    transaction.execute(
        "INSERT INTO memory_citations(memory_document_id,evidence_session_id,evidence_document_id,start_byte,end_byte,start_line,end_line,quote,created_at_ms,prior_reply)
         SELECT ?2,evidence_session_id,evidence_document_id,start_byte,end_byte,start_line,end_line,quote,created_at_ms,prior_reply FROM memory_citations WHERE memory_document_id=?1
         ON CONFLICT(memory_document_id,evidence_session_id,start_byte,end_byte) DO UPDATE SET prior_reply=coalesce(memory_citations.prior_reply,excluded.prior_reply)",
        params![previous,retained],
    )?;
    transaction.execute("DELETE FROM memory_heads WHERE document_id=?1", [previous])?;
    transaction.execute(
        "UPDATE memory_items SET superseded_by=?2,valid_until_ms=CASE
           WHEN valid_until_ms IS NULL THEN ?3 ELSE min(valid_until_ms,?3) END WHERE document_id=?1",
        params![previous, retained, now_ms()],
    )?;
    transaction.execute(
        "INSERT INTO memory_aliases(scope,canonical_key,document_id,created_at_ms)
         SELECT scope,?1,?2,?3 FROM documents WHERE id=?2
         ON CONFLICT(scope,canonical_key) DO UPDATE SET document_id=excluded.document_id",
        params![old_key, retained, now_ms()],
    )?;
    transaction.execute(
        "UPDATE memory_aliases SET document_id=?2 WHERE document_id=?1",
        params![previous, retained],
    )?;
    transaction.execute(
        "DELETE FROM chunk_fts WHERE rowid IN (SELECT id FROM chunks WHERE document_id=?1)",
        [previous],
    )?;
    transaction.execute(
        "DELETE FROM chunk_vectors WHERE rowid IN (SELECT id FROM chunks WHERE document_id=?1)",
        [previous],
    )?;
    transaction.execute("DELETE FROM embedding_queue WHERE chunk_id IN (SELECT id FROM chunks WHERE document_id=?1)",[previous])?;
    transaction.execute(
        "UPDATE chunks SET embedding_model=NULL,embedded_at_ms=NULL WHERE document_id=?1",
        [previous],
    )?;
    sync_memory_indexes(transaction, retained)?;
    Ok(())
}

fn validate_identifier(value: &str, label: &str, max: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max
        || !value
            .chars()
            .all(|c| c.is_alphanumeric() || ":._-/".contains(c))
    {
        anyhow::bail!("invalid {label}");
    }
    Ok(())
}

fn validate_metadata(metadata: &LearningMetadata) -> Result<()> {
    validate_identifier(&metadata.model, "model metadata", 128)?;
    if !matches!(
        metadata.reasoning.as_str(),
        "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
    ) || metadata.prompt_hash.len() != 64
        || !metadata.prompt_hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        anyhow::bail!("invalid reasoning or prompt hash metadata");
    }
    if let Some(execution) = &metadata.execution {
        validate_identifier(&execution.requested.provider, "requested provider", 64)?;
        validate_identifier(&execution.requested.model, "requested model", 128)?;
        let expected = format!(
            "{}/{}",
            execution.requested.provider, execution.requested.model
        );
        let observed = &execution.observed;
        let identity = match (observed.provider.is_some(), observed.model.is_some()) {
            (true, true) => "verified",
            (false, false) => "unknown",
            _ => "partial",
        };
        if expected != metadata.model
            || execution.requested.provider.contains('/')
            || execution.requested.reasoning != metadata.reasoning
            || execution.identity != identity
            || observed
                .provider
                .as_ref()
                .is_some_and(|v| v != &execution.requested.provider)
            || observed
                .model
                .as_ref()
                .is_some_and(|v| v != &execution.requested.model)
            || observed.fallback_attempts.is_some_and(|v| v != 0)
            || observed
                .backend
                .as_deref()
                .is_some_and(|v| !matches!(v, "openclaw" | "codex" | "claude"))
            || observed.reasoning.as_deref().is_some_and(|v| {
                !matches!(
                    v,
                    "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
                )
            })
        {
            anyhow::bail!("invalid model execution metadata");
        }
    }
    Ok(())
}

// Exact literal provenance is mechanical. Interpreting references, negation and
// uncertainty across the cited turns belongs to the learning model.
fn numeric_literals(value: &str) -> BTreeSet<String> {
    use regex::Regex;
    use std::sync::LazyLock;
    static NUMBERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[+\-−]?(?:[0-9]+(?:[.,:/+\-−][0-9]+)*|\.[0-9]+)(?:e[+\-−]?[0-9]+)?").unwrap()
    });
    static GROUPED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[+-]?[1-9][0-9]{0,2}(?:,[0-9]{3})+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?$").unwrap()
    });
    // Preserve signs, versions, dates and large integers without floating-point conversion.
    NUMBERS
        .find_iter(&value.to_ascii_lowercase())
        .map(|found| {
            let token = found.as_str().replace('−', "-");
            if GROUPED.is_match(&token) {
                token.replace(',', "")
            } else {
                token
            }
        })
        .collect()
}
