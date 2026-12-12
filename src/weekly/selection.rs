use super::*;
use crate::relationships::current_neighbours;

// Reserve space for independent source/topic originals and category mappings.
// Never truncate a quotation: omit whole records and leave unvisited work queued.
const RECORD_BYTES: usize = 64 * 1024;
const RECORD_LIMIT: usize = 64;

// A scope label cannot grant a source compiler access to a chat or
// publication. Weekly organisation only combines records with the same authority.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Publication,
    AdmittedMemory,
    SourceLibrary,
}
fn family(record: &Endpoint) -> Option<Family> {
    match record.kind.as_str() {
        "publication" => Some(Family::Publication),
        "memory" => Some(Family::AdmittedMemory),
        "source_claim" | "topic_summary" => Some(Family::SourceLibrary),
        _ => None,
    }
}

fn sorted_records(tx: &Transaction<'_>, scope: &str, ids: &[i64]) -> Result<Option<Vec<Endpoint>>> {
    let mut records = Vec::with_capacity(ids.len());
    let mut expected = None;
    for &id in ids {
        let Some(e) = endpoint(tx, id)? else {
            return Ok(None);
        };
        let Some(actual) = family(&e) else {
            return Ok(None);
        };
        if e.scope != scope || expected.is_some_and(|f| f != actual) {
            return Ok(None);
        }
        expected = Some(actual);
        records.push(e);
    }
    Ok(Some(records))
}

fn assemble(
    tx: &Transaction<'_>,
    scope: &str,
    records: Vec<Endpoint>,
    date: &str,
    deferred: &mut super::sizes::SizeDeferrals,
) -> Result<Snapshot> {
    let categories = categories::snapshot(tx, scope, &records, date)?;
    let topics = topics::snapshot(tx, scope, &records, &mut deferred.topics)?;
    let mut packet = Snapshot {
        scope: scope.to_string(),
        records,
        categories: vec![],
        topics: vec![],
    };
    // Keep complete originals of each offered topic and the full membership of
    // each offered category. An action may only address objects actually shown.
    for value in topics {
        packet.topics.push(value);
        if serde_json::to_vec(&packet)?.len() > MAX_SNAPSHOT_BYTES {
            let omitted = packet.topics.pop().expect("just pushed");
            deferred.topics.insert(
                omitted["document_id"]
                    .as_i64()
                    .context("missing weekly topic identity")?,
            );
        }
    }
    for value in categories {
        packet.categories.push(value);
        if serde_json::to_vec(&packet)?.len() > MAX_SNAPSHOT_BYTES {
            let omitted = packet.categories.pop().expect("just pushed");
            deferred.categories.insert((
                omitted["reference"]
                    .as_str()
                    .context("missing weekly category identity")?
                    .to_owned(),
                omitted["revision"]
                    .as_i64()
                    .context("missing weekly category revision")?,
            ));
        }
    }
    Ok(packet)
}

pub(super) fn snapshot(
    tx: &Transaction<'_>,
    scope: &str,
    ids: &[i64],
    date: &str,
) -> Result<Option<Snapshot>> {
    let Some(records) = sorted_records(tx, scope, ids)? else {
        return Ok(None);
    };
    Ok(Some(assemble(
        tx,
        scope,
        records,
        date,
        &mut Default::default(),
    )?))
}

pub(super) fn visit(tx: &Transaction<'_>, id: i64, date: &str, cutoff: i64) -> Result<()> {
    tx.execute(
        "UPDATE weekly_seen SET last_occurrence=max(last_occurrence,?2),
       dirty=CASE WHEN available_ms<=?3 THEN 0 ELSE dirty END WHERE document_id=?1",
        params![id, date, cutoff],
    )?;
    Ok(())
}

