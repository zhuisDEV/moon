//! Export current relationship judgements and their reviewed original evidence.
#[cfg(test)]
mod tests;
mod weekly;

use crate::chunking::sha256_hex;
use crate::relationships::{Endpoint, citation, endpoint, review::pair_hash};
use anyhow::Result;
use rusqlite::{Transaction, params};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

struct Records<'a, 'conn> {
    tx: &'a Transaction<'conn>,
    scope: &'a str,
    exported: &'a BTreeSet<String>,
    cache: BTreeMap<i64, Option<Rc<Endpoint>>>,
}

impl Records<'_, '_> {
    // Require every model-visible original to be in this same offline slice.
    // The existence of a source row or matching scope string is insufficient.
    fn get(&mut self, doc: i64) -> Result<Option<Rc<Endpoint>>> {
        if let Some(cached) = self.cache.get(&doc) {
            return Ok(cached.clone());
        }
        let record = endpoint(self.tx, doc)?
            .filter(|e| {
                e.scope == self.scope
                    && self.exported.contains(&e.reference)
                    && e.originals
                        .iter()
                        .all(|o| self.exported.contains(&o.reference))
            })
            .map(Rc::new);
        self.cache.insert(doc, record.clone());
        Ok(record)
    }
}

pub(super) fn collect(
    tx: &Transaction<'_>,
    scope: &str,
    exported: &BTreeSet<String>,
) -> Result<Vec<Value>> {
    let mut records = Records {
        tx,
        scope,
        exported,
        cache: BTreeMap::new(),
    };
    let mut output = Vec::new();
    let linked = reviews(&mut records, &mut output)?;
    let mut edges = tx.prepare("SELECT e.from_id,e.to_id,e.from_revision,e.to_revision,e.kind,e.basis,
        e.disposition,e.from_reference,e.from_start,e.from_end,e.to_reference,e.to_start,e.to_end
        FROM vault_relationships e JOIN documents a ON a.id=e.from_id JOIN documents b ON b.id=e.to_id
        WHERE a.scope=?1 AND b.scope=?1 ORDER BY e.from_id,e.to_id")?;
    let mut rows = edges.query([scope])?;
    while let Some(row) = rows.next()? {
        let (a, b) = (row.get::<_, i64>(0)?, row.get::<_, i64>(1)?);
        let (Some(from), Some(to)) = (records.get(a)?, records.get(b)?) else {
            continue;
        };
        if from.revision != row.get::<_, String>(2)? || to.revision != row.get::<_, String>(3)? {
            continue;
        }
        let (left_start, left_end, right_start, right_end) =
            (row.get(8)?, row.get(9)?, row.get(11)?, row.get(12)?);
        let (Some(l), Some(r)) = (
            citation(&from, row.get(7)?, left_start, left_end),
            citation(&to, row.get(10)?, right_start, right_end),
        ) else {
            continue;
        };
        let mut refs = BTreeSet::from([&from.reference, &to.reference, &l.reference, &r.reference]);
        let review = linked.get(&(a.min(b), a.max(b)));
        if let Some(id) = review {
            refs.insert(id);
        }
        // An unordered pair has one judgement. The ID is scoped to the
        // exported endpoint references, independent of link direction.
        let mut ids = [&from.reference, &to.reference];
        ids.sort_unstable();
        let id = sha256_hex(&serde_json::to_string(&ids)?);
        output.push(json!({"kind":"relationship","id":format!("moon:relationship:{id}"),
            "from":from.reference,"to":to.reference,"relation":row.get::<_,String>(4)?,
            "basis":row.get::<_,String>(5)?,"disposition":row.get::<_,String>(6)?,"review":review,
            "citations":[{"original":l.reference,"quote":l.quote,"start_byte":left_start,"end_byte":left_end},
                         {"original":r.reference,"quote":r.quote,"start_byte":right_start,"end_byte":right_end}],
            "references":refs}));
    }
    weekly::append(&mut records, &mut output)?;
    Ok(output)
}

fn reviews(
    records: &mut Records<'_, '_>,
    output: &mut Vec<Value>,
) -> Result<BTreeMap<(i64, i64), String>> {
    let tx = records.tx;
    let mut jobs=tx.prepare("SELECT j.id,j.left_id,j.right_id,j.state,j.snapshot_hash,j.proposal_hash
        FROM relationship_jobs j JOIN documents a ON a.id=j.left_id JOIN documents b ON b.id=j.right_id
        WHERE a.scope=?1 AND b.scope=?1 AND EXISTS(SELECT 1 FROM relationship_receipts r WHERE r.job_id=j.id)
        ORDER BY j.id")?;
    let mut receipts = tx.prepare_cached(
        "SELECT command,outcome,reason,at_ms,input_hash FROM relationship_receipts
        WHERE job_id=?1 ORDER BY at_ms,rowid",
    )?;
    let mut rows = jobs.query([records.scope])?;
    let mut linked = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let (job, a, b, state, hash): (i64, i64, i64, String, String) = (
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
        );
        let (Some(left), Some(right)) = (records.get(a)?, records.get(b)?) else {
            continue;
        };
        if pair_hash(&left.revision, &right.revision)? != hash {
            continue;
        }
        let id = format!("moon:relationship-review:{hash}");
        let attempts = receipts
            .query_map([job], |r| {
                Ok(json!({"phase":r.get::<_,String>(0)?,
            "outcome":r.get::<_,String>(1)?,"reason":r.get::<_,Option<String>>(2)?,
            "at_ms":r.get::<_,i64>(3)?,"input_sha256":r.get::<_,String>(4)?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if state == "linked" && attempts.iter().any(|r| r["outcome"] == "linked") {
            linked.insert((a, b), id.clone());
        }
        output.push(json!({"kind":"relationship_review","id":id,"state":state,
            "snapshot_sha256":hash,"proposal_sha256":row.get::<_,Option<String>>(5)?,
            "left":left.reference,"right":right.reference,"attempts":attempts,
            "references":[left.reference,right.reference]}));
    }
    Ok(linked)
}
