//! Evidence-bound category navigation. Categories group documents; they cannot
//! become evidence for a factual claim.
use crate::relationships::{Endpoint, endpoint};
use crate::store::{Store, now_ms, random_nonce};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAX_MEMBERS: usize = 16;
const MAX_CATEGORIES: usize = 16;
const MAX_PREMISES: usize = 64;
const MAX_PUBLIC_RESULTS: usize = 5;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    reference: String,
    revision: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    members: Vec<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Create {
        name: String,
        members: Vec<i64>,
    },
    Rename {
        category: Expected,
        name: String,
    },
    Merge {
        categories: Vec<Expected>,
        name: String,
    },
    Split {
        category: Expected,
        parts: Vec<Group>,
    },
}

#[derive(Clone)]
struct Premise {
    revision: String,
    originals: String,
    member: bool,
}

struct Version {
    id: String,
    revision: i64,
    name: String,
    evidence: BTreeMap<i64, Premise>,
}
impl Version {
    fn members(&self) -> BTreeSet<i64> {
        self.evidence
            .iter()
            .filter(|(_, p)| p.member)
            .map(|(id, _)| *id)
            .collect()
    }
    fn snapshot(&self) -> Value {
        json!({"reference":self.id,"name":self.name,"revision":self.revision,"members":self.members()})
    }
}

