//! First signed vault upgrade for operators whose 2.9.5 updater requires Moon’s
//! context-engine slot. The helper reads both signed releases from disk so its
//! journal recovery also works offline. Ordinary `moon update` remains canonical.
use super::*;
use serde_json::json;

const PRIOR: &str = "2.9.5";
const PRIOR_SCHEMA: i64 = 21;

fn signed_release(dir: &Path) -> Result<VerifiedRelease> {
    VerifiedRelease::from_bytes(
        read_bounded_file(
            &dir.join("release-manifest.json"),
            MAX_MANIFEST_BYTES as u64,
        )?,
        read_bounded_file(
            &dir.join("release-manifest.sig.json"),
            MAX_SIGNATURE_BYTES as u64,
        )?,
        // This path only selects the existing parser. The bridge never fetches a URL.
        Url::parse(DEFAULT_RELEASE_BASE_URL)?,
    )
}

pub fn run(
    home: &Path,
    dimensions: usize,
    installed: &Path,
    candidate: &Path,
    apply: bool,
) -> Result<Value> {
    let prior = signed_release(installed)?;
    let target = signed_release(candidate)?;
    let asset = target.asset_for_current_target()?;
    let archive = read_bounded_file(
        &candidate.join(&asset.archive.file_name),
        asset.archive.size.min(MAX_ARCHIVE_BYTES),
    )?;
    let profile = inspect_openclaw_config()?;
    let skill = default_skill_path()?;
    let control = SystemOpenClaw::discover()?;
    let context = bridge_context(home, dimensions, profile, skill, &prior, &target)?;
    execute(&context, &target, &archive, &control, apply)
}

fn bridge_context(
    home: &Path,
    dimensions: usize,
    profile: MoonIntegrationSnapshot,
    skill_path: PathBuf,
    prior: &VerifiedRelease,
    target: &VerifiedRelease,
) -> Result<ApplyContext> {
    let helper = VersionInfo::current_for_home(home)?;
    let original = prior.asset_for_current_target()?;
    let next = target.asset_for_current_target()?;
    ensure!(
        original.bundle.moon_version == PRIOR
            && original.bundle.database_schema_max == PRIOR_SCHEMA,
        "expected the signed 2.9.5 release"
    );
    ensure!(
        helper.git_dirty == Some(false)
            && helper.git_commit == next.bundle.git_commit
            && helper.version == next.bundle.moon_version
            && Version::parse(&helper.version)? > Version::parse(PRIOR)?,
        "build the operator helper from the clean candidate release commit"
    );
    ensure!(
        profile.context_engine_slot.as_deref().unwrap_or("legacy") == "legacy",
        "the vault bridge is for the built-in engine"
    );
    let home = fs::canonicalize(home)?;
    let root = home.join("releases").join(PRIOR);
    // A rollback must point back to the complete previously authenticated release.
    ensure!(
        fs::canonicalize(&root)? == root,
        "previous release must be in the canonical release directory"
    );
    verify_release_files(&root, original)?;
    let journals = incomplete_journals(&home)?;
    ensure!(
        journals.iter().all(|(_, j)| j.from_version == PRIOR
            && j.to_version == next.bundle.moon_version
            && j.manifest_sha256 == sha256_hex(&target.manifest_bytes)),
        "recover the separate interrupted update first"
    );
    let active = fs::canonicalize(home.join("current"))?;
    let installed_asset = if active == root {
        original
    } else {
        ensure!(
            !journals.is_empty() && active == home.join("releases").join(&next.bundle.moon_version),
            "current is not the signed 2.9.5 installation"
        );
        verify_release_files(&active, next)?;
        next
    };
    let canonical = home.join("bin/moon");
    ensure!(
        fs::canonicalize(&canonical)? == active.join("bin/moon")
            && fs::canonicalize(home.join("openclaw-plugin"))? == active.join("openclaw-plugin"),
        "canonical Moon paths do not select the signed release"
    );
    // Execute only the binary whose contents were authenticated above. Preserve
    // its actual self-reported identity for the transaction and rollback snapshot.
    let bytes = run_bounded(
        &canonical,
        &[
            "--home",
            home.to_str().context("invalid Moon home")?,
            "--json",
            "--version",
        ],
        64 * 1024,
    )?;
    let identity: VersionInfo = serde_json::from_slice(&bytes)?;
    ensure!(
        identity.canonical
            && identity.git_dirty == Some(false)
            && identity.build_profile == "release"
            && identity.git_commit == installed_asset.bundle.git_commit
            && identity.version == installed_asset.bundle.moon_version
            && identity.build_target == installed_asset.bundle.target
            && fs::canonicalize(&identity.executable)? == active.join("bin/moon"),
        "installed release identity differs from its signed manifest"
    );
    let context = ApplyContext {
        home,
        dimensions,
        identity,
        openclaw: profile,
        skill_path,
        allow_downgrade: false,
    };
    validate_openclaw_snapshot(&context)?;
    Ok(context)
}

