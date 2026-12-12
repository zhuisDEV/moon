//! Recoverable L1 extraction. A worker owns one short-lived lease. Its
//! validated claims, embedding jobs and completion receipt commit together.
use crate::chunking::sha256_hex;
use crate::memory::distill_in_transaction;
use crate::model::DistillInput;
use crate::store::{Store, now_ms, random_nonce};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct DistillBatchProposal {
    canonical_key: String,
    #[serde(default = "default_memory_kind")]
    kind: String,
    title: Option<String>,
    content: String,
    evidence_quote: String,
    #[serde(default = "default_importance")]
    importance: f64,
    #[serde(default = "default_confidence")]
    confidence: f64,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    supersedes_document_id: Option<i64>,
    #[serde(default)]
    valid_until_ms: Option<i64>,
    // Preserve receipt hashes for jobs created before the compact format.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    verbatim_replacement: bool,
}

fn default_memory_kind() -> String {
    "fact".to_string()
}

fn default_importance() -> f64 {
    0.5
}

fn default_confidence() -> f64 {
    1.0
}

impl DistillBatchProposal {
    pub fn into_input(self, scope: &str, session: &str) -> DistillInput {
        DistillInput {
            canonical_key: self.canonical_key,
            memory_kind: self.kind,
            scope: scope.to_owned(),
            title: self.title,
            content: self.content,
            importance: self.importance,
            confidence: self.confidence,
            pinned: self.pinned,
            evidence_session_id: session.to_owned(),
            evidence_quote: self.evidence_quote,
            supersedes: self.supersedes_document_id,
            valid_until_ms: self.valid_until_ms,
        }
    }
}

impl Store {
    pub fn l1_prepare(&mut self, session: Option<&str>, lease_ms: i64) -> Result<Value> {
        ensure!(
            (1_000..=3_720_000).contains(&lease_ms),
            "invalid L1 lease duration"
        );
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ms();
        let pending: Option<(i64, String)> = tx.query_row(
            "SELECT j.evidence_id,e.session_id FROM l1_intake_jobs j
             JOIN evidence_sessions e ON e.id=j.evidence_id JOIN documents d ON d.id=e.document_id AND d.active=1
             WHERE j.status IN ('pending','leased') AND j.available_at_ms<=?1 AND (?2 IS NULL OR e.session_id=?2)
             ORDER BY j.available_at_ms,j.evidence_id LIMIT 1",
            params![now, session], |r| Ok((r.get(0)?,r.get(1)?))
        ).optional()?;
        let Some((id, session_id)) = pending else {
            return Ok(json!({"status":"idle"}));
        };
        if !crate::learning::budget::claim(
            &tx,
            self.worker_budget,
            crate::learning::budget::Kind::Intake,
        )? {
            return Ok(crate::learning::budget::exhausted());
        }
        let token = random_nonce(&tx)?;
        let packet = tx.query_row(
            "SELECT d.scope,substr(d.body,7),a.sender,e.completed_at_ms,
                    CASE WHEN json_type(e.metadata_json,'$.session_key')='text' THEN json_extract(e.metadata_json,'$.session_key') END
             FROM evidence_sessions e JOIN documents d ON d.id=e.document_id
             JOIN evidence_admissions b ON b.evidence_id=e.id
             JOIN privacy_admissions a ON a.admission_key=b.admission_key WHERE e.id=?1 AND d.active=1",
            [id], |r| Ok(json!({"status":"prepared","session_id":session_id,"lease_token":token,
            "scope":r.get::<_,String>(0)?,"user_text":r.get::<_,String>(1)?,
            "verified_sender":r.get::<_,String>(2)?,"completed_at_ms":r.get::<_,i64>(3)?,
            "session_key":r.get::<_,Option<String>>(4)?}))
        )?;
        tx.execute(
            "UPDATE l1_intake_jobs SET status='leased',attempts=attempts+1,
                    lease_token=?2,available_at_ms=?3 WHERE evidence_id=?1",
            params![id, token, now + lease_ms],
        )?;
        tx.commit()?;
        Ok(packet)
    }

