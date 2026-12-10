use super::*;

fn version_id(category: &str, revision: i64) -> String {
    format!("{category}:{revision}")
}

pub(super) fn append(records: &mut Records<'_, '_>, output: &mut Vec<Value>) -> Result<()> {
    let tx = records.tx;
    let mut categories = tx.prepare(
        "SELECT c.id,r.revision,r.name,r.reason,r.action,r.created_at_ms,c.active,c.revision
        FROM weekly_categories c JOIN weekly_category_revisions r ON r.category_id=c.id
        WHERE c.scope=?1 AND r.name IS NOT NULL ORDER BY c.id,r.revision",
    )?;
    let mut rows = categories.query([records.scope])?;
    let mut revisions = BTreeMap::new();
    let mut premises = tx.prepare_cached(
        "SELECT document_id,endpoint_revision,is_member
        FROM weekly_category_members WHERE category_id=?1 AND revision=?2 ORDER BY document_id",
    )?;
    while let Some(row) = rows.next()? {
        let (category, rev, head): (String, i64, i64) = (row.get(0)?, row.get(1)?, row.get(7)?);
        let mut inputs = premises.query(params![category, rev])?;
        let mut members = Vec::new();
        let mut context = Vec::new();
        let mut refs = BTreeSet::new();
        let mut allowed = true;
        while let Some(p) = inputs.next()? {
            let target = records.get(p.get(0)?)?;
            let expected: String = p.get(1)?;
            let Some(e) = target.filter(|e| e.revision == expected) else {
                allowed = false;
                break;
            };
            let originals = e
                .originals
                .iter()
                .map(|o| o.reference.clone())
                .collect::<Vec<_>>();
            if p.get::<_, bool>(2)? {
                members.push(e.reference.clone());
            }
            refs.insert(e.reference.clone());
            refs.extend(originals.iter().cloned());
            context.push(
                json!({"record":e.reference,"endpoint_sha256":e.revision,"originals":originals}),
            );
        }
        if !allowed || members.is_empty() {
            continue;
        }
        let id = version_id(&category, rev);
        let mut previous = None;
        if rev > 1 {
            let prior = version_id(&category, rev - 1);
            if revisions.contains_key(&prior) {
                refs.insert(prior.clone());
                previous = Some(prior);
            }
        }
        revisions.insert(
            id.clone(),
            json!({"kind":"category_revision","id":id,"category_reference":category,
            "revision":rev,"name":row.get::<_,String>(2)?,"reason":row.get::<_,String>(3)?,
            "action":row.get::<_,String>(4)?,"at_ms":row.get::<_,i64>(5)?,
            "current":row.get::<_,bool>(6)? && rev==head,"members":members,
            "context":context,"previous_revision":previous,"successors":[],"review":null,"references":refs}),
        );
    }
    let mut redirects = tx.prepare(
        "SELECT a.id,a.revision,b.id FROM weekly_category_redirects d
        JOIN weekly_categories a ON a.id=d.old_id JOIN weekly_categories b ON b.id=d.new_id
        WHERE a.scope=?1 AND b.scope=?1 ORDER BY a.id,b.id",
    )?;
    let mut rows = redirects.query([records.scope])?;
    while let Some(row) = rows.next()? {
        let old = version_id(&row.get::<_, String>(0)?, row.get(1)?);
        // A redirect was created with revision 1, even if a child was renamed later.
        let next = version_id(&row.get::<_, String>(2)?, 1);
        if revisions.contains_key(&next)
            && let Some(record) = revisions.get_mut(&old)
        {
            record["successors"]
                .as_array_mut()
                .unwrap()
                .push(json!(next));
            record["references"]
                .as_array_mut()
                .unwrap()
                .push(json!(next));
        }
    }
    receipts(records, &mut revisions, output)?;
    output.extend(revisions.into_values());
    Ok(())
}

fn receipts(
    records: &Records<'_, '_>,
    revisions: &mut BTreeMap<String, Value>,
    output: &mut Vec<Value>,
) -> Result<()> {
    let tx = records.tx;
    let mut reviews = tx.prepare(
        "SELECT id,snapshot_hash,proposal_hash,audit_effect_count FROM weekly_batches
        WHERE scope=?1 AND state='applied' AND audit_effect_count IS NOT NULL ORDER BY id",
    )?;
    let mut changes=tx.prepare_cached("SELECT category_id||':'||revision FROM weekly_category_revisions WHERE review_batch_id=?1
        UNION ALL SELECT 'moon:topic:'||revision_id FROM weekly_topic_revisions WHERE review_batch_id=?1 ORDER BY 1")?;
    let mut attempts = tx.prepare_cached(
        "SELECT occurrence,phase,status,outcome,input_hash FROM weekly_attempts
        WHERE batch_id=?1 ORDER BY rowid",
    )?;
    let mut rows = reviews.query([records.scope])?;
    while let Some(row) = rows.next()? {
        let batch: i64 = row.get(0)?;
        let effects = changes
            .query_map([batch], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if effects.len() != usize::try_from(row.get::<_, i64>(3)?)?
            || !effects
                .iter()
                .all(|id| revisions.contains_key(id) || records.exported.contains(id))
        {
            continue;
        }
        let history = attempts
            .query_map([batch], |r| {
                Ok(
                    json!({"occurrence":r.get::<_,String>(0)?,"phase":r.get::<_,String>(1)?,
            "status":r.get::<_,String>(2)?,"outcome":r.get::<_,Option<String>>(3)?,
            "input_sha256":r.get::<_,Option<String>>(4)?}),
                )
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let (snapshot, proposal): (String, String) = (row.get(1)?, row.get(2)?);
        let id = format!(
            "moon:weekly-review:{}",
            sha256_hex(&serde_json::to_string(&(batch, &snapshot, &proposal))?)
        );
        for effect in &effects {
            if let Some(r) = revisions.get_mut(effect) {
                r["review"] = json!(id);
                r["references"].as_array_mut().unwrap().push(json!(id));
            }
        }
        output.push(
            json!({"kind":"weekly_review","id":id,"state":"applied","snapshot_sha256":snapshot,
            "proposal_sha256":proposal,"attempts":history,"effects":effects,"references":effects}),
        );
    }
    Ok(())
}
