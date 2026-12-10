use super::*;
use rusqlite::Connection;

/// Register exactly the documents and original source lineages visible to this
/// batch. Frozen identifiers permit targeted erasure even after withdrawal.
pub(super) fn bind(tx: &Transaction<'_>, batch: i64, snap: &Snapshot) -> Result<()> {
    let mut docs = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for record in &snap.records {
        docs.insert(record.doc_id);
        for original in &record.originals {
            if original.reference.starts_with("moon:source:") {
                sources.insert(original.origin.clone());
            } else if let Some(citation) = original.reference.strip_prefix("moon:citation:") {
                let evidence: i64 = tx.query_row(
                    "SELECT evidence_document_id FROM memory_citations WHERE id=?1",
                    [citation.parse::<i64>()?],
                    |r| r.get(0),
                )?;
                docs.insert(evidence);
            }
        }
    }
    for topic in &snap.topics {
        docs.insert(
            topic["document_id"]
                .as_i64()
                .context("weekly topic missing identity")?,
        );
    }
    for doc in docs {
        tx.execute(
            "INSERT INTO weekly_batch_documents(batch_id,document_id) VALUES(?1,?2)",
            params![batch, doc],
        )?;
        // Includes all inherited inputs, even when a retained interpretation
        // quoted fewer of them in its displayed blocks.
        tx.execute("INSERT OR IGNORE INTO weekly_batch_sources(batch_id,source_id)
            SELECT ?1,d.input_id FROM topic_revisions r JOIN topic_dependencies d ON d.job_id=r.job_id
            WHERE r.document_id=?2 AND d.kind='source'",params![batch,doc])?;
    }
    for source in sources {
        tx.execute(
            "INSERT OR IGNORE INTO weekly_batch_sources VALUES(?1,?2)",
            params![batch, source],
        )?;
    }
    for category in &snap.categories {
        tx.execute(
            "INSERT OR IGNORE INTO weekly_batch_sources
            SELECT ?1,source_id FROM weekly_category_origins WHERE category_id=?2 AND revision=?3",
            params![
                batch,
                category["reference"]
                    .as_str()
                    .context("missing category identity")?,
                category["revision"]
                    .as_i64()
                    .context("missing category revision")?
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn purge_source(tx: &Transaction<'_>, source: &str) -> Result<()> {
    tx.execute(
        "UPDATE weekly_attempts SET status='expired' WHERE status='leased' AND batch_id IN
        (SELECT batch_id FROM weekly_batch_sources WHERE source_id=?1)",
        [source],
    )?;
    tx.execute("UPDATE weekly_batches SET state='stale',proposal_json=NULL WHERE state IN ('propose','review') AND id IN
        (SELECT batch_id FROM weekly_batch_sources WHERE source_id=?1)",[source])?;
    Ok(())
}

pub(crate) fn source_delete_impact(conn: &Connection, source: &str) -> Result<Value> {
    let mut batches=conn.prepare("SELECT b.id,b.state,b.snapshot_hash,b.proposal_hash FROM weekly_batches b
       JOIN weekly_batch_sources s ON s.batch_id=b.id WHERE s.source_id=?1 AND b.state IN ('propose','review') ORDER BY b.id")?;
    let batches = batches
        .query_map([source], |r| {
            Ok(
                json!({"batch_id":r.get::<_,i64>(0)?,"state":r.get::<_,String>(1)?,
        "snapshot_hash":r.get::<_,String>(2)?,"proposal_hash":r.get::<_,Option<String>>(3)?}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut categories = conn.prepare(
        "SELECT o.category_id,o.revision FROM weekly_category_origins o
       JOIN weekly_category_revisions r ON r.category_id=o.category_id AND r.revision=o.revision
       WHERE o.source_id=?1 AND r.name IS NOT NULL ORDER BY o.category_id,o.revision",
    )?;
    let categories = categories
        .query_map([source], |r| {
            Ok(json!({"category_id":r.get::<_,String>(0)?,"revision":r.get::<_,i64>(1)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"pending_batches":batches,"category_revisions":categories}))
}

/// Catch cross-operation invalidation in either order. New category premises
/// and topic dependency closures must still be current at the end of the set.
pub(super) fn verify_changes(
    tx: &Transaction<'_>,
    category_mark: i64,
    topic_mark: i64,
) -> Result<()> {
    let valid: bool = tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM topic_revisions r WHERE r.rowid>?1
        AND NOT EXISTS(SELECT 1 FROM topic_valid_documents v WHERE v.document_id=r.document_id))",
        [topic_mark],
        |r| r.get(0),
    )?;
    ensure!(valid, "weekly changes invalidate a new topic revision");
    let mut stmt=tx.prepare("SELECT DISTINCT m.document_id,m.endpoint_revision FROM weekly_category_revisions r
        JOIN weekly_category_members m ON m.category_id=r.category_id AND m.revision=r.revision WHERE r.rowid>?1")?;
    for member in stmt.query_map([category_mark], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })? {
        let (id, expected) = member?;
        ensure!(
            endpoint(tx, id)?.is_some_and(|e| e.revision == expected),
            "weekly changes invalidate a new category revision"
        );
    }
    Ok(())
}
