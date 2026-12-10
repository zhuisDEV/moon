use super::*;

#[derive(Default)]
pub(super) struct SizeDeferrals {
    pub topics: BTreeSet<i64>,
    pub categories: BTreeSet<(String, i64)>,
}

impl SizeDeferrals {
    pub fn record(&self, tx: &Transaction<'_>, date: &str, packet: &Snapshot) -> Result<()> {
        let mut topics = tx.prepare_cached(
            "INSERT INTO weekly_topic_sizes(document_id,occurrence,offered) VALUES(?1,?2,?3)
             ON CONFLICT(document_id) DO UPDATE SET occurrence=excluded.occurrence,
             offered=CASE WHEN occurrence=excluded.occurrence THEN max(offered,excluded.offered)
                          ELSE excluded.offered END WHERE occurrence<=excluded.occurrence",
        )?;
        for doc in &self.topics {
            topics.execute(params![doc, date, false])?;
        }
        for topic in &packet.topics {
            let doc = topic["document_id"]
                .as_i64()
                .context("missing weekly topic identity")?;
            topics.execute(params![doc, date, true])?;
        }
        let mut categories = tx.prepare_cached(
            "INSERT INTO weekly_category_sizes(category_id,revision,occurrence,offered) VALUES(?1,?2,?3,?4)
             ON CONFLICT(category_id,revision) DO UPDATE SET occurrence=excluded.occurrence,
             offered=CASE WHEN occurrence=excluded.occurrence THEN max(offered,excluded.offered)
                          ELSE excluded.offered END WHERE occurrence<=excluded.occurrence",
        )?;
        for (id, rev) in &self.categories {
            categories.execute(params![id, rev, date, false])?;
        }
        for category in &packet.categories {
            let id = category["reference"]
                .as_str()
                .context("missing weekly category identity")?;
            let rev = category["revision"]
                .as_i64()
                .context("missing weekly category revision")?;
            categories.execute(params![id, rev, date, true])?;
        }
        Ok(())
    }
}