fn execute(
    context: &ApplyContext,
    target: &VerifiedRelease,
    archive: &[u8],
    control: &dyn OpenClawControl,
    apply: bool,
) -> Result<Value> {
    if has_incomplete_update(&context.home)? {
        if !apply {
            return Ok(json!({"changed":false,"recovery_required":true}));
        }
        let restored = recover_pending_update(context, control)?;
        return Ok(json!({"recovered":restored,"retry_required":true}));
    }
    if apply {
        return Ok(serde_json::to_value(apply_update(
            context, target, archive, control,
        )?)?);
    }
    let plan = preflight_update(context, target, archive, control)?;
    control.verify_slots(&context.openclaw)?;
    Ok(json!({"changed":false,"dry_run":true,"archive_verified":true,"plan":plan}))
}

// For this single bridge the schema-aware reader and backup/export commands
// must be the 2.9.5 binary that owns the database. Opening it with the candidate
// Store before the rollback backup would refuse or prematurely migrate it.
pub(super) fn uses_prior_reader(context: &ApplyContext) -> bool {
    context.identity.version == PRIOR && env!("CARGO_PKG_VERSION") != PRIOR
}

fn prior_command(context: &ApplyContext, database: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let conn = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let schema: i64 = conn.query_row("SELECT max(version) FROM schema_migrations", [], |r| {
        r.get(0)
    })?;
    ensure!(
        schema == PRIOR_SCHEMA,
        "the 2.9.5 bridge requires its matching schema-21 database"
    );
    drop(conn);
    let dims = context.dimensions.to_string();
    let mut command = vec![
        "--home",
        context.home.to_str().context("invalid Moon home")?,
        "--database",
        database.to_str().context("invalid database path")?,
        "--dimensions",
        &dims,
        "--json",
    ];
    command.extend_from_slice(args);
    run_bounded(
        Path::new(&context.identity.executable),
        &command,
        256 * 1024,
    )
}

pub(super) fn prior_health(
    context: &ApplyContext,
    database: &Path,
) -> Result<crate::model::HealthReport> {
    let health: crate::model::HealthReport =
        serde_json::from_slice(&prior_command(context, database, &["health"])?)?;
    ensure!(
        health.ok
            && health.schema_version == PRIOR_SCHEMA
            && health.embedding_dimensions == context.dimensions,
        "2.9.5 database health failed"
    );
    Ok(health)
}

pub(super) fn prior_backup(context: &ApplyContext, database: &Path, backup: &Path) -> Result<()> {
    for (cmd, name) in [("backup", "moon.sqlite"), ("export", "memory-export.md")] {
        let path = backup.join(name);
        prior_command(
            context,
            database,
            &[
                cmd,
                "--destination",
                path.to_str().context("invalid backup path")?,
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