fn shortlist(
    tx: &Transaction<'_>,
    scope: Option<&str>,
    date: &str,
    cutoff: i64,
    cold: bool,
    count: usize,
) -> Result<Vec<(i64, String)>> {
    // The indexed rotation also revisits valid but unchanged records. Eligibility
    // is decided by the live endpoint loader; a stale row never supplies wording.
    let scope_filter = if scope.is_some() {
        "AND scope=?4"
    } else {
        "AND ?4 IS NULL"
    };
    let mut stmt = tx.prepare_cached(&format!(
        "SELECT document_id,scope FROM weekly_seen
        WHERE dirty=?5 AND last_occurrence<?1 AND available_ms<=?2 {scope_filter}
        ORDER BY last_occurrence,available_ms,document_id LIMIT ?3"
    ))?;
    let mut found = Vec::new();
    for dirty in [!cold, cold] {
        let remaining = count - found.len();
        if remaining == 0 {
            break;
        }
        let rows = stmt.query_map(params![date, cutoff, remaining as i64, scope, dirty], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        for row in rows {
            found.push(row?);
        }
    }
    Ok(found)
}

fn load_anchor(
    tx: &Transaction<'_>,
    limits: Limits,
    date: &str,
    cold: bool,
) -> Result<Option<Endpoint>> {
    for (id, _) in shortlist(tx, None, date, limits.cutoff, cold, 32)? {
        if let Some(e) = endpoint(tx, id)? {
            return Ok(Some(e));
        }
        visit(tx, id, date, limits.cutoff)?;
    }
    Ok(None)
}

struct Collection {
    scope: String,
    family: Family,
    records: Vec<Endpoint>,
    seen: BTreeSet<i64>,
    bytes: usize,
}

enum GroupAdmission {
    Added,
    Skipped,
    TooLarge,
}

impl Collection {
    fn gather_categories(
        &mut self,
        tx: &Transaction<'_>,
        anchors: &[i64],
        date: &str,
        deferred: &mut super::sizes::SizeDeferrals,
    ) -> Result<()> {
        for group in categories::matching_groups(tx, &self.scope, anchors, date)? {
            let missing: BTreeSet<_> = group
                .premises
                .into_iter()
                .filter(|id| !self.seen.contains(id))
                .collect();
            let members = missing.into_iter().map(|id| endpoint(tx, id));
            if matches!(self.insert_group(members)?, GroupAdmission::TooLarge) {
                deferred.categories.insert((group.id, group.revision));
            }
        }
        Ok(())
    }

    fn insert(&mut self, record: Endpoint) -> Result<bool> {
        if self.seen.contains(&record.doc_id) {
            return Ok(false);
        }
        Ok(matches!(
            self.insert_group(std::iter::once(Ok(Some(record))))?,
            GroupAdmission::Added
        ))
    }

    fn insert_group(
        &mut self,
        members: impl ExactSizeIterator<Item = Result<Option<Endpoint>>>,
    ) -> Result<GroupAdmission> {
        // Stage every missing premise. A large or withdrawn group cannot
        // spend the packet budget on a prefix and mask the next valid group.
        if members.len() == 0 {
            return Ok(GroupAdmission::Skipped);
        }
        let mut records = Vec::new();
        let mut bytes = self.bytes;
        let mut oversized = self.records.len() + members.len() > RECORD_LIMIT;
        for member in members {
            let Some(record) = member? else {
                return Ok(GroupAdmission::Skipped);
            };
            if record.scope != self.scope || family(&record) != Some(self.family) {
                return Ok(GroupAdmission::Skipped);
            }
            if !oversized {
                bytes += serde_json::to_vec(&record)?.len();
                oversized = bytes > RECORD_BYTES;
                if !oversized {
                    records.push(record);
                }
            }
        }
        if oversized {
            return Ok(GroupAdmission::TooLarge);
        }
        self.bytes = bytes;
        self.seen.extend(records.iter().map(|r| r.doc_id));
        self.records.extend(records);
        Ok(GroupAdmission::Added)
    }
}

pub(super) fn new_batch(
    tx: &Transaction<'_>,
    date: &str,
    limits: Limits,
    used: usize,
) -> Result<Option<(Batch, Snapshot)>> {
    // Count admitted batches across dates, not just configured slots. A one-
    // call weekly budget can be exhausted before its nominal last batch.
    let ordinal: i64 = tx.query_row(
        "SELECT coalesce(max(id),0)+1 FROM weekly_batches",
        [],
        |r| r.get(0),
    )?;
    let cold = ordinal % 4 == 0 || (limits.batches > 1 && used + 1 == limits.batches);
    let Some(anchor) = load_anchor(tx, limits, date, cold)? else {
        return Ok(None);
    };
    let id = anchor.doc_id;
    let scope = anchor.scope.clone();
    let mut collection = Collection {
        family: family(&anchor).context("unexpected weekly record authority")?,
        bytes: serde_json::to_vec(&anchor)?.len(),
        scope: scope.clone(),
        records: vec![anchor],
        seen: BTreeSet::from([id]),
    };
    // Load the changed anchor's existing category and its original premises
    // before unrelated samples spend the byte budget. A partial category is
    // never editable. Context members do not consume the anchor selection quota.
    let mut deferred = super::sizes::SizeDeferrals::default();
    collection.gather_categories(tx, &[id], date, &mut deferred)?;
    let mut anchors = vec![id];
    let neighbour_slots = limits.size / 3;
    if neighbour_slots > 0 {
        // A category may already have added some peers as context. Use the
        // validated endpoint directly and count only newly admitted neighbours.
        let sample = neighbour_slots + collection.records.len() - 1;
        for (peer, _) in current_neighbours(tx, &collection.records[0], sample)? {
            let peer_id = peer.doc_id;
            if collection.insert(peer)? {
                anchors.push(peer_id);
                if anchors.len() == neighbour_slots + 1 {
                    break;
                }
            }
        }
    }
    let reserve = usize::from(limits.size >= 4);
    for older in [false, true] {
        let target = if older {
            limits.size
        } else {
            limits.size - reserve
        };
        for (peer, _) in shortlist(
            tx,
            Some(&scope),
            date,
            limits.cutoff,
            older,
            limits.size * 2,
        )? {
            if anchors.len() >= target {
                break;
            }
            if !collection.seen.contains(&peer)
                && let Some(record) = endpoint(tx, peer)?
                && collection.insert(record)?
            {
                anchors.push(peer);
            }
        }
    }
    collection.gather_categories(tx, &anchors, date, &mut deferred)?;
    collection.records.sort_by_key(|e| e.doc_id);
    let ids = collection
        .records
        .iter()
        .map(|r| r.doc_id)
        .collect::<Vec<_>>();
    let snap = assemble(tx, &scope, collection.records, date, &mut deferred)?;
    deferred.record(tx, date, &snap)?;
    let hash = digest(&snap)?;
    tx.execute("INSERT INTO weekly_batches(scope,documents_json,snapshot_hash,state) VALUES(?1,?2,?3,'propose')",
        params![scope,serde_json::to_string(&ids)?,hash])?;
    let batch = load_batch(tx, tx.last_insert_rowid())?;
    super::proof::bind(tx, batch.id, &snap)?;
    for id in ids {
        visit(tx, id, date, limits.cutoff)?;
    }
    Ok(Some((batch, snap)))
}
