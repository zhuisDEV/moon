//! Offline audit for a local operator with read access to the vault.
//! A single SQLite snapshot supplies every projection. Export never queries
//! the reader's live profile or registers an agent-facing download capability.
mod graph;
mod knowledge;
mod memories;
mod reader;
mod verify;
pub use verify::verify;

use crate::Store;
use anyhow::{Context, Result, ensure};
use flate2::{Compression, write::GzEncoder};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write},
    path::Path,
};
use tar::{Builder, Header};

const FORMAT: &str = "moon-scoped-audit";
const VERSION: u32 = 1;
const DATA_FILES: [&str; 3] = ["memories.jsonl", "knowledge.jsonl", "changes.jsonl"];
const INDEX: &str = "index.html";
const MANIFEST: &str = "manifest.json";
// Bound a single record, including untrusted JSON during offline verification.
// Source and topic admission impose much smaller per-original limits.
const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;
const OMISSIONS: &str = "Only evidence and history authorised for this exact scope are included. Removed, withdrawn, expired, unsupported or unverifiable material can be omitted. Missing relationships or receipts do not establish that no event occurred. Counts describe this bundle only.";

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    name: String,
    bytes: u64,
    sha256: String,
    records: Option<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    format_version: u32,
    database_schema: i64,
    snapshot_at_ms: i64,
    scope: String,
    omission_policy: String,
    record_counts: BTreeMap<String, usize>,
    files: Vec<Member>,
}

fn check_scope(scope: &str) -> Result<()> {
    crate::sources::validate_identity(scope, false)
        .context("an exact valid vault scope is required")
}

fn file_digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut BufReader::new(File::open(path)?), &mut hash)?;
    Ok(hex::encode(hash.finalize()))
}

#[derive(Default)]
struct Inventory {
    ids: BTreeSet<String>,
    cited_by: BTreeMap<String, BTreeSet<String>>,
    counts: BTreeMap<String, usize>,
}

impl Inventory {
    fn observe(&mut self, record: &Value, scope: &str) -> Result<()> {
        let id = record["id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .context("invalid audit identity")?;
        let kind = record["kind"]
            .as_str()
            .filter(|v| !v.is_empty())
            .context("invalid audit record kind")?;
        ensure!(
            record["scope"].as_str() == Some(scope),
            "audit record scope mismatch"
        );
        ensure!(
            self.ids.insert(id.into()),
            "duplicate audit record identity"
        );
        if let Some(refs) = record.get("references") {
            for r in refs.as_array().context("invalid audit reference list")? {
                let target = r.as_str().context("invalid audit reference")?;
                self.cited_by
                    .entry(target.into())
                    .or_default()
                    .insert(id.into());
            }
        }
        *self.counts.entry(kind.into()).or_default() += 1;
        Ok(())
    }

    fn check_links(&self) -> Result<()> {
        ensure!(
            self.cited_by.keys().all(|id| self.ids.contains(id)),
            "audit reference has no authorised record"
        );
        Ok(())
    }
}

fn write_rows(
    path: &Path,
    mut rows: Vec<Value>,
    scope: &str,
    inventory: &mut Inventory,
) -> Result<usize> {
    rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    let mut out = BufWriter::new(File::create_new(path)?);
    for row in &mut rows {
        ensure!(
            row.is_object() && row.get("scope").is_none_or(|s| s.as_str() == Some(scope)),
            "audit projection scope mismatch"
        );
        row["scope"] = json!(scope);
        inventory.observe(row, scope)?;
        let raw = serde_json::to_vec(row)?;
        ensure!(
            raw.len() < MAX_RECORD_BYTES,
            "audit record exceeds format limit"
        );
        out.write_all(&raw)?;
        out.write_all(b"\n")?;
    }
    out.flush()?;
    Ok(rows.len())
}

fn projections(tx: &Transaction<'_>, scope: &str, dir: &Path) -> Result<(Inventory, [usize; 3])> {
    let mut inventory = Inventory::default();
    let mut counts = [0; 3];
    for (i, file) in DATA_FILES.iter().enumerate() {
        let rows = match i {
            0 => memories::collect(tx, scope)?,
            1 => knowledge::collect(tx, scope)?,
            _ => graph::collect(tx, scope, &inventory.ids)?,
        };
        counts[i] = write_rows(&dir.join(file), rows, scope, &mut inventory)?;
    }
    inventory.check_links()?;
    Ok((inventory, counts))
}

pub fn export(store: &Store, scope: &str, output: &Path) -> Result<Value> {
    check_scope(scope)?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(!output.try_exists()?, "audit destination already exists");
    let dir = tempfile::Builder::new()
        .prefix(".moon-audit-")
        .tempdir_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
    }
    let tx = store.connection.unchecked_transaction()?;
    // Read a real table in the timestamp query to pin a database snapshot
    // before any collector runs, including when the requested scope is empty.
    let (snapshot_at_ms, schema) = tx.query_row(
        "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER),max(version) FROM schema_migrations",
        [],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )?;
    let (inventory, counts) = projections(&tx, scope, dir.path())?;
    tx.commit()?;

    reader::write(dir.path(), scope, snapshot_at_ms, &inventory)?;
    let mut files = Vec::new();
    for (i, name) in DATA_FILES.iter().copied().chain([INDEX]).enumerate() {
        let path = dir.path().join(name);
        files.push(Member {
            name: name.into(),
            sha256: file_digest(&path)?,
            bytes: fs::metadata(path)?.len(),
            records: counts.get(i).copied(),
        });
    }
    let manifest = Manifest {
        format: FORMAT.into(),
        format_version: VERSION,
        database_schema: schema,
        snapshot_at_ms,
        scope: scope.into(),
        omission_policy: OMISSIONS.into(),
        record_counts: inventory.counts,
        files,
    };
    fs::write(
        dir.path().join(MANIFEST),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    let gzip = GzEncoder::new(staged.as_file_mut(), Compression::fast());
    let mut archive = Builder::new(gzip);
    for name in [MANIFEST].into_iter().chain(DATA_FILES).chain([INDEX]) {
        let mut file = File::open(dir.path().join(name))?;
        let mut header = Header::new_ustar();
        header.set_size(file.metadata()?.len());
        header.set_mode(0o600);
        header.set_mtime((snapshot_at_ms / 1000) as u64);
        archive.append_data(&mut header, name, &mut file)?;
    }
    archive.into_inner()?.finish()?;
    staged.as_file().sync_all()?;
    let digest = file_digest(staged.path())?;
    staged
        .persist_noclobber(output)
        .context("could not publish audit archive without overwriting")?;
    Ok(
        json!({"scope":scope,"records":inventory.ids.len(),"sha256":digest,"output":output,"snapshot_at_ms":snapshot_at_ms}),
    )
}

#[cfg(test)]
mod tests;