fn version(tx: &Transaction<'_>, scope: &str, id: &str, rev: i64) -> Result<Option<Version>> {
    let name:Option<String>=tx.query_row(
        "SELECT r.name FROM weekly_category_revisions r JOIN weekly_categories c ON c.id=r.category_id
         WHERE c.scope=?1 AND c.id=?2 AND r.revision=?3 AND r.name IS NOT NULL",
        params![scope,id,rev], |r| r.get(0)).optional()?;
    let Some(name) = name else { return Ok(None) };
    let mut stmt = tx.prepare_cached(
        "SELECT document_id,endpoint_revision,originals_json,is_member
        FROM weekly_category_members WHERE category_id=?1 AND revision=?2 ORDER BY document_id",
    )?;
    let evidence = stmt
        .query_map(params![id, rev], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                Premise {
                    revision: r.get(1)?,
                    originals: r.get(2)?,
                    member: r.get(3)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    if evidence.is_empty() || evidence.len() > MAX_PREMISES {
        return Ok(None);
    }
    Ok(Some(Version {
        id: id.into(),
        revision: rev,
        name,
        evidence,
    }))
}

fn lookup(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
// This key only nominates a nearby category for model comparison. Keeping
// the exact-scope index on the active table avoids a cross-vault text scan.
fn nomination_key(name: &str) -> Option<String> {
    let first = lookup(name)
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())?
        .chars()
        .take(4)
        .collect::<String>();
    Some(crate::chunking::sha256_hex(&first))
}

fn check_name(s: &str) -> Result<()> {
    ensure!(
        s.trim() == s
            && !s.is_empty()
            && s.len() <= 120
            && !s.chars().any(char::is_control)
            && crate::redaction::redact_text(s).count == 0,
        "invalid weekly category name"
    );
    Ok(())
}

enum Filter<'a> {
    Touching(&'a [i64]),
    Similar { prefix: &'a str, except: &'a str },
}

// Rotate IDs in stable, week-sized steps. Only the scoped indexes and decision
// metadata enter the ranking. The selected IDs bound original-document loads.
fn candidates(
    tx: &Transaction<'_>,
    scope: &str,
    filter: Filter<'_>,
    packet: Option<&str>,
    occurrence: &str,
    stride: usize,
    scan: usize,
) -> Result<Vec<(String, i64)>> {
    let (selector,input,except)=match filter {
        Filter::Touching(ids)=>("SELECT DISTINCT c.id,c.revision FROM json_each(?2) d
             JOIN weekly_category_members a ON a.document_id=d.value
             JOIN weekly_categories c ON c.id=a.category_id AND c.revision=a.revision
             JOIN weekly_category_revisions r ON r.category_id=c.id AND r.revision=c.revision
             WHERE c.scope=?1 AND c.active=1 AND ?3='' AND r.name IS NOT NULL",
             serde_json::to_string(ids)?,""),
        Filter::Similar{prefix,except}=>("SELECT c.id,c.revision FROM weekly_categories c
             JOIN weekly_category_revisions r ON r.category_id=c.id AND r.revision=c.revision
             WHERE c.scope=?1 AND c.active=1 AND c.nomination_hash=?2 AND c.id<>?3 AND r.name IS NOT NULL",
             prefix.to_owned(),except),
    };
    let eligible = if packet.is_some() {
        // Every dependency must have appeared at this exact revision in the
        // bounded snapshot. Incomplete older categories cannot hide new ones.
        "AND NOT EXISTS(SELECT 1 FROM weekly_category_members m WHERE m.category_id=c.id
          AND m.revision=c.revision AND json_extract(?4,'$.'||m.document_id) IS NOT m.endpoint_revision)"
    } else {
        "AND ?4 IS NULL AND NOT EXISTS(SELECT 1 FROM weekly_category_members m
          WHERE m.category_id=c.id AND m.revision=c.revision AND NOT EXISTS(
            SELECT 1 FROM relationship_candidates v WHERE v.document_id=m.document_id AND v.scope=c.scope))"
    };
    let sql=format!("WITH selected AS ({selector} {eligible}), ranked AS (
        SELECT id,revision,row_number() OVER (ORDER BY id)-1 AS pos,count(*) OVER() AS n FROM selected)
        SELECT id,revision FROM ranked ORDER BY (pos < ((unixepoch(?5)/604800)*?6)%n),pos LIMIT ?7");
    Ok(tx
        .prepare_cached(&sql)?
        .query_map(
            params![
                scope,
                input,
                except,
                packet,
                occurrence,
                stride as i64,
                scan as i64
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(super) struct CandidateGroup {
    pub id: String,
    pub revision: i64,
    pub premises: Vec<i64>,
}

impl Version {
    fn candidate(&self) -> CandidateGroup {
        CandidateGroup {
            id: self.id.clone(),
            revision: self.revision,
            premises: self.evidence.keys().copied().collect(),
        }
    }
}

/// Whole groups, ordered with affected groups before similar names. The queue
/// budgets an entire set of premises or skips it without consuming packet room.
pub(super) fn matching_groups(
    tx: &Transaction<'_>,
    scope: &str,
    anchors: &[i64],
    occurrence: &str,
) -> Result<Vec<CandidateGroup>> {
    const SCAN: usize = 64;
    let mut groups = Vec::new();
    let mut ids = BTreeSet::new();
    for (id, rev) in candidates(
        tx,
        scope,
        Filter::Touching(anchors),
        None,
        occurrence,
        MAX_CATEGORIES,
        SCAN,
    )? {
        if let Some(v) = version(tx, scope, &id, rev)?
            && current(tx, scope, &v)?
        {
            ids.insert(id);
            groups.push(v);
            if groups.len() == MAX_CATEGORIES {
                break;
            }
        }
    }
    let mut output = groups.iter().map(Version::candidate).collect::<Vec<_>>();
    for v in groups {
        let Some(prefix) = nomination_key(&v.name) else {
            continue;
        };
        let filter = Filter::Similar {
            prefix: &prefix,
            except: &v.id,
        };
        for (id, rev) in candidates(tx, scope, filter, None, occurrence, 1, SCAN)? {
            if !ids.contains(&id)
                && let Some(peer) = version(tx, scope, &id, rev)?
                && current(tx, scope, &peer)?
            {
                ids.insert(id);
                output.push(peer.candidate());
                break;
            }
        }
    }
    Ok(output)
}

fn grounded(v: &Version, records: &[Endpoint], scope: &str) -> bool {
    v.evidence.iter().all(|(id, p)| {
        records
            .iter()
            .any(|e| e.doc_id == *id && e.scope == scope && e.revision == p.revision)
    })
}

pub(crate) fn snapshot(
    tx: &Transaction<'_>,
    scope: &str,
    records: &[Endpoint],
    occurrence: &str,
) -> Result<Vec<Value>> {
    let revisions = records
        .iter()
        .filter(|e| e.scope == scope)
        .map(|e| (e.doc_id, &e.revision))
        .collect::<BTreeMap<_, _>>();
    let ids = revisions.keys().copied().collect::<Vec<_>>();
    let stored = serde_json::to_string(&revisions)?;
    let matches = candidates(
        tx,
        scope,
        Filter::Touching(&ids),
        Some(&stored),
        occurrence,
        MAX_CATEGORIES,
        MAX_CATEGORIES,
    )?;
    let mut rows = Vec::new();
    for (id, rev) in matches {
        if let Some(v) = version(tx, scope, &id, rev)?
            && grounded(&v, records, scope)
        {
            rows.push(v.snapshot());
        }
    }
    Ok(rows)
}

fn expected(
    tx: &Transaction<'_>,
    scope: &str,
    wanted: &Expected,
    categories: &[Value],
    records: &[Endpoint],
) -> Result<Version> {
    let live: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM weekly_categories WHERE scope=?1
        AND id=?2 AND revision=?3 AND active=1)",
        params![scope, wanted.reference, wanted.revision],
        |r| r.get(0),
    )?;
    ensure!(live, "weekly category revision changed");
    let v = version(tx, scope, &wanted.reference, wanted.revision)?
        .context("weekly category unavailable")?;
    ensure!(
        grounded(&v, records, scope) && categories.contains(&v.snapshot()),
        "weekly category outside the reviewed snapshot"
    );
    Ok(v)
}

fn member_ids(ids: &[i64]) -> Result<BTreeSet<i64>> {
    let members: BTreeSet<_> = ids.iter().copied().collect();
    ensure!(
        !ids.is_empty()
            && ids.len() <= MAX_MEMBERS
            && members.len() == ids.len()
            && members.iter().all(|v| *v > 0),
        "invalid weekly category membership"
    );
    Ok(members)
}

fn originals(
    records: &[Endpoint],
    scope: &str,
    members: &BTreeSet<i64>,
) -> Result<BTreeMap<i64, Premise>> {
    let mut evidence = BTreeMap::new();
    for id in members {
        let e = records
            .iter()
            .find(|e| e.doc_id == *id && e.scope == scope && !e.originals.is_empty())
            .context("category member outside the reviewed originals")?;
        evidence.insert(
            *id,
            Premise {
                revision: e.revision.clone(),
                originals: serde_json::to_string(
                    &e.originals.iter().map(|o| &o.reference).collect::<Vec<_>>(),
                )?,
                member: true,
            },
        );
    }
    Ok(evidence)
}

// Creation is replay-safe across a rename or retirement. Reorganisation may
// choose an input's label, but may not silently create a duplicate of a
// separate, unchanged active destination.
fn equivalent(
    tx: &Transaction<'_>,
    scope: &str,
    name: &str,
    members: &BTreeSet<i64>,
    active_only: bool,
    except: &BTreeSet<String>,
) -> Result<bool> {
    let mut stmt = tx.prepare_cached(
        "SELECT c.id,r.revision FROM weekly_category_revisions r
        JOIN weekly_categories c ON c.id=r.category_id WHERE c.scope=?1 AND r.lookup=?2
        AND (?3=0 OR (c.active=1 AND c.revision=r.revision))",
    )?;
    for row in stmt.query_map(params![scope, lookup(name), active_only], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (id, rev) = row?;
        if !except.contains(&id)
            && let Some(v) = version(tx, scope, &id, rev)?
            && v.members() == *members
            && current(tx, scope, &v)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

struct Change<'a> {
    tx: &'a Transaction<'a>,
    scope: &'a str,
    records: &'a [Endpoint],
    reason: &'a str,
    premises: BTreeMap<i64, Premise>,
}
impl Change<'_> {
    fn write(
        &self,
        action: &str,
        rename: Option<&Version>,
        name: &str,
        members: &BTreeSet<i64>,
    ) -> Result<String> {
        let tx = self.tx;
        let evidence = &self.premises;
        ensure!(
            !members.is_empty() && members.len() <= MAX_MEMBERS && evidence.len() <= MAX_PREMISES,
            "weekly category exceeds membership or evidence limits"
        );
        let (id, rev) = if let Some(v) = rename {
            let rev = v.revision + 1;
            let changed = tx.execute(
                "UPDATE weekly_categories SET revision=?2,nomination_hash=?4 WHERE id=?1 AND revision=?3 AND active=1",
                params![v.id, rev, v.revision,nomination_key(name)],
            )?;
            ensure!(changed == 1, "weekly category revision changed");
            (v.id.clone(), rev)
        } else {
            let id = format!("moon:cat:{}", random_nonce(tx)?);
            tx.execute(
                "INSERT INTO weekly_categories(id,scope,revision,active,nomination_hash) VALUES(?1,?2,1,1,?3)",
                params![id, self.scope,nomination_key(name)],
            )?;
            (id, 1)
        };
        tx.execute("INSERT INTO weekly_category_revisions(category_id,revision,name,lookup,reason,action,created_at_ms)
            VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,rev,name,lookup(name),self.reason,action,now_ms()])?;
        for (doc, premise) in evidence {
            tx.execute("INSERT INTO weekly_category_members(category_id,revision,document_id,endpoint_revision,originals_json,is_member)
                VALUES(?1,?2,?3,?4,?5,?6)",params![id,rev,doc,premise.revision,premise.originals,members.contains(doc)])?;
            let record = self
                .records
                .iter()
                .find(|e| e.doc_id == *doc)
                .context("weekly category evidence unavailable")?;
            // A topic's explanation may depend on a source that it did not
            // quote directly. Its retained dependency closure includes parents.
            if record.kind == "topic_summary" {
                tx.execute("INSERT OR IGNORE INTO weekly_category_origins(category_id,revision,source_id)
                    SELECT ?1,?2,d.input_id FROM topic_revisions t JOIN topic_dependencies d ON d.job_id=t.job_id
                    WHERE t.document_id=?3 AND d.kind='source'",params![id,rev,doc])?;
            }
            for original in &record.originals {
                if original.reference.starts_with("moon:source:") {
                    tx.execute("INSERT OR IGNORE INTO weekly_category_origins(category_id,revision,source_id)
                        VALUES(?1,?2,?3)",params![id,rev,original.origin])?;
                }
            }
        }
        Ok(id)
    }
}

fn retire(tx: &Transaction<'_>, category: &Version, successors: &[String]) -> Result<()> {
    let changed = tx.execute(
        "UPDATE weekly_categories SET active=0 WHERE id=?1 AND revision=?2 AND active=1",
        params![category.id, category.revision],
    )?;
    ensure!(changed == 1, "weekly category revision changed");
    for id in successors {
        tx.execute(
            "INSERT INTO weekly_category_redirects(old_id,new_id) VALUES(?1,?2)",
            params![category.id, id],
        )?;
    }
    Ok(())
}

/// The queue holds one IMMEDIATE transaction around exact packet revalidation,
/// all operations in this set, and the durable decision receipt.
pub(crate) fn apply(
    tx: &Transaction<'_>,
    scope: &str,
    records: &[Endpoint],
    categories: &[Value],
    topics: &[Value],
    op: &Value,
    reason: &str,
) -> Result<bool> {
    let action: Action =
        serde_json::from_value(op.clone()).context("invalid weekly category operation")?;
    ensure!(
        matches!(
            reason,
            "duplicate_categories"
                | "distinct_subjects"
                | "clearer_navigation"
                | "unsupported_interpretation"
                | "clarified_scope"
                | "unchanged"
                | "mixed_reorganisation"
        ),
        "invalid category change reason"
    );
    // The model read the entire packet, including nonmember originals. A
    // generated label can copy any of that wording, so all revisions from
    // this decision inherit the entire context. Only records explicitly
    // offered as members may be named in an operation.
    let visible: BTreeSet<_> = records.iter().map(|r| r.doc_id).collect();
    let mut available = records.to_vec();
    for topic in topics {
        let doc = topic["document_id"]
            .as_i64()
            .context("weekly topic identity missing")?;
        let revision = topic["revision"]
            .as_str()
            .context("weekly topic revision missing")?;
        let e = endpoint(tx, doc)?.context("weekly topic premises unavailable")?;
        ensure!(
            e.scope == scope
                && e.kind == "topic_summary"
                && e.reference == format!("moon:topic:{revision}"),
            "weekly topic premises changed"
        );
        if !available.iter().any(|r| r.doc_id == doc) {
            available.push(e);
        }
    }
    let all = available.iter().map(|e| e.doc_id).collect::<BTreeSet<_>>();
    ensure!(
        all.len() <= MAX_PREMISES,
        "weekly category evidence limit exceeded"
    );
    for record in records {
        let current =
            endpoint(tx, record.doc_id)?.context("weekly category evidence is unavailable")?;
        ensure!(
            record.scope == scope && current.scope == scope && current.revision == record.revision,
            "weekly category evidence changed"
        );
    }
    let change = Change {
        tx,
        scope,
        records: &available,
        reason,
        premises: originals(&available, scope, &all)?,
    };
    match action {
        Action::Create { name, members } => {
            check_name(&name)?;
            let members = member_ids(&members)?;
            ensure!(
                members.is_subset(&visible),
                "category member outside the offered records"
            );
            if equivalent(tx, scope, &name, &members, false, &BTreeSet::new())? {
                return Ok(false);
            }
            change.write("create", None, &name, &members)?;
        }
        Action::Rename { category, name } => {
            check_name(&name)?;
            let v = expected(tx, scope, &category, categories, records)?;
            if lookup(&v.name) == lookup(&name) {
                return Ok(false);
            }
            ensure!(
                !equivalent(tx, scope, &name, &v.members(), true, &BTreeSet::new())?,
                "equivalent active category destination"
            );
            change.write("rename", Some(&v), &name, &v.members())?;
        }
        Action::Merge {
            categories: inputs,
            name,
        } => {
            check_name(&name)?;
            ensure!(
                (2..=MAX_CATEGORIES).contains(&inputs.len()),
                "merge requires distinct current categories"
            );
            let mut versions = Vec::new();
            let mut ids = BTreeSet::new();
            let mut members = BTreeSet::new();
            for input in inputs {
                ensure!(
                    ids.insert(input.reference.clone()),
                    "duplicate merge category"
                );
                let v = expected(tx, scope, &input, categories, records)?;
                members.extend(v.members());
                versions.push(v);
            }
            ensure!(
                !equivalent(tx, scope, &name, &members, true, &ids)?,
                "equivalent active merge destination"
            );
            let dst = change.write("merge", None, &name, &members)?;
            for v in &versions {
                retire(tx, v, std::slice::from_ref(&dst))?;
            }
        }
        Action::Split { category, parts } => {
            let v = expected(tx, scope, &category, categories, records)?;
            ensure!(
                (2..=MAX_MEMBERS).contains(&parts.len()),
                "split requires multiple groups"
            );
            let mut names = BTreeSet::new();
            let mut used = BTreeSet::new();
            let mut children = Vec::new();
            for p in parts {
                check_name(&p.name)?;
                let members = member_ids(&p.members)?;
                ensure!(
                    names.insert(lookup(&p.name)) && members.is_disjoint(&used),
                    "duplicate split name or member"
                );
                ensure!(
                    !equivalent(tx, scope, &p.name, &members, true, &BTreeSet::new())?,
                    "equivalent active split destination"
                );
                used.extend(members.iter().copied());
                children.push((p.name, members));
            }
            ensure!(
                used == v.members(),
                "split must partition every input member exactly once"
            );
            let mut targets = Vec::new();
            for (name, members) in children {
                targets.push(change.write("split", None, &name, &members)?);
            }
            retire(tx, &v, &targets)?;
        }
    }
    Ok(true)
}

#[derive(Debug, Serialize)]
pub struct PublicMember {
    pub reference: String,
    pub excerpt: String,
}
#[derive(Debug, Serialize)]
pub struct PublicCategory {
    pub reference: String,
    pub name: String,
    pub members: Vec<PublicMember>,
}

#[derive(Debug, Serialize)]
pub struct PublicCategoryPage {
    pub categories: Vec<PublicCategory>,
    pub next_after: Option<String>,
}

fn category_ref(s: &str) -> bool {
    s.strip_prefix("moon:cat:").is_some_and(|id| {
        id.len() == 32
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn current(tx: &Transaction<'_>, scope: &str, v: &Version) -> Result<bool> {
    for (id, p) in &v.evidence {
        if !endpoint(tx, *id)?.is_some_and(|e| e.scope == scope && e.revision == p.revision) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn count_size_deferred(tx: &Transaction<'_>) -> Result<usize> {
    let mut query = tx.prepare(
        "SELECT c.scope,c.id,c.revision FROM weekly_category_sizes s JOIN weekly_categories c
         ON c.id=s.category_id AND c.revision=s.revision WHERE c.active=1 AND s.offered=0",
    )?;
    let mut rows = query.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        let scope: String = row.get(0)?;
        if let Some(v) = version(tx, &scope, row.get_ref(1)?.as_str()?, row.get(2)?)?
            && current(tx, &scope, &v)?
        {
            count += 1;
        }
    }
    Ok(count)
}

fn public_members(
    tx: &Transaction<'_>,
    scope: &str,
    v: &Version,
) -> Result<Option<Vec<PublicMember>>> {
    let mut members = Vec::new();
    for (doc, p) in &v.evidence {
        let Some(e) = endpoint(tx, *doc)? else {
            return Ok(None);
        };
        if e.scope != scope || e.kind != "publication" || e.revision != p.revision {
            return Ok(None);
        }
        if p.member {
            let end = e.text.floor_char_boundary(e.text.len().min(160));
            members.push(PublicMember {
                reference: e.reference,
                excerpt: e.text[..end].to_owned(),
            });
        }
    }
    Ok((!members.is_empty() && members.len() <= MAX_MEMBERS).then_some(members))
}

impl Store {
    /// A local operator can examine previous grouping decisions within one
    /// scope. Suppress wording and provenance if any premise has gone stale.
    pub fn vault_category_history(&self, scope: &str, reference: &str) -> Result<Value> {
        let tx = self.connection.unchecked_transaction()?;
        let head: Option<(i64, bool)> = tx
            .query_row(
                "SELECT revision,active FROM weekly_categories WHERE scope=?1 AND id=?2",
                params![scope, reference],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((head, active)) = head else {
            return Ok(json!({"revisions":[],"successors":[]}));
        };
        let mut stmt = tx.prepare(
            "SELECT revision,action,created_at_ms,reason FROM weekly_category_revisions
            WHERE category_id=?1 ORDER BY revision DESC LIMIT 50",
        )?;
        let rows = stmt.query_map([reference], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut revisions = Vec::new();
        for row in rows {
            let (rev, action, at, reason) = row?;
            let mut record = json!({"revision":rev,"action":action,"at_ms":at,"available":false});
            if let Some(v) = version(&tx, scope, reference, rev)?
                && current(&tx, scope, &v)?
            {
                record["name"] = json!(v.name);
                record["reason"] = json!(reason);
                record["available"] = json!(true);
                let mut support = Vec::new();
                for (id, p) in &v.evidence {
                    support.push(json!({"document_id":id,"endpoint_revision":p.revision,
                        "member":p.member,"originals":serde_json::from_str::<Vec<String>>(&p.originals)?}));
                }
                record["support"] = json!(support);
            }
            revisions.push(record);
        }
        let mut successors = Vec::new();
        let mut edges=tx.prepare("SELECT c.id,c.revision FROM weekly_category_redirects r
            JOIN weekly_categories c ON c.id=r.new_id WHERE r.old_id=?1 AND c.scope=?2 ORDER BY c.id")?;
        for row in edges.query_map(params![reference, scope], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })? {
            let (id, rev) = row?;
            if let Some(v) = version(&tx, scope, &id, rev)?
                && current(&tx, scope, &v)?
            {
                successors.push(id);
            }
        }
        Ok(
            json!({"reference":reference,"head":head,"active":active,"revisions":revisions,"successors":successors}),
        )
    }

    /// Only eligible current groups participate in the stable cursor order.
    /// A historical alias must pass its own original-evidence checks before
    /// it can lead a caller to any descendant.
    pub fn vault_browse_categories_page(
        &self,
        query: &str,
        after: Option<&str>,
    ) -> Result<PublicCategoryPage> {
        let key = lookup(query);
        ensure!(
            !key.is_empty() && query.chars().count() <= 128,
            "invalid category lookup"
        );
        ensure!(after.is_none_or(category_ref), "invalid category cursor");
        let by_id = key.starts_with("moon:cat:");
        let mut page = PublicCategoryPage {
            categories: Vec::new(),
            next_after: None,
        };
        if by_id && !category_ref(&key) {
            return Ok(page);
        }
        let tx = self.connection.unchecked_transaction()?;
        let filter = if by_id {
            "c.id=?1 AND r.revision=c.revision"
        } else {
            "instr(r.lookup,?1)>0"
        };
        // Preserve the matched historical revision as we follow redirects.
        // Several old names/paths may lead to the same current result.
        let mut stmt=tx.prepare(&format!("WITH RECURSIVE paths(origin,old_revision,id,scope) AS (
            SELECT c.id,r.revision,c.id,c.scope FROM weekly_category_revisions r
            JOIN weekly_categories c ON c.id=r.category_id JOIN privacy_audiences a ON a.scope=c.scope AND a.kind='public'
            WHERE {filter} AND r.name IS NOT NULL
            UNION
            SELECT p.origin,p.old_revision,m.new_id,p.scope FROM paths p JOIN weekly_category_redirects m ON m.old_id=p.id)
            SELECT p.origin,p.old_revision,c.id,c.revision,c.scope FROM paths p
            JOIN weekly_categories c ON c.id=p.id AND c.scope=p.scope
            WHERE c.active=1 AND c.id>?2 ORDER BY c.id,p.origin,p.old_revision DESC"))?;
        let mut rows = stmt.query(params![key, after.unwrap_or("")])?;
        let mut previous = String::new();
        while let Some(row) = rows.next()? {
            let target: String = row.get(2)?;
            if previous == target {
                continue;
            }
            let origin: String = row.get(0)?;
            let old_rev: i64 = row.get(1)?;
            let head: i64 = row.get(3)?;
            let scope: String = row.get(4)?;
            if origin != target || old_rev != head {
                let Some(ancestor) = version(&tx, &scope, &origin, old_rev)? else {
                    continue;
                };
                if public_members(&tx, &scope, &ancestor)?.is_none() {
                    continue;
                }
            }
            let Some(v) = version(&tx, &scope, &target, head)? else {
                continue;
            };
            let Some(members) = public_members(&tx, &scope, &v)? else {
                continue;
            };
            if page.categories.len() == MAX_PUBLIC_RESULTS {
                page.next_after = page.categories.last().map(|c| c.reference.clone());
                break;
            }
            previous = target;
            page.categories.push(PublicCategory {
                reference: v.id,
                name: v.name,
                members,
            });
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests;