    pub fn l1_apply(
        &mut self,
        session: &str,
        token: &str,
        proposals: Vec<DistillBatchProposal>,
    ) -> Result<Value> {
        ensure!(proposals.len() <= 32, "L1 accepts at most 32 proposals");
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (id, scope, previous_result, expiry): (i64, String, Option<String>, i64) = tx
            .query_row(
                "SELECT j.evidence_id,d.scope,j.result_hash,j.available_at_ms FROM l1_intake_jobs j
             JOIN evidence_sessions e ON e.id=j.evidence_id JOIN documents d ON d.id=e.document_id
             WHERE e.session_id=?1 AND j.lease_token=?2 AND d.active=1",
                params![session, token],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("L1 lease is no longer current"))?;
        let hash = sha256_hex(&serde_json::to_string(&proposals)?);
        let receipt = json!({"status":"committed","distilled":proposals.len()});
        if let Some(previous) = previous_result {
            ensure!(
                previous == hash,
                "L1 job already committed a different result"
            );
            return Ok(receipt);
        }
        ensure!(expiry > now_ms(), "L1 lease is no longer current");
        let single = proposals.len() == 1;
        for prop in proposals {
            if prop.verbatim_replacement {
                // L2 can flag the same head while the L1 model is working.
                // Recheck the shortcut's narrower authority under this lock.
                ensure!(single && prop.kind=="fact" && prop.evidence_quote==prop.content &&
                    prop.valid_until_ms.is_none() && !prop.pinned && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM memory_heads h
                     JOIN memory_items m ON m.document_id=h.document_id
                     WHERE h.scope=?1 AND h.canonical_key=?2 AND h.document_id=?3
                       AND m.memory_kind='fact' AND m.valid_until_ms IS NULL
                       AND coalesce(m.last_confirmed_at_ms,m.observed_at_ms) IS NOT NULL
                       AND NOT EXISTS(SELECT 1 FROM learning_reviews r WHERE r.document_id=h.document_id
                           OR (r.document_id IS NULL AND r.scope=h.scope AND r.canonical_key=h.canonical_key)))",
                    params![scope,prop.canonical_key,prop.supersedes_document_id], |row| row.get::<_,bool>(0))?,
                    "replacement target requires full review");
            }
            distill_in_transaction(&tx, prop.into_input(&scope, session))?;
        }
        tx.execute(
            "UPDATE l1_intake_jobs SET status='committed',result_hash=?2
                    WHERE evidence_id=?1",
            params![id, hash],
        )?;
        tx.commit()?;
        Ok(receipt)
    }

    pub fn l1_fail(&mut self, session: &str, token: &str) -> Result<Value> {
        let now = now_ms();
        let changed = self.connection.execute(
            "UPDATE l1_intake_jobs SET status='pending',lease_token=NULL,
             available_at_ms=?3+min(300000,5000*(1 << min(6,attempts-1)))
             WHERE evidence_id=(SELECT id FROM evidence_sessions WHERE session_id=?1)
             AND status='leased' AND lease_token=?2 AND available_at_ms>?3",
            params![session, token, now],
        )?;
        ensure!(changed == 1, "L1 lease is no longer current");
        Ok(json!({"status":"retry"}))
    }

    pub(super) fn l1_status(&self) -> Result<Value> {
        let now = now_ms();
        Ok(self.connection.query_row(
            "SELECT count(*) FILTER (WHERE d.active=1 AND status IN ('pending','leased') AND available_at_ms<=?1),
                    count(*) FILTER (WHERE d.active=1 AND status='pending' AND available_at_ms>?1),
                    count(*) FILTER (WHERE d.active=1 AND status='leased' AND available_at_ms>?1),
                    count(*) FILTER (WHERE status='committed'),count(*) FILTER (WHERE status='reconciled'),
                    count(*) FILTER (WHERE d.active=0 AND status IN ('pending','leased'))
             FROM l1_intake_jobs j JOIN evidence_sessions e ON e.id=j.evidence_id JOIN documents d ON d.id=e.document_id",
            [now],|r|Ok(json!({"pending":r.get::<_,i64>(0)?,"retry_pending":r.get::<_,i64>(1)?,
                            "leased":r.get::<_,i64>(2)?,"committed":r.get::<_,i64>(3)?,"reconciled":r.get::<_,i64>(4)?,"unavailable":r.get::<_,i64>(5)?}))
        )?)
    }
}
