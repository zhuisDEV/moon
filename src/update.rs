use crate::release::{
    MAX_ARCHIVE_BYTES, MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES, ReleaseAsset, ReleaseManifest,
    VerifiedManifest, parse_bundle_manifest, production_trust_roots, sha256_hex,
    verify_release_manifest,
};
use crate::version::VersionInfo;
use anyhow::{Context, Result, bail, ensure};
use flate2::read::GzDecoder;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};
use tar::Archive;
use url::Url;
use wait_timeout::ChildExt;

pub mod bridge;
mod tls;

pub const DEFAULT_RELEASE_BASE_URL: &str = "https://github.com/zhuisDEV/moon/releases";
pub const UPDATE_SCHEMA: u32 = 1;
const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 64;
const ALLOWED_RELEASE_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

#[derive(Debug)]
pub struct UpdateFailure {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for UpdateFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for UpdateFailure {}

pub fn fail<T>(code: &'static str, message: impl Into<String>) -> Result<T> {
    Err(UpdateFailure {
        code,
        message: message.into(),
    }
    .into())
}

pub fn error_code(error: &anyhow::Error) -> Option<&'static str> {
    error
        .downcast_ref::<UpdateFailure>()
        .map(|error| error.code)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MoonIntegrationSnapshot {
    pub schema_version: u32,
    pub config_path: Option<PathBuf>,
    pub plugin_enabled: Option<bool>,
    pub plugin_config: BTreeMap<String, Value>,
    pub context_engine_slot: Option<String>,
    pub memory_slot: Option<String>,
    pub moon_path: Option<PathBuf>,
    pub moon_home: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UpdateCheckReport {
    pub ok: bool,
    pub changed: bool,
    pub release_channel: String,
    pub running_version: String,
    pub running_executable: PathBuf,
    pub canonical_executable: PathBuf,
    pub canonical: bool,
    pub path_executable: Option<PathBuf>,
    pub configured_openclaw_executable: Option<PathBuf>,
    pub latest_version: String,
    pub target: String,
    pub database_schema: Option<i64>,
    pub database_schema_min: i64,
    pub database_schema_max: i64,
    pub adapter_version: Option<String>,
    pub skill_version: Option<String>,
    pub openclaw_min_version: String,
    pub supported: bool,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct VerifiedRelease {
    manifest_bytes: Vec<u8>,
    signature_bytes: Vec<u8>,
    manifest: ReleaseManifest,
    manifest_url: Url,
    verified_key_ids: Vec<String>,
}

impl VerifiedRelease {
    pub fn from_bytes(
        manifest_bytes: Vec<u8>,
        signature_bytes: Vec<u8>,
        manifest_url: Url,
    ) -> Result<Self> {
        let VerifiedManifest {
            manifest,
            verified_key_ids,
        } = verify_release_manifest(
            &manifest_bytes,
            &signature_bytes,
            &production_trust_roots()?,
        )
        .map_err(|error| UpdateFailure {
            code: "signature_invalid",
            message: format!("release manifest verification failed: {error:#}"),
        })?;
        Ok(Self {
            manifest_bytes,
            signature_bytes,
            manifest,
            manifest_url,
            verified_key_ids,
        })
    }

    pub fn asset_for_current_target(&self) -> Result<&ReleaseAsset> {
        let target = current_target();
        self.manifest
            .assets
            .iter()
            .find(|asset| asset.bundle.target == target)
            .ok_or_else(|| {
                UpdateFailure {
                    code: "unsupported_platform",
                    message: format!("release has no asset for {target}"),
                }
                .into()
            })
    }

    pub fn asset_url(&self, asset: &ReleaseAsset) -> Result<Url> {
        let mut url = self.manifest_url.clone();
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("release manifest URL cannot be a base URL"))?;
        segments.pop().push(&asset.archive.file_name);
        drop(segments);
        validate_release_url(&url, false)?;
        Ok(url)
    }
}

#[derive(Debug, Clone)]
pub struct ReleaseClient {
    agent: ureq::Agent,
    base_url: Url,
}

impl ReleaseClient {
    pub fn production() -> Result<Self> {
        Self::new(Url::parse(DEFAULT_RELEASE_BASE_URL)?)
    }

    pub fn new(base_url: Url) -> Result<Self> {
        validate_release_url(&base_url, false)?;
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .tls_config(tls::config_from_env()?)
            .timeout_global(Some(Duration::from_secs(30)))
            .max_redirects(0)
            .user_agent(concat!("moon/", env!("CARGO_PKG_VERSION")))
            .build();
        Ok(Self {
            agent: config.into(),
            base_url,
        })
    }

    pub fn fetch_release(&self, requested_version: Option<&str>) -> Result<VerifiedRelease> {
        let manifest_url = self.release_file_url(requested_version, "release-manifest.json")?;
        let signature_url =
            self.release_file_url(requested_version, "release-manifest.sig.json")?;
        let manifest_bytes = self.fetch_bounded(&manifest_url, MAX_MANIFEST_BYTES as u64)?;
        let signature_bytes = self.fetch_bounded(&signature_url, MAX_SIGNATURE_BYTES as u64)?;
        VerifiedRelease::from_bytes(manifest_bytes, signature_bytes, manifest_url)
    }

    pub fn fetch_archive(
        &self,
        release: &VerifiedRelease,
        asset: &ReleaseAsset,
    ) -> Result<Vec<u8>> {
        let url = release.asset_url(asset)?;
        let bytes = self.fetch_bounded(&url, asset.archive.size.min(MAX_ARCHIVE_BYTES))?;
        if let Err(error) = asset.verify_archive_bytes(&bytes) {
            return fail(
                "checksum_mismatch",
                format!("archive verification failed: {error:#}"),
            );
        }
        Ok(bytes)
    }

    fn release_file_url(&self, version: Option<&str>, file_name: &str) -> Result<Url> {
        ensure!(
            file_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')),
            "release file name is unsafe"
        );
        let suffix = match version {
            Some(version) => {
                let version = Version::parse(version).context("requested version is invalid")?;
                format!("download/v{version}/{file_name}")
            }
            None => format!("latest/download/{file_name}"),
        };
        // Url::join treats a leading repository path differently. Build from the
        // trusted origin and validated path instead.
        let mut url = self.base_url.clone();
        url.set_path(&format!(
            "{}/{suffix}",
            self.base_url.path().trim_end_matches('/')
        ));
        url.set_query(None);
        url.set_fragment(None);
        validate_release_url(&url, false)?;
        Ok(url)
    }

    fn fetch_bounded(&self, url: &Url, limit: u64) -> Result<Vec<u8>> {
        validate_release_url(url, false)?;
        let mut current = url.clone();
        let mut redirect_count = 0_u8;
        let mut response = loop {
            let response =
                self.agent
                    .get(current.as_str())
                    .call()
                    .map_err(|error| UpdateFailure {
                        code: "release_unavailable",
                        message: format!("release download failed: {error}"),
                    })?;
            if !response.status().is_redirection() {
                break response;
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| UpdateFailure {
                    code: "release_unavailable",
                    message: "release redirect has no valid Location header".to_owned(),
                })?;
            let redirected = current.join(location).map_err(|error| UpdateFailure {
                code: "release_unavailable",
                message: format!("release redirect URL is invalid: {error}"),
            })?;
            validate_release_url(&redirected, true).map_err(|error| UpdateFailure {
                code: "release_unavailable",
                message: format!("release redirect was refused: {error:#}"),
            })?;
            redirect_count = redirect_count.saturating_add(1);
            if redirect_count > 5 {
                return fail("release_unavailable", "too many release redirects");
            }
            current = redirected;
            if current == *url {
                return fail("release_unavailable", "release redirect loop was refused");
            }
        };
        if response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|length| length > limit)
        {
            return fail(
                "release_unavailable",
                "release response exceeds its size limit",
            );
        }
        response
            .body_mut()
            .with_config()
            .limit(limit.saturating_add(1))
            .read_to_vec()
            .map_err(|error| anyhow::anyhow!("bounded release read failed: {error}"))
            .and_then(|bytes| {
                if bytes.len() as u64 > limit {
                    fail(
                        "release_unavailable",
                        "release response exceeds its size limit",
                    )
                } else {
                    Ok(bytes)
                }
            })
    }
}

pub fn check_for_update(
    home: &Path,
    dimensions: usize,
    requested_version: Option<&str>,
    release: &VerifiedRelease,
) -> Result<UpdateCheckReport> {
    let identity = VersionInfo::current_for_home(home)?;
    let asset = release.asset_for_current_target()?;
    let current_version = Version::parse(&identity.version)?;
    let target_version = Version::parse(&release.manifest.moon_version)?;
    let snapshot = inspect_openclaw_config()?;
    let database = home.join("state/moon.sqlite");
    let database_schema = read_database_schema(&database, dimensions)?;
    let supported = database_schema.is_none_or(|schema| {
        schema >= asset.bundle.database_schema_min && schema <= asset.bundle.database_schema_max
    }) && ensure_os_version(&asset.bundle.minimum_os_version).is_ok();
    let canonical_executable = PathBuf::from(&identity.canonical_executable);
    let running_executable = PathBuf::from(&identity.executable);
    let path_executable = resolve_path_executable("moon");
    let configured_openclaw_executable = snapshot.moon_path.clone();
    let shadowed = !identity.canonical;
    let status = if shadowed {
        "shadowed_executable"
    } else if !supported {
        "unsupported_schema"
    } else if target_version > current_version {
        "update_available"
    } else if target_version == current_version {
        "current"
    } else {
        "downgrade_available"
    };
    if let Some(requested) = requested_version {
        ensure!(
            requested == release.manifest.moon_version,
            "release version does not match requested version"
        );
    }
    Ok(UpdateCheckReport {
        ok: true,
        changed: false,
        release_channel: "stable".to_owned(),
        running_version: identity.version,
        running_executable,
        canonical_executable,
        canonical: identity.canonical,
        path_executable,
        configured_openclaw_executable,
        latest_version: release.manifest.moon_version.clone(),
        target: asset.bundle.target.clone(),
        database_schema,
        database_schema_min: asset.bundle.database_schema_min,
        database_schema_max: asset.bundle.database_schema_max,
        adapter_version: installed_adapter_version(home),
        skill_version: installed_skill_version()?,
        openclaw_min_version: asset.bundle.openclaw_min_version.clone(),
        supported,
        status: status.to_owned(),
    })
}

pub fn current_target() -> &'static str {
    env!("MOON_BUILD_TARGET")
}

fn validate_release_url(url: &Url, redirected: bool) -> Result<()> {
    ensure!(url.scheme() == "https", "release URL must use HTTPS");
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "release URL must not contain credentials"
    );
    ensure!(
        url.port().is_none(),
        "release URL must use the default HTTPS port"
    );
    let host = url.host_str().context("release URL has no host")?;
    ensure!(
        ALLOWED_RELEASE_HOSTS.contains(&host),
        "{} host is not allowed: {host}",
        if redirected { "redirect" } else { "release" }
    );
    Ok(())
}

pub fn inspect_openclaw_config() -> Result<MoonIntegrationSnapshot> {
    let (config_path, _) = openclaw_profile_paths()?;
    inspect_openclaw_config_at(Some(&config_path))
}

fn inspect_openclaw_config_at(config_path: Option<&Path>) -> Result<MoonIntegrationSnapshot> {
    let Some(path) = config_path else {
        return Ok(empty_snapshot(None));
    };
    if !path.is_file() {
        return Ok(empty_snapshot(Some(path.to_path_buf())));
    }
    let bytes = read_bounded_file(path, MAX_CONFIG_BYTES)?;
    let text = std::str::from_utf8(&bytes).context("OpenClaw config is not UTF-8")?;
    let root: Value = json5::from_str(text).context("OpenClaw config is invalid")?;
    let plugin_entry = root.pointer("/plugins/entries/moon");
    let plugin_enabled = plugin_entry
        .and_then(|entry| entry.get("enabled"))
        .and_then(Value::as_bool);
    let mut plugin_config = BTreeMap::new();
    if let Some(config) = plugin_entry
        .and_then(|entry| entry.get("config"))
        .and_then(Value::as_object)
    {
        for key in allowed_moon_config_keys() {
            if let Some(value) = config.get(*key) {
                plugin_config.insert((*key).to_owned(), value.clone());
            }
        }
    }
    let moon_path = plugin_config
        .get("moonPath")
        .and_then(Value::as_str)
        .map(expand_tilde)
        .transpose()?;
    let moon_home = plugin_config
        .get("moonHome")
        .and_then(Value::as_str)
        .map(expand_tilde)
        .transpose()?;
    Ok(MoonIntegrationSnapshot {
        schema_version: UPDATE_SCHEMA,
        config_path: Some(path.to_path_buf()),
        plugin_enabled,
        plugin_config,
        context_engine_slot: configured_slot(&root, "contextEngine")?,
        memory_slot: configured_slot(&root, "memory")?,
        moon_path,
        moon_home,
    })
}

// A missing slot selects OpenClaw's built-in default. A present, malformed
// value must not become a default merely because it failed string parsing.
fn configured_slot(root: &Value, name: &str) -> Result<Option<String>> {
    let Some(value) = root.pointer(&format!("/plugins/slots/{name}")) else {
        return Ok(None);
    };
    let id = value.as_str().context("invalid OpenClaw plugin slot")?;
    ensure!(
        !id.is_empty()
            && id.trim() == id
            && id.len() <= 256
            && !id.chars().any(char::is_control)
            && crate::redaction::redact_text(id).count == 0,
        "invalid OpenClaw plugin slot"
    );
    Ok(Some(id.to_owned()))
}

fn validate_slot_policy(engine: Option<&str>, memory: Option<&str>) -> Result<()> {
    match engine.unwrap_or("legacy") {
        "legacy" => Ok(()),
        "moon" => {
            ensure!(
                memory == Some("none"),
                "the selected Moon context engine requires memory=none"
            );
            Ok(())
        }
        _ => anyhow::bail!("unsupported OpenClaw context engine selection"),
    }
}

fn check_gateway_slots(report: &Value, snapshot: &MoonIntegrationSnapshot) -> Result<()> {
    ensure!(
        report.get("valid").and_then(Value::as_bool) == Some(true),
        "invalid Gateway configuration"
    );
    if let Some(expected) = &snapshot.config_path {
        let actual = report["path"]
            .as_str()
            .context("Gateway did not identify its profile")?;
        ensure!(
            paths_match(expected, Path::new(actual)),
            "running OpenClaw Gateway belongs to another profile"
        );
    }
    // These hashes are present on hosts supporting configuration revisions.
    // A pending saved revision cannot attest which slots the process uses.
    if let Some(saved) = report["configRevisionHash"].as_str() {
        ensure!(
            report["appliedConfigHash"].as_str() == Some(saved),
            "Gateway configuration revision is not applied"
        );
    }
    let config = report
        .get("config")
        .and_then(Value::as_object)
        .context("missing effective Gateway configuration")?;
    let root = config
        .get("plugins")
        .context("missing Gateway plugin configuration")?;
    let selected = |name: &str| -> Result<Option<&str>> {
        root.pointer(&format!("/slots/{name}"))
            .map(|v| v.as_str().context("invalid Gateway plugin slot"))
            .transpose()
    };
    let engine = selected("contextEngine")?.unwrap_or("legacy");
    let memory = selected("memory")?.unwrap_or("memory-core");
    ensure!(
        snapshot.context_engine_slot.as_deref().unwrap_or("legacy") == engine
            && snapshot.memory_slot.as_deref().unwrap_or("memory-core") == memory,
        "effective OpenClaw slots differ from the update profile"
    );
    Ok(())
}

fn check_vault_tools(manifest: &Value, inspection: &Value, vault: bool) -> Result<bool> {
    let Some(tools) = manifest
        .pointer("/contracts/tools")
        .and_then(Value::as_array)
    else {
        return Ok(false);
    };
    if !tools.iter().any(|t| t == "moon_search") {
        return Ok(false);
    }
    let registered = inspection
        .pointer("/plugin/toolNames")
        .and_then(Value::as_array)
        .context("missing Moon runtime tools")?;
    ensure!(
        tools
            .iter()
            .all(|tool| tool.is_string() && registered.contains(tool))
            && registered.iter().all(|tool| tools.contains(tool)),
        "OpenClaw vault tools differ from the installed Moon manifest"
    );
    if vault {
        ensure!(
            inspection
                .pointer("/plugin/hookCount")
                .and_then(Value::as_u64)
                == Some(0)
                && inspection
                    .pointer("/plugin/hookNames")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty),
            "Moon registered conversation hooks in a vault-only profile"
        );
    }
    Ok(true)
}

fn check_gateway_adapter(registry: &Value, version: &str) -> Result<()> {
    let plugin = registry["plugins"]
        .as_array()
        .and_then(|plugins| plugins.iter().find(|p| p["id"] == "moon"))
        .context("the Gateway has no active Moon registration")?;
    ensure!(
        plugin["version"].as_str() == Some(version)
            && plugin.pointer("/runtime/state").and_then(Value::as_str) == Some("active"),
        "the Gateway has not activated the expected Moon adapter"
    );
    Ok(())
}

fn allowed_moon_config_keys() -> &'static [&'static str] {
    &[
        "moonPath",
        "moonHome",
        "mode",
        "primaryModel",
        "fallbackModel",
        "primaryReasoning",
        "fallbackReasoning",
        "compactionModel",
        "compactionReasoning",
        "compactionTimeoutMs",
        "compactionMaxTokens",
        "modelTimeoutMs",
        "dimensions",
        "scope",
        "limit",
        "maxChars",
        "evidencePerMemory",
        "timeoutMs",
        "failOpen",
        "learningEnabled",
        "learningTimeoutMs",
        "learningScope",
        "learningMaxMemories",
        "learningMinConfidence",
        "learningMinImportance",
        "embeddingEnabled",
        "embeddingBatchSize",
        "embeddingTimeoutMs",
    ]
}

fn empty_snapshot(config_path: Option<PathBuf>) -> MoonIntegrationSnapshot {
    MoonIntegrationSnapshot {
        schema_version: UPDATE_SCHEMA,
        config_path,
        plugin_enabled: None,
        plugin_config: BTreeMap::new(),
        context_engine_slot: None,
        memory_slot: None,
        moon_path: None,
        moon_home: None,
    }
}

fn openclaw_profile_paths() -> Result<(PathBuf, PathBuf)> {
    let setting = |key| {
        env::var(key)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let home = setting("OPENCLAW_HOME")
        .map(|s| expand_tilde(&s))
        .transpose()?
        .or_else(dirs::home_dir)
        .context("OpenClaw home is unavailable")?;
    resolve_profile_paths(
        &home,
        setting("OPENCLAW_PROFILE").as_deref(),
        setting("OPENCLAW_STATE_DIR").as_deref(),
        setting("OPENCLAW_CONFIG_PATH").as_deref(),
    )
}

fn resolve_profile_paths(
    home: &Path,
    profile: Option<&str>,
    state: Option<&str>,
    config: Option<&str>,
) -> Result<(PathBuf, PathBuf)> {
    let resolve = |value: &str| -> Result<PathBuf> {
        let path = Path::new(value);
        Ok(std::path::absolute(match path.strip_prefix("~") {
            Ok(suffix) => home.join(suffix),
            Err(_) => path.to_owned(),
        })?)
    };
    let named = profile.filter(|name| {
        !name.eq_ignore_ascii_case("default")
            && name.len() <= 64
            && name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    });
    let state_dir = match state {
        Some(path) => resolve(path)?,
        None => std::path::absolute(home.join(named.map_or_else(
            || ".openclaw".to_owned(),
            |name| format!(".openclaw-{name}"),
        )))?,
    };
    let config_path = match config {
        Some(path) => resolve(path)?,
        None => state_dir.join("openclaw.json"),
    };
    let managed_root = if state.is_some() {
        state_dir.as_path()
    } else {
        config_path
            .parent()
            .context("OpenClaw configuration has no parent directory")?
    };
    let skill = managed_root.join("skills/moon/SKILL.md");
    Ok((config_path, skill))
}

fn installed_adapter_version(home: &Path) -> Option<String> {
    let path = home.join("openclaw-plugin/package.json");
    let bytes = read_bounded_file(&path, MAX_CONFIG_BYTES).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.get("version")?.as_str().map(str::to_owned)
}

fn installed_skill_version() -> Result<Option<String>> {
    let path = default_skill_path()?;
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = read_bounded_file(&path, MAX_CONFIG_BYTES)?;
    let text = std::str::from_utf8(&bytes).context("Moon skill is not UTF-8")?;
    Ok(text.lines().find_map(|line| {
        line.trim()
            .strip_prefix("<!-- moon-version:")
            .and_then(|value| value.strip_suffix("-->"))
            .map(|value| value.trim().to_owned())
    }))
}

pub fn default_skill_path() -> Result<PathBuf> {
    if let Some(path) = env::var_os("MOON_SKILL_PATH") {
        return Ok(PathBuf::from(path));
    }
    Ok(openclaw_profile_paths()?.1)
}

fn read_database_schema(database: &Path, dimensions: usize) -> Result<Option<i64>> {
    if !database.is_file() {
        return Ok(None);
    }
    let store = crate::Store::open_existing(database, dimensions)?;
    Ok(Some(store.health()?.schema_version))
}

fn resolve_path_executable(name: &str) -> Option<PathBuf> {
    env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .map(|directory| directory.join(name))
            .find(|candidate| candidate.is_file())
            .map(|candidate| fs::canonicalize(&candidate).unwrap_or(candidate))
    })
}

fn expand_tilde(value: &str) -> Result<PathBuf> {
    if value == "~" {
        return dirs::home_dir().context("home directory is unavailable");
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return dirs::home_dir()
            .map(|home| home.join(rest))
            .context("home directory is unavailable");
    }
    Ok(PathBuf::from(value))
}

fn read_bounded_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("failed to inspect {}", path.display()))?;
    ensure!(
        metadata.file_type().is_file(),
        "{} is not a regular file",
        path.display()
    );
    ensure!(
        metadata.len() <= limit,
        "{} exceeds its size limit",
        path.display()
    );
    fs::read(path).with_context(|| format!("failed to read {}", path.display()))
}

pub fn extract_verified_archive(
    archive_bytes: &[u8],
    asset: &ReleaseAsset,
    destination: &Path,
) -> Result<()> {
    asset
        .verify_archive_bytes(archive_bytes)
        .map_err(|error| UpdateFailure {
            code: "checksum_mismatch",
            message: format!("archive verification failed: {error:#}"),
        })?;
    ensure!(!destination.exists(), "staging destination already exists");
    create_private_dir(destination)?;
    let decoder = GzDecoder::new(archive_bytes);
    let mut archive = Archive::new(decoder);
    let mut seen = BTreeSet::new();
    let mut extracted = BTreeMap::<String, (u32, Vec<u8>)>::new();
    let expected = asset
        .bundle
        .files
        .iter()
        .map(|file| file.path.as_str())
        .chain(std::iter::once("bundle-manifest.json"))
        .collect::<BTreeSet<_>>();
    for (index, entry) in archive.entries()?.enumerate() {
        ensure!(index < MAX_ARCHIVE_ENTRIES, "archive has too many entries");
        let mut entry = entry.context("invalid archive entry")?;
        ensure!(
            entry.header().entry_type().is_file(),
            "archive contains a non-file entry"
        );
        let path = entry.path().context("archive path is invalid")?;
        let path = path.to_str().context("archive path is not UTF-8")?;
        let relative = path
            .strip_prefix("moon-release/")
            .context("archive entry is outside moon-release/")?
            .to_owned();
        validate_relative_path(&relative)?;
        ensure!(
            expected.contains(relative.as_str()),
            "archive contains unexpected file {relative}"
        );
        ensure!(
            seen.insert(relative.clone()),
            "archive contains duplicate file {relative}"
        );
        let declared_size = entry.header().size()?;
        ensure!(
            declared_size > 0 && declared_size <= MAX_ARCHIVE_BYTES,
            "archive entry size is invalid"
        );
        let mode = entry.header().mode()? & 0o777;
        let mut bytes = Vec::with_capacity(declared_size as usize);
        (&mut entry)
            .take(declared_size.saturating_add(1))
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == declared_size,
            "archive entry size mismatch"
        );
        extracted.insert(relative, (mode, bytes));
    }
    ensure!(
        seen.len() == expected.len(),
        "archive is missing required files"
    );
    let (_, bundle_bytes) = extracted
        .get("bundle-manifest.json")
        .context("archive is missing bundle manifest")?;
    asset.verify_bundle_manifest_bytes(bundle_bytes)?;
    ensure!(
        parse_bundle_manifest(bundle_bytes)? == asset.bundle,
        "bundle manifest mismatch"
    );
    for file in &asset.bundle.files {
        let (mode, bytes) = extracted
            .get(&file.path)
            .with_context(|| format!("archive is missing {}", file.path))?;
        asset.bundle.verify_payload_file(&file.path, *mode, bytes)?;
    }
    for (relative, (mode, bytes)) in extracted {
        let output = destination.join(&relative);
        ensure!(
            output.starts_with(destination),
            "archive path escaped staging root"
        );
        if let Some(parent) = output.parent() {
            create_private_dir_all(parent)?;
        }
        write_new_file(&output, &bytes, mode)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    Ownership,
    Preflight,
    FetchVerified,
    CandidateValidated,
    Quiesced,
    RollbackReady,
    Switched,
    Migrated,
    PostSwitchVerified,
    Committed,
    RolledBack,
    RollbackFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UpdateJournal {
    pub schema_version: u32,
    pub transaction_id: String,
    pub pid: u32,
    pub started_at: String,
    pub from_version: String,
    pub to_version: String,
    pub target: String,
    pub manifest_sha256: String,
    pub verified_key_ids: Vec<String>,
    pub phase: UpdatePhase,
    pub changed: bool,
    pub gateway_stopped: bool,
    pub current_switched: bool,
    #[serde(default)]
    pub candidate_gateway_started: bool,
    pub schema_before: Option<i64>,
    pub schema_after: Option<i64>,
    pub prior_release: Option<PathBuf>,
    pub target_release: Option<PathBuf>,
    pub backup_path: Option<PathBuf>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UpdatePlan {
    pub from_version: String,
    pub to_version: String,
    pub target: String,
    pub archive_bytes: u64,
    pub database_schema_before: Option<i64>,
    pub database_schema_min: i64,
    pub database_schema_max: i64,
    pub canonical_executable: PathBuf,
    pub release_directory: PathBuf,
    pub restart_openclaw: bool,
    pub downgrade: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UpdateResult {
    pub ok: bool,
    pub changed: bool,
    pub from_version: String,
    pub to_version: String,
    pub canonical_executable: PathBuf,
    pub schema_before: Option<i64>,
    pub schema_after: Option<i64>,
    pub adapter_version: String,
    pub gateway_reachable: bool,
    pub rollback_bundle: Option<PathBuf>,
    pub transaction_id: Option<String>,
    pub verified_key_ids: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ApplyContext {
    pub home: PathBuf,
    pub dimensions: usize,
    pub identity: VersionInfo,
    pub openclaw: MoonIntegrationSnapshot,
    pub skill_path: PathBuf,
    pub allow_downgrade: bool,
}

pub trait OpenClawControl {
    fn version(&self) -> Result<String>;
    fn stop(&self) -> Result<()>;
    fn start(&self) -> Result<()>;
    fn verify_slots(&self, snapshot: &MoonIntegrationSnapshot) -> Result<()>;
    fn validate(&self, expected_version: &str, snapshot: &MoonIntegrationSnapshot) -> Result<()>;
    fn wait_ready(&self, timeout: Duration) -> Result<()>;
}

#[derive(Debug, Clone)]
pub struct SystemOpenClaw {
    executable: PathBuf,
}

// OpenClaw can report partial readiness either as a result code or as a
// health-check timeout accompanied by separate HTTP liveness and readiness.
fn starting_gateway_pid(stdout: &[u8]) -> Option<u32> {
    let report: Value = serde_json::from_slice(stdout).ok()?;
    if report["action"] != "start" || report["ok"] != false {
        return None;
    }
    let warnings = report["warnings"].as_array()?;
    if report["result"] != "still-starting" {
        let timeout_seconds = report["error"]
            .as_str()?
            .strip_prefix("Gateway start timed out after ")?
            .strip_suffix("s waiting for health checks.")?;
        if !report["result"].is_null()
            || timeout_seconds.parse::<u32>().is_err()
            || !warnings
                .iter()
                .any(|w| w == "Gateway HTTP readiness: /healthz=200; /readyz=503.")
        {
            return None;
        }
    }
    let runtime = warnings.iter().find_map(|w| {
        w.as_str()?
            .strip_prefix("Service runtime: status=running, ")
    })?;
    runtime
        .split(", ")
        .find_map(|field| field.strip_prefix("pid="))?
        .parse::<u32>()
        .ok()
        .filter(|pid| *pid > 0)
}

impl SystemOpenClaw {
    pub fn discover() -> Result<Self> {
        let executable = resolve_path_executable("openclaw").ok_or_else(|| UpdateFailure {
            code: "plugin_validation_failed",
            message: "openclaw executable is not available on PATH".to_owned(),
        })?;
        Ok(Self { executable })
    }

    fn gateway_report(&self, method: &str) -> Result<Value> {
        let args = ["gateway", "call", method, "--params", "{}", "--json"];
        let response = run_output_bounded(
            &self.executable,
            &args,
            MAX_CONFIG_BYTES as usize,
            Duration::from_secs(30),
        )
        .map_err(|_| anyhow::anyhow!("could not inspect the running OpenClaw Gateway"))?;
        ensure!(
            response.status.success(),
            "could not inspect the running OpenClaw Gateway"
        );
        serde_json::from_slice(&response.stdout)
            .map_err(|_| anyhow::anyhow!("invalid OpenClaw Gateway report"))
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        let timeout = if args == ["plugins", "doctor"] {
            Duration::from_secs(120)
        } else {
            Duration::from_secs(30)
        };
        let output = self.output_before(args, Instant::now() + timeout)?;
        Self::check_output(args, output)
    }

    fn output_before(&self, args: &[&str], deadline: Instant) -> Result<Output> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(
            !remaining.is_zero(),
            "OpenClaw command deadline expired: {}",
            args.join(" ")
        );
        run_output_bounded(&self.executable, args, 512 * 1024, remaining)
    }

    fn check_output(args: &[&str], output: Output) -> Result<Output> {
        if !output.status.success() {
            let message = bounded_command_error(&output);
            return fail(
                "plugin_validation_failed",
                format!("OpenClaw command failed: {}: {message}", args.join(" ")),
            );
        }
        Ok(output)
    }

    fn gateway_is_running(&self, pid: u32, deadline: Instant) -> Result<bool> {
        let args = &["gateway", "status", "--no-probe", "--json"];
        let output = Self::check_output(args, self.output_before(args, deadline)?)?;
        let report: Value = serde_json::from_slice(&output.stdout)
            .context("OpenClaw gateway status returned invalid JSON")?;
        let service = &report["service"];
        Ok(service["loaded"] == true
            && service["runtime"]["status"] == "running"
            && service["runtime"]["pid"].as_u64() == Some(u64::from(pid)))
    }

    fn stop_with_worker_check(&self, worker_is_running: impl Fn() -> Result<bool>) -> Result<()> {
        // The caller has already approved the update, including gateway downtime.
        // OpenClaw requires explicit consent when the stop runs through piped stdio.
        self.run(&["gateway", "stop", "--force", "--json"])?;
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while worker_is_running()? {
            if std::time::Instant::now() >= deadline {
                return fail(
                    "active_embedding_lease",
                    "a Moon process remained active after OpenClaw stopped",
                );
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Ok(())
    }
}

impl OpenClawControl for SystemOpenClaw {
    fn version(&self) -> Result<String> {
        let output = self.run(&["--version"])?;
        let text = std::str::from_utf8(&output.stdout).context("OpenClaw version is not UTF-8")?;
        let version = text
            .split_whitespace()
            .nth(1)
            .context("OpenClaw version output is invalid")?;
        Ok(version.to_owned())
    }

    fn stop(&self) -> Result<()> {
        self.stop_with_worker_check(moon_worker_is_running)
    }

    fn start(&self) -> Result<()> {
        let start = &["gateway", "start", "--json"];
        let deadline = Instant::now() + Duration::from_secs(120);
        let first = self.output_before(start, deadline)?;
        if first.status.success() {
            return Ok(());
        }
        let Some(pid) = starting_gateway_pid(&first.stdout) else {
            return Self::check_output(start, first).map(|_| ());
        };
        if !self.gateway_is_running(pid, deadline)? {
            return fail(
                "gateway_unreachable",
                "OpenClaw gateway process changed or stopped during startup",
            );
        }
        // On an already-running service, OpenClaw repeats its native startup
        // checks, including HTTP readiness. An RPC health probe alone is weaker.
        let retry = Self::check_output(start, self.output_before(start, deadline)?)?;
        let report: Value = serde_json::from_slice(&retry.stdout)
            .context("OpenClaw gateway start recheck returned invalid JSON")?;
        if report["action"] != "start"
            || report["ok"] != true
            || report["result"] != "already-running"
            || !self.gateway_is_running(pid, deadline)?
        {
            return fail(
                "gateway_unreachable",
                "OpenClaw could not confirm readiness of the same gateway process",
            );
        }
        Ok(())
    }

    fn verify_slots(&self, snapshot: &MoonIntegrationSnapshot) -> Result<()> {
        // config.get can contain unrelated operator metadata. Never pass this
        // command's stdout/stderr through the normal command error formatter.
        let report = self.gateway_report("config.get")?;
        check_gateway_slots(&report, snapshot)
    }

    fn validate(&self, expected_version: &str, snapshot: &MoonIntegrationSnapshot) -> Result<()> {
        self.run(&["config", "validate"])?;
        self.run(&["plugins", "doctor"])?;
        let output = self.run(&["plugins", "inspect", "moon", "--runtime", "--json"])?;
        ensure!(
            output.stdout.len() <= MAX_CONFIG_BYTES as usize,
            "OpenClaw plugin inspection exceeds size limit"
        );
        let value: Value = serde_json::from_slice(&output.stdout)
            .context("OpenClaw plugin inspection returned invalid JSON")?;
        ensure!(
            value.pointer("/plugin/id").and_then(Value::as_str) == Some("moon"),
            "loaded plugin id is not moon"
        );
        ensure!(
            value.pointer("/plugin/status").and_then(Value::as_str) == Some("loaded"),
            "Moon plugin is not loaded"
        );
        ensure!(
            value.pointer("/plugin/version").and_then(Value::as_str) == Some(expected_version),
            "loaded Moon adapter version does not match the release"
        );
        ensure!(
            value
                .pointer("/plugin/contextEngineIds")
                .and_then(Value::as_array)
                .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some("moon"))),
            "Moon context engine is not registered"
        );
        ensure!(
            value.pointer("/plugin/activated").and_then(Value::as_bool) == Some(true),
            "Moon plugin is not activated"
        );
        ensure!(
            value
                .pointer("/plugin/dependencyStatus/hasDependencies")
                .and_then(Value::as_bool)
                == Some(false),
            "Moon plugin unexpectedly has external dependencies"
        );
        ensure!(
            value
                .pointer("/diagnostics")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty),
            "Moon plugin inspection reported diagnostics"
        );
        self.verify_slots(snapshot)?;
        if let Some(home) = snapshot.moon_home.as_deref() {
            let expected_root = fs::canonicalize(home.join("openclaw-plugin"))?;
            let loaded_root = value
                .pointer("/plugin/rootDir")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .context("OpenClaw inspection has no Moon plugin root")?;
            ensure!(
                fs::canonicalize(loaded_root)? == expected_root,
                "OpenClaw loaded Moon from an unexpected directory"
            );
            let manifest: Value = serde_json::from_slice(&read_bounded_file(
                &expected_root.join("openclaw.plugin.json"),
                MAX_CONFIG_BYTES,
            )?)
            .context("invalid installed Moon plugin manifest")?;
            if check_vault_tools(
                &manifest,
                &value,
                snapshot.context_engine_slot.as_deref() != Some("moon"),
            )? {
                check_gateway_adapter(&self.gateway_report("plugins.list")?, expected_version)?;
            }
        }
        Ok(())
    }

    fn wait_ready(&self, timeout: Duration) -> Result<()> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let output = run_output_bounded(
                &self.executable,
                &["gateway", "health", "--json", "--timeout", "5000"],
                256 * 1024,
                Duration::from_secs(8),
            );
            if output.is_ok_and(|output| output.status.success()) {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return fail(
                    "gateway_unreachable",
                    "OpenClaw gateway did not become ready before the deadline",
                );
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

pub fn plan_update(context: &ApplyContext, release: &VerifiedRelease) -> Result<UpdatePlan> {
    let asset = release.asset_for_current_target()?;
    let from = Version::parse(&context.identity.version)?;
    let to = Version::parse(&release.manifest.moon_version)?;
    if to < from && !context.allow_downgrade {
        return fail(
            "downgrade_refused",
            format!("downgrade from {from} to {to} requires --allow-downgrade"),
        );
    }
    let schema = if bridge::uses_prior_reader(context) {
        Some(healthy_runtime(context)?.schema_version)
    } else {
        read_database_schema(&context.home.join("state/moon.sqlite"), context.dimensions)?
    };
    if schema.is_some_and(|schema| {
        schema < asset.bundle.database_schema_min || schema > asset.bundle.database_schema_max
    }) {
        return fail(
            "unsupported_platform",
            "database schema is outside the release compatibility range",
        );
    }
    ensure_os_version(&asset.bundle.minimum_os_version)?;
    validate_openclaw_snapshot(context).map_err(|error| UpdateFailure {
        code: "plugin_validation_failed",
        message: format!("OpenClaw Moon integration is incompatible: {error:#}"),
    })?;
    Ok(UpdatePlan {
        from_version: from.to_string(),
        to_version: to.to_string(),
        target: asset.bundle.target.clone(),
        archive_bytes: asset.archive.size,
        database_schema_before: schema,
        database_schema_min: asset.bundle.database_schema_min,
        database_schema_max: asset.bundle.database_schema_max,
        canonical_executable: PathBuf::from(&context.identity.canonical_executable),
        release_directory: context.home.join("releases").join(to.to_string()),
        restart_openclaw: true,
        downgrade: to < from,
    })
}

pub fn preflight_update(
    context: &ApplyContext,
    release: &VerifiedRelease,
    archive_bytes: &[u8],
    openclaw: &dyn OpenClawControl,
) -> Result<UpdatePlan> {
    preflight_update_with_available_bytes(context, release, archive_bytes, openclaw, None)
}

fn preflight_update_with_available_bytes(
    context: &ApplyContext,
    release: &VerifiedRelease,
    archive_bytes: &[u8],
    openclaw: &dyn OpenClawControl,
    available_override: Option<u64>,
) -> Result<UpdatePlan> {
    let plan = plan_update(context, release)?;
    validate_provider_routing_transition(
        context.openclaw.config_path.as_deref(),
        &plan.to_version,
    )?;
    let asset = release.asset_for_current_target()?;
    asset
        .verify_archive_bytes(archive_bytes)
        .map_err(|error| UpdateFailure {
            code: "checksum_mismatch",
            message: format!("archive verification failed: {error:#}"),
        })?;
    let health = healthy_runtime(context)?;
    if health.leased_embeddings != 0 {
        return fail(
            "active_embedding_lease",
            "active embedding leases block an update",
        );
    }
    ensure_learning_quiescent(&context.home.join("state/moon.sqlite"))?;
    validate_skill_location(&context.skill_path)?;
    let required = required_free_space(context, asset.archive.size)?;
    let available = match available_override {
        Some(available) => available,
        None => available_bytes(&context.home)?,
    };
    if available < required {
        return fail(
            "insufficient_space",
            format!("update requires {required} free bytes but only {available} are available"),
        );
    }
    ensure_openclaw_version(&openclaw.version()?, &asset.bundle.openclaw_min_version)?;
    Ok(plan)
}

fn validate_provider_routing_transition(
    config_path: Option<&Path>,
    target_version: &str,
) -> Result<()> {
    if Version::parse(target_version)? < Version::new(2, 4, 0) {
        return Ok(());
    }
    let Some(path) = config_path else {
        return Ok(());
    };
    let invalid_config = || UpdateFailure {
        code: "plugin_validation_failed",
        message: "OpenClaw config is unreadable, oversized, or invalid JSON5".to_owned(),
    };
    let bytes = read_bounded_file(path, MAX_CONFIG_BYTES).map_err(|_| invalid_config())?;
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid_config())?;
    let root: Value = json5::from_str(text).map_err(|_| invalid_config())?;
    let Some(config) = root
        .pointer("/plugins/entries/moon/config")
        .and_then(Value::as_object)
    else {
        return Ok(());
    };
    // These values are deliberately excluded from the persisted safe snapshot.
    let retired = [
        "codexProvider",
        "codexModel",
        "codexReasoning",
        "learningModel",
        "learningReasoning",
    ]
    .into_iter()
    .filter(|key| config.contains_key(*key))
    .collect::<Vec<_>>();
    if !retired.is_empty() {
        return fail(
            "plugin_validation_failed",
            format!(
                "Moon {target_version} rejects retired OpenClaw plugin settings: {}. Follow the provider-neutral routing transition in docs/updating.md before retrying; no configuration was changed",
                retired.join(", ")
            ),
        );
    }
    Ok(())
}

fn validate_openclaw_snapshot(context: &ApplyContext) -> Result<()> {
    ensure!(
        context.openclaw.plugin_enabled == Some(true),
        "Moon plugin is not enabled in OpenClaw"
    );
    validate_slot_policy(
        context.openclaw.context_engine_slot.as_deref(),
        context.openclaw.memory_slot.as_deref(),
    )?;
    let configured_home = context
        .openclaw
        .moon_home
        .as_deref()
        .context("OpenClaw Moon config has no moonHome")?;
    ensure!(
        paths_match(configured_home, &context.home),
        "OpenClaw moonHome does not match the runtime being updated"
    );
    let configured_binary = context
        .openclaw
        .moon_path
        .as_deref()
        .context("OpenClaw Moon config has no moonPath")?;
    ensure!(
        paths_match(configured_binary, &context.home.join("bin/moon")),
        "OpenClaw moonPath does not match the canonical Moon executable"
    );
    Ok(())
}

fn paths_match(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

pub fn apply_update(
    context: &ApplyContext,
    release: &VerifiedRelease,
    archive_bytes: &[u8],
    openclaw: &dyn OpenClawControl,
) -> Result<UpdateResult> {
    apply_update_inner(context, release, archive_bytes, openclaw, None)
}

fn apply_update_inner(
    context: &ApplyContext,
    release: &VerifiedRelease,
    archive_bytes: &[u8],
    openclaw: &dyn OpenClawControl,
    crash_after: Option<UpdatePhase>,
) -> Result<UpdateResult> {
    validate_updater_identity(context)?;
    if recover_pending_update(context, openclaw)? {
        return fail(
            "interrupted_update_recovered",
            "the interrupted update was recovered; rerun the canonical Moon command to update the restored runtime",
        );
    }
    let plan = preflight_update(context, release, archive_bytes, openclaw)?;
    if plan.from_version == plan.to_version {
        openclaw.wait_ready(Duration::from_secs(60))?;
        openclaw.validate(&plan.to_version, &context.openclaw)?;
        return Ok(UpdateResult {
            ok: true,
            changed: false,
            from_version: plan.from_version.clone(),
            to_version: plan.to_version,
            canonical_executable: plan.canonical_executable,
            schema_before: plan.database_schema_before,
            schema_after: plan.database_schema_before,
            adapter_version: release.manifest.moon_version.clone(),
            gateway_reachable: true,
            rollback_bundle: None,
            transaction_id: None,
            verified_key_ids: release.verified_key_ids.clone(),
            warnings: duplicate_warnings(context),
        });
    }
    openclaw.verify_slots(&context.openclaw)?;
    let asset = release.asset_for_current_target()?;

    let mut lock = UpdateLock::acquire(&context.home)?;
    // Another process may have failed between the first recovery check and lock acquisition.
    if has_incomplete_update(&context.home)? {
        recover_incomplete_update(context, openclaw)?;
        lock.release()?;
        return fail(
            "interrupted_update_recovered",
            "the interrupted update was recovered; rerun the canonical Moon command to update the restored runtime",
        );
    }
    let transaction_id = lock.transaction_id.clone();
    let journal_path = context
        .home
        .join("update/journals")
        .join(format!("{transaction_id}.json"));
    create_private_dir_all(journal_path.parent().expect("journal parent"))?;
    let mut journal = UpdateJournal {
        schema_version: UPDATE_SCHEMA,
        transaction_id: transaction_id.clone(),
        pid: std::process::id(),
        started_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        from_version: plan.from_version.clone(),
        to_version: plan.to_version.clone(),
        target: plan.target.clone(),
        manifest_sha256: sha256_hex(&release.manifest_bytes),
        verified_key_ids: release.verified_key_ids.clone(),
        phase: UpdatePhase::Ownership,
        changed: false,
        gateway_stopped: false,
        current_switched: false,
        candidate_gateway_started: false,
        schema_before: plan.database_schema_before,
        schema_after: None,
        prior_release: None,
        target_release: None,
        backup_path: None,
        error_code: None,
    };
    persist_journal(&journal_path, &journal)?;
    inject_crash(crash_after, journal.phase)?;

    let operation = (|| -> Result<UpdateResult> {
        let health_before = healthy_runtime(context)?;
        ensure!(
            health_before.leased_embeddings == 0,
            "active embedding leases block an update"
        );
        ensure_learning_quiescent(&context.home.join("state/moon.sqlite"))?;
        journal.phase = UpdatePhase::Preflight;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        let stage = context.home.join("update/staging").join(&transaction_id);
        create_private_dir_all(stage.parent().expect("staging parent"))?;
        extract_verified_archive(archive_bytes, asset, &stage)?;
        journal.phase = UpdatePhase::FetchVerified;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        validate_candidate(context, &stage, asset).map_err(|error| UpdateFailure {
            code: "candidate_failed",
            message: format!("isolated candidate validation failed: {error:#}"),
        })?;
        let target_release = materialize_release(context, &stage, asset)?;
        journal.target_release = Some(target_release.clone());
        journal.phase = UpdatePhase::CandidateValidated;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        let prior_release = ensure_prior_release(context, &transaction_id)?;
        journal.prior_release = Some(prior_release.clone());
        // Record restart intent before stopping: shutdown may succeed even when
        // the command or the subsequent worker-quiescence check fails.
        journal.gateway_stopped = true;
        persist_journal(&journal_path, &journal)?;
        openclaw.stop()?;
        journal.phase = UpdatePhase::Quiesced;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        // The restoration snapshot must include every write accepted before shutdown.
        let health_before = healthy_runtime(context)?;
        ensure!(
            health_before.leased_embeddings == 0,
            "active embedding leases block an update"
        );
        ensure_learning_quiescent(&context.home.join("state/moon.sqlite"))?;
        let backup =
            create_rollback_bundle(context, release, &plan, &health_before, &transaction_id)
                .map_err(|error| UpdateFailure {
                    code: "backup_failed",
                    message: format!("rollback bundle creation failed: {error:#}"),
                })?;
        journal.backup_path = Some(backup.clone());
        journal.phase = UpdatePhase::RollbackReady;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        // This is intent, not just a completion marker: switching several paths
        // and installing the skill can fail after the first pointer changes.
        journal.current_switched = true;
        journal.changed = true;
        persist_journal(&journal_path, &journal)?;
        switch_current(context, &target_release, &transaction_id)?;
        install_skill(
            &target_release.join("skill/SKILL.md"),
            &context.skill_path,
            &transaction_id,
            &backup,
        )?;
        journal.phase = UpdatePhase::Switched;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        run_migration(context)?;
        journal.phase = UpdatePhase::Migrated;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        verify_installed_identity(context, asset).map_err(|error| UpdateFailure {
            code: "version_identity_failed",
            message: format!("installed release identity verification failed: {error:#}"),
        })?;
        let health_after = healthy_installed_runtime(context)?;
        ensure_queue_preserved(&health_before, &health_after)?;
        verify_learning_jobs(
            &context.home.join("state/moon.sqlite"),
            &read_learning_snapshot(&backup)?,
        )?;
        ensure_learning_quiescent(&context.home.join("state/moon.sqlite"))?;
        journal.schema_after = Some(health_after.schema_version);
        let snapshot_after = inspect_openclaw_config_at(context.openclaw.config_path.as_deref())?;
        ensure!(
            snapshot_after.context_engine_slot == context.openclaw.context_engine_slot
                && snapshot_after.memory_slot == context.openclaw.memory_slot,
            "OpenClaw Moon slots changed during update"
        );
        let fingerprint = backup.join("candidate-database.sha256");
        write_new_file(
            &fingerprint,
            database_fingerprint(
                &learning_connection(&context.home.join("state/moon.sqlite"))?,
                &backup,
            )?
            .as_bytes(),
            0o600,
        )?;
        sync_parent(&fingerprint)?;
        // Starting may partially succeed even when the host command fails.
        // Persist intent before any candidate worker can acknowledge new work.
        journal.candidate_gateway_started = true;
        persist_journal(&journal_path, &journal)?;
        openclaw.start()?;
        openclaw.wait_ready(Duration::from_secs(60))?;
        openclaw
            .validate(&plan.to_version, &snapshot_after)
            .map_err(|error| UpdateFailure {
                code: "plugin_validation_failed",
                message: format!("OpenClaw Moon plugin validation failed: {error:#}"),
            })?;
        run_local_canary(context)?;
        journal.gateway_stopped = false;
        journal.phase = UpdatePhase::PostSwitchVerified;
        persist_journal(&journal_path, &journal)?;
        inject_crash(crash_after, journal.phase)?;

        journal.phase = UpdatePhase::Committed;
        persist_journal(&journal_path, &journal)?;
        lock.release()?;
        Ok(UpdateResult {
            ok: true,
            changed: true,
            from_version: plan.from_version.clone(),
            to_version: plan.to_version.clone(),
            canonical_executable: context.home.join("bin/moon"),
            schema_before: journal.schema_before,
            schema_after: journal.schema_after,
            adapter_version: plan.to_version.clone(),
            gateway_reachable: true,
            rollback_bundle: Some(backup),
            transaction_id: Some(transaction_id.clone()),
            verified_key_ids: release.verified_key_ids.clone(),
            warnings: duplicate_warnings(context),
        })
    })();

    match operation {
        Ok(result) => Ok(result),
        Err(error) => {
            if error_code(&error) == Some("injected_crash") {
                return Err(error);
            }
            let original_code = error_code(&error).unwrap_or("operation_failed");
            journal.error_code = Some(original_code.to_owned());
            if journal.gateway_stopped || journal.current_switched {
                match rollback_update(context, &mut journal, &journal_path, openclaw) {
                    Ok(()) => {
                        journal.phase = UpdatePhase::RolledBack;
                        journal.gateway_stopped = false;
                        persist_journal(&journal_path, &journal)?;
                        lock.release()?;
                        fail(
                            "rollback_completed",
                            format!("update failed and the prior runtime was restored: {error:#}"),
                        )
                    }
                    Err(rollback_error) => {
                        journal.phase = UpdatePhase::RollbackFailed;
                        journal.error_code = Some("rollback_failed".to_owned());
                        persist_journal(&journal_path, &journal)?;
                        fail(
                            "rollback_failed",
                            format!(
                                "update failed ({error:#}) and rollback also failed ({rollback_error:#})"
                            ),
                        )
                    }
                }
            } else {
                journal.phase = UpdatePhase::RolledBack;
                persist_journal(&journal_path, &journal)?;
                lock.release()?;
                Err(error)
            }
        }
    }
}

fn validate_updater_identity(context: &ApplyContext) -> Result<()> {
    if !context.identity.canonical {
        return fail(
            "shadowed_executable",
            format!(
                "updates must run through the canonical executable {}",
                context.identity.canonical_executable
            ),
        );
    }
    if context.identity.git_dirty != Some(false) {
        return fail(
            "version_identity_failed",
            "the running updater does not have clean release provenance",
        );
    }
    Ok(())
}

fn inject_crash(requested: Option<UpdatePhase>, current: UpdatePhase) -> Result<()> {
    if requested == Some(current) {
        fail(
            "injected_crash",
            format!("injected crash after phase {current:?}"),
        )
    } else {
        Ok(())
    }
}

#[derive(Debug)]
struct UpdateLock {
    path: PathBuf,
    transaction_id: String,
    released: bool,
}

impl UpdateLock {
    fn acquire(home: &Path) -> Result<Self> {
        let update_dir = home.join("update");
        create_private_dir_all(&update_dir)?;
        let path = update_dir.join("update.lock");
        if path.exists() {
            let bytes = read_bounded_file(&path, 16 * 1024)?;
            let existing: LockDocument =
                serde_json::from_slice(&bytes).context("existing update lock is invalid")?;
            if pid_is_alive(existing.pid) {
                return fail(
                    "update_locked",
                    format!(
                        "Moon update {} is already active under PID {}",
                        existing.transaction_id, existing.pid
                    ),
                );
            }
            fs::remove_file(&path).context("failed to reclaim stale update lock")?;
        }
        let transaction_id = format!(
            "{}-{:032x}",
            chrono::Utc::now().format("%Y%m%dT%H%M%SZ"),
            rand::random::<u128>()
        );
        let document = LockDocument {
            schema_version: UPDATE_SCHEMA,
            transaction_id: transaction_id.clone(),
            pid: std::process::id(),
            started_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        };
        write_new_file(&path, &serde_json::to_vec(&document)?, 0o600)?;
        Ok(Self {
            path,
            transaction_id,
            released: false,
        })
    }

    fn release(&mut self) -> Result<()> {
        if !self.released {
            fs::remove_file(&self.path).context("failed to release update lock")?;
            self.released = true;
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockDocument {
    schema_version: u32,
    transaction_id: String,
    pid: u32,
    started_at: String,
}

fn persist_journal(path: &Path, journal: &UpdateJournal) -> Result<()> {
    let bytes = serde_json::to_vec(journal)?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    if temporary.exists() {
        fs::remove_file(&temporary).context("failed to clear stale journal temporary file")?;
    }
    write_new_file(&temporary, &bytes, 0o600)?;
    fs::rename(&temporary, path).with_context(|| format!("failed to commit {}", path.display()))?;
    sync_parent(path)
}

fn incomplete_journals(home: &Path) -> Result<Vec<(PathBuf, UpdateJournal)>> {
    let directory = home.join("update/journals");
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut paths = fs::read_dir(&directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|value| value == "json"))
        .collect::<Vec<_>>();
    paths.sort();
    let mut journals = Vec::new();
    for path in paths {
        let bytes = read_bounded_file(&path, 128 * 1024)?;
        let journal: UpdateJournal = serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid update journal {}", path.display()))?;
        ensure!(
            journal.schema_version == UPDATE_SCHEMA,
            "unsupported update journal schema"
        );
        journals.push((path, journal));
    }
    let current = fs::canonicalize(home.join("current")).ok();
    let completed_at = journals
        .iter()
        .filter_map(|(_, journal)| {
            let version = match journal.phase {
                UpdatePhase::Committed => &journal.to_version,
                UpdatePhase::RolledBack => &journal.from_version,
                _ => return None,
            };
            let release = fs::canonicalize(home.join("releases").join(version)).ok()?;
            if current.as_ref() != Some(&release) {
                return None;
            }
            chrono::DateTime::parse_from_rfc3339(&journal.started_at).ok()
        })
        .max();
    let mut incomplete = Vec::new();
    for (path, journal) in journals {
        if matches!(
            journal.phase,
            UpdatePhase::Committed | UpdatePhase::RolledBack
        ) {
            continue;
        }
        let started = chrono::DateTime::parse_from_rfc3339(&journal.started_at)?;
        // A later completed transaction that owns current supersedes old
        // recovery evidence. Restoring that old snapshot would lose new data.
        if completed_at.is_some_and(|completed| started < completed) {
            continue;
        }
        if completed_at == Some(started) {
            return fail(
                "recovery_ambiguous",
                "completed and incomplete updates have the same timestamp; refusing ambiguous recovery",
            );
        }
        incomplete.push((path, journal));
    }
    Ok(incomplete)
}

pub fn has_incomplete_update(home: &Path) -> Result<bool> {
    Ok(!incomplete_journals(home)?.is_empty())
}

/// Recover only after the operator has authorised gateway downtime and restoration.
/// The caller must restart the canonical command afterwards, since recovery may
/// switch away from the executable and schema of the current process.
pub fn recover_pending_update(
    context: &ApplyContext,
    openclaw: &dyn OpenClawControl,
) -> Result<bool> {
    validate_updater_identity(context)?;
    if !has_incomplete_update(&context.home)? {
        return Ok(false);
    }
    let mut lock = UpdateLock::acquire(&context.home)?;
    recover_incomplete_update(context, openclaw)?;
    lock.release()?;
    Ok(true)
}

fn recover_incomplete_update(context: &ApplyContext, openclaw: &dyn OpenClawControl) -> Result<()> {
    let journals = incomplete_journals(&context.home)?;
    let current = fs::canonicalize(context.home.join("current")).ok();
    let owners = journals
        .iter()
        .filter(|(_, journal)| {
            journal.gateway_stopped
                || journal.current_switched
                || current.as_ref().is_some_and(|current| {
                    fs::canonicalize(context.home.join("releases").join(&journal.to_version))
                        .ok()
                        .as_ref()
                        == Some(current)
                })
        })
        .count();
    if owners > 1 {
        return fail(
            "recovery_ambiguous",
            "multiple incomplete updates may own the runtime; refusing ambiguous recovery",
        );
    }
    for (path, mut journal) in journals {
        if journal.pid != std::process::id() && pid_is_alive(journal.pid) {
            return fail(
                "update_locked",
                format!(
                    "incomplete update {} is still active",
                    journal.transaction_id
                ),
            );
        }
        if (journal.gateway_stopped || journal.current_switched)
            && let Ok(current) = fs::canonicalize(context.home.join("current"))
        {
            let owned = [&journal.from_version, &journal.to_version]
                .iter()
                .any(|version| {
                    fs::canonicalize(context.home.join("releases").join(version))
                        .ok()
                        .as_ref()
                        == Some(&current)
                });
            ensure!(
                owned,
                "incomplete update does not own the current release; refusing ambiguous recovery"
            );
        }
        // Older journals wrote the switch flag after changing current. Infer
        // that narrow case only when the pointer names this journal's target.
        let target = context.home.join("releases").join(&journal.to_version);
        if !journal.current_switched
            && !journal.changed
            && journal.from_version != journal.to_version
            && fs::canonicalize(context.home.join("current"))
                .ok()
                .zip(fs::canonicalize(&target).ok())
                .is_some_and(|(current, target)| current == target)
        {
            ensure!(
                journal.prior_release.is_some() && journal.backup_path.is_some(),
                "switched runtime has no complete rollback evidence"
            );
            journal.current_switched = true;
            journal.target_release = Some(target);
            persist_journal(&path, &journal)?;
        }
        if journal.current_switched
            && journal.phase != UpdatePhase::RollbackReady
            && journal.prior_release.as_deref().is_some_and(|prior| {
                fs::canonicalize(context.home.join("current"))
                    .ok()
                    .zip(fs::canonicalize(prior).ok())
                    .is_some_and(|(current, prior)| current == prior)
            })
        {
            return fail(
                "recovery_ambiguous",
                "the prior release is already selected but rollback completion was not recorded; preserve the database and inspect recovery evidence before proceeding",
            );
        }
        if journal.gateway_stopped || journal.current_switched {
            let mut recovery_context = context.clone();
            if let Some(backup) = &journal.backup_path {
                let bytes =
                    read_bounded_file(&backup.join("openclaw-moon.json"), MAX_CONFIG_BYTES)?;
                recovery_context.openclaw = serde_json::from_slice(&bytes)
                    .context("rollback integration snapshot is invalid")?;
                ensure!(
                    recovery_context.openclaw.config_path == context.openclaw.config_path,
                    "select the original OpenClaw profile before recovering this update"
                );
                validate_openclaw_snapshot(&recovery_context)?;
            }
            rollback_update(&recovery_context, &mut journal, &path, openclaw).map_err(|error| {
                UpdateFailure {
                    code: "rollback_failed",
                    message: format!(
                        "failed to recover incomplete update {}: {error:#}",
                        journal.transaction_id
                    ),
                }
            })?;
        }
        journal.phase = UpdatePhase::RolledBack;
        journal.gateway_stopped = false;
        journal.error_code = Some("interrupted_update_recovered".to_owned());
        persist_journal(&path, &journal)?;
    }
    Ok(())
}

// Read ordinary tables directly so recovery can inspect a newer schema without
// asking the old Store implementation to open or migrate it. No content or
// provider diagnostics enter this checkpoint: only identifiers and row hashes.
const LEARNING_JOB_TABLES: &[(&str, &str, &str)] = &[
    ("weekly_attempts", "status='leased'", "lease_until_ms"),
    ("learning_runs", "status='prepared'", "lease_until_ms"),
    ("source_learning_jobs", "status='leased'", "lease_until_ms"),
    ("topic_jobs", "status='leased'", "lease_until_ms"),
    ("l1_intake_jobs", "status='leased'", "available_at_ms"),
    (
        "relationship_jobs",
        "lease_token IS NOT NULL",
        "available_at_ms",
    ),
    (
        "knowledge_review_attempts",
        "status='leased'",
        "lease_until_ms",
    ),
];

// Supporting ledgers/dependencies are part of recoverable jobs too: preserving
// a proposal while losing its dependency snapshot would not preserve its work.
const LEARNING_CHECKPOINT_TABLES: &[(&str, &str)] = &[
    ("learning_daily_calls", "json_array(day,kind)"),
    ("weekly_occurrences", "occurrence"),
    ("weekly_batches", "CAST(id AS TEXT)"),
    ("weekly_batch_sources", "json_array(batch_id,source_id)"),
    ("weekly_batch_documents", "json_array(batch_id,document_id)"),
    ("weekly_attempts", "token"),
    ("weekly_slots", "json_array(occurrence,batch_id)"),
    ("weekly_seen", "CAST(document_id AS TEXT)"),
    ("weekly_topic_sizes", "CAST(document_id AS TEXT)"),
    ("weekly_category_sizes", "json_array(category_id,revision)"),
    ("weekly_categories", "id"),
    (
        "weekly_category_revisions",
        "json_array(category_id,revision)",
    ),
    (
        "weekly_category_members",
        "json_array(category_id,revision,document_id)",
    ),
    (
        "weekly_category_origins",
        "json_array(category_id,revision,source_id)",
    ),
    ("weekly_category_redirects", "json_array(old_id,new_id)"),
    ("weekly_topic_revisions", "revision_id"),
    ("vault_relationships", "json_array(from_id,to_id)"),
    ("relationship_jobs", "CAST(id AS TEXT)"),
    ("relationship_pending", "CAST(document_id AS TEXT)"),
    ("relationship_terms", "json_array(term,document_id)"),
    ("relationship_discovery", "CAST(singleton AS TEXT)"),
    (
        "relationship_discovery_windows",
        "CAST(document_id AS TEXT)",
    ),
    ("relationship_nights", "occurrence"),
    ("relationship_night_jobs", "json_array(occurrence,job_id)"),
    ("relationship_receipts", "json_array(job_id,lease_token)"),
    ("knowledge_review_jobs", "job_id"),
    ("knowledge_review_attempts", "json_array(job_id,occurrence)"),
    ("privacy_revision", "CAST(id AS TEXT)"),
    ("master_discord_principals", "principal"),
    ("learning_runs", "run_id"),
    ("l1_intake_jobs", "CAST(evidence_id AS TEXT)"),
    ("vault_explicit_intake", "CAST(evidence_id AS TEXT)"),
    ("vault_write_receipts", "CAST(evidence_id AS TEXT)"),
    ("vault_write_revisions", "CAST(document_id AS TEXT)"),
    ("source_learning_jobs", "job_id"),
    ("topic_jobs", "job_id"),
    (
        "learning_processed_evidence",
        "CAST(evidence_session_id AS TEXT)",
    ),
    ("learning_reviews", "CAST(id AS TEXT)"),
    (
        "learning_evidence_retries",
        "CAST(evidence_session_id AS TEXT)",
    ),
    (
        "learning_retry_terms",
        "json_array(scope,term,evidence_session_id)",
    ),
    (
        "topic_dependencies",
        "json_array(job_id,kind,input_id,revision_id)",
    ),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct LearningTableSnapshot {
    columns: Vec<String>,
    rows: BTreeMap<String, String>,
}

type LearningSnapshot = BTreeMap<String, LearningTableSnapshot>;

fn learning_connection(database: &Path) -> Result<rusqlite::Connection> {
    ensure!(
        fs::symlink_metadata(database)?.file_type().is_file(),
        "learning checkpoint requires a regular database file"
    );
    let connection = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
    Ok(connection)
}

// A fresh online backup includes committed WAL pages and works with an unknown
// candidate schema. A WAL checkpoint alone does not change this fingerprint.
fn database_fingerprint(connection: &rusqlite::Connection, scratch: &Path) -> Result<String> {
    let snapshot = tempfile::Builder::new()
        .prefix(".candidate-check-")
        .tempdir_in(scratch)?;
    let image = snapshot.path().join("moon.sqlite");
    connection.backup(rusqlite::MAIN_DB, &image, rusqlite::backup::NO_PROGRESS)?;
    let mut digest = Sha256::new();
    std::io::copy(&mut File::open(image)?, &mut digest)?;
    Ok(hex::encode(digest.finalize()))
}

fn has_table(connection: &rusqlite::Connection, name: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
        [name],
        |row| row.get(0),
    )?)
}

fn ensure_learning_quiescent(database: &Path) -> Result<()> {
    let connection = learning_connection(database)?;
    let now = chrono::Utc::now().timestamp_millis();
    for (table, leased, expiry) in LEARNING_JOB_TABLES {
        if !has_table(&connection, table)? {
            continue;
        }
        let active: bool = connection.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {leased} AND {expiry}>?1)"),
            [now],
            |row| row.get(0),
        )?;
        if active {
            return fail(
                "active_learning_lease",
                format!("active {table} lease blocks update or database restoration"),
            );
        }
    }
    Ok(())
}

fn ensure_learning_quiescent_before_restore(database: &Path) -> Result<()> {
    match ensure_learning_quiescent(database) {
        Ok(()) => Ok(()),
        Err(error) if learning_database_is_corrupt(&error) => {
            // Called only after Gateway and Moon writers have stopped. A
            // broken migration must remain recoverable when SQLite cannot
            // read its lease tables at all; other inspection errors fail shut.
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn learning_database_is_corrupt(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<rusqlite::Error>()
        .is_some_and(|error| {
            matches!(
                error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
            )
        })
}

fn learning_snapshot(
    database: &Path,
    previous: Option<&LearningSnapshot>,
) -> Result<LearningSnapshot> {
    use rusqlite::types::ValueRef;
    let connection = learning_connection(database)?;
    let transaction = connection.unchecked_transaction()?;
    let mut snapshot = BTreeMap::new();
    for (table, key) in LEARNING_CHECKPOINT_TABLES {
        if previous.is_some_and(|previous| !previous.contains_key(*table)) {
            continue;
        }
        if !has_table(&transaction, table)? {
            ensure!(previous.is_none(), "migration removed a learning job table");
            continue;
        }
        let available = transaction
            .prepare(&format!("PRAGMA table_info({table})"))?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let columns = match previous.and_then(|previous| previous.get(*table)) {
            Some(before) => {
                ensure!(
                    before
                        .columns
                        .iter()
                        .all(|column| available.contains(column)),
                    "migration removed a learning job column"
                );
                before.columns.clone()
            }
            None => available,
        };
        let projection = columns
            .iter()
            .map(|name| format!("\"{}\"", name.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(",");
        let mut statement = transaction.prepare(&format!(
            "SELECT {key},{projection} FROM {table} ORDER BY {key}"
        ))?;
        let mut rows = statement.query([])?;
        let mut hashes = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let mut hash = Sha256::new();
            for index in 1..=columns.len() {
                let (kind, bytes) = match row.get_ref(index)? {
                    ValueRef::Null => (0_u8, Vec::new()),
                    ValueRef::Integer(value) => (1, value.to_le_bytes().to_vec()),
                    ValueRef::Real(value) => (2, value.to_le_bytes().to_vec()),
                    ValueRef::Text(value) => (3, value.to_vec()),
                    ValueRef::Blob(value) => (4, value.to_vec()),
                };
                hash.update([kind]);
                hash.update((bytes.len() as u64).to_le_bytes());
                hash.update(bytes);
            }
            let mut key: String = row.get(0)?;
            if matches!(*table, "learning_retry_terms" | "master_discord_principals") {
                // These keys can reveal private evidence or channel identities.
                key = sha256_hex(key.as_bytes());
            }
            hashes.insert(key, hex::encode(hash.finalize()));
        }
        snapshot.insert(
            (*table).to_owned(),
            LearningTableSnapshot {
                columns,
                rows: hashes,
            },
        );
    }
    Ok(snapshot)
}

fn read_learning_snapshot(backup: &Path) -> Result<LearningSnapshot> {
    Ok(serde_json::from_slice(&read_bounded_file(
        &backup.join("learning-jobs.json"),
        MAX_ARCHIVE_BYTES,
    )?)?)
}

fn verify_learning_jobs(database: &Path, previous: &LearningSnapshot) -> Result<()> {
    if learning_snapshot(database, Some(previous))? != *previous {
        return fail(
            "learning_jobs_changed",
            "migration changed existing learning jobs or review proposals",
        );
    }
    Ok(())
}

fn healthy_runtime(context: &ApplyContext) -> Result<crate::model::HealthReport> {
    let database = context.home.join("state/moon.sqlite");
    if bridge::uses_prior_reader(context) {
        return bridge::prior_health(context, &database);
    }
    let store = crate::Store::open_existing(&database, context.dimensions).map_err(|error| {
        UpdateFailure {
            code: "unhealthy_runtime",
            message: format!("Moon runtime could not be opened safely: {error:#}"),
        }
    })?;
    let health = store.health().map_err(|error| UpdateFailure {
        code: "unhealthy_runtime",
        message: format!("Moon health check failed: {error:#}"),
    })?;
    if !health.ok {
        return fail("unhealthy_runtime", "Moon health is not ok");
    }
    Ok(health)
}

#[derive(Debug, Deserialize)]
struct InstalledHealthReport {
    ok: bool,
    schema_version: i64,
    failed_embeddings: usize,
    dead_embeddings: usize,
}

fn healthy_installed_runtime(context: &ApplyContext) -> Result<InstalledHealthReport> {
    healthy_installed_database(context, &context.home.join("state/moon.sqlite"))
}

fn healthy_installed_database(
    context: &ApplyContext,
    database: &Path,
) -> Result<InstalledHealthReport> {
    let binary = context.home.join("bin/moon");
    let home = context.home.to_string_lossy().into_owned();
    let database = database.to_string_lossy().into_owned();
    let dimensions = context.dimensions.to_string();
    let output = run_bounded(
        &binary,
        &[
            "--home",
            &home,
            "--database",
            &database,
            "--dimensions",
            &dimensions,
            "--json",
            "health",
        ],
        128 * 1024,
    )
    .map_err(|error| UpdateFailure {
        code: "unhealthy_runtime",
        message: format!("installed Moon health check failed: {error:#}"),
    })?;
    let health: InstalledHealthReport =
        serde_json::from_slice(&output).map_err(|error| UpdateFailure {
            code: "unhealthy_runtime",
            message: format!("installed Moon health output is invalid: {error:#}"),
        })?;
    if !health.ok {
        return fail("unhealthy_runtime", "installed Moon health is not ok");
    }
    Ok(health)
}

fn validate_candidate(context: &ApplyContext, stage: &Path, asset: &ReleaseAsset) -> Result<()> {
    let binary = stage.join("bin/moon");
    let output = run_bounded(&binary, &["--json", "--version"], 64 * 1024)?;
    let identity: VersionInfo =
        serde_json::from_slice(&output).context("candidate returned invalid version identity")?;
    ensure!(
        identity.ok && identity.name == "moon",
        "candidate is not Moon"
    );
    ensure!(
        identity.version == asset.bundle.moon_version
            && identity.git_commit == asset.bundle.git_commit
            && identity.build_target == asset.bundle.target
            && identity.bundle_format == asset.bundle.bundle_format
            && identity.build_profile == "release"
            && identity.git_dirty == Some(false),
        "candidate identity does not match the verified manifest"
    );
    let isolated_parent = context.home.join("update/candidate-homes");
    create_private_dir_all(&isolated_parent)?;
    let isolated = tempfile::Builder::new()
        .prefix("candidate-")
        .tempdir_in(&isolated_parent)?;
    let home = isolated.path().to_string_lossy().into_owned();
    let database = isolated
        .path()
        .join("state/moon.sqlite")
        .to_string_lossy()
        .into_owned();
    let dimensions = context.dimensions.to_string();
    run_bounded(
        &binary,
        &[
            "--home",
            &home,
            "--database",
            &database,
            "--dimensions",
            &dimensions,
            "--json",
            "init",
        ],
        128 * 1024,
    )?;
    let health = run_bounded(
        &binary,
        &[
            "--home",
            &home,
            "--database",
            &database,
            "--dimensions",
            &dimensions,
            "--json",
            "health",
        ],
        128 * 1024,
    )?;
    let health: Value = serde_json::from_slice(&health)?;
    ensure!(
        health.get("ok").and_then(Value::as_bool) == Some(true),
        "candidate health failed"
    );
    run_bounded(
        &binary,
        &[
            "--home",
            &home,
            "--database",
            &database,
            "--dimensions",
            &dimensions,
            "--json",
            "remember",
            "--content",
            "Moon isolated update canary",
            "--scope",
            "update-canary",
        ],
        128 * 1024,
    )?;
    let search = run_bounded(
        &binary,
        &[
            "--home",
            &home,
            "--database",
            &database,
            "--dimensions",
            &dimensions,
            "--json",
            "search",
            "--query",
            "isolated update canary",
            "--mode",
            "lexical",
        ],
        128 * 1024,
    )?;
    let search: Value = serde_json::from_slice(&search)?;
    ensure!(
        search.as_array().is_some_and(|hits| !hits.is_empty()),
        "candidate lexical canary returned no result"
    );
    Ok(())
}

fn ensure_prior_release(context: &ApplyContext, transaction_id: &str) -> Result<PathBuf> {
    let release = context
        .home
        .join("releases")
        .join(&context.identity.version);
    if release.is_dir() {
        verify_release_root_identity(&release, &context.identity)?;
        return Ok(release);
    }
    create_private_dir_all(release.parent().expect("release parent"))?;
    let staging = context
        .home
        .join("update/staging")
        .join(format!("prior-{transaction_id}"));
    ensure!(!staging.exists(), "prior-release staging already exists");
    create_private_dir(&staging)?;
    create_private_dir_all(&staging.join("bin"))?;
    copy_regular_file(
        &PathBuf::from(&context.identity.executable),
        &staging.join("bin/moon"),
        0o755,
    )?;
    copy_tree(
        &fs::canonicalize(context.home.join("openclaw-plugin"))?,
        &staging.join("openclaw-plugin"),
    )?;
    if context.skill_path.is_file() {
        copy_tree(skill_root(&context.skill_path)?, &staging.join("skill"))?;
    }
    fs::rename(&staging, &release).context("failed to materialize prior release")?;
    sync_parent(&release)?;
    verify_release_root_identity(&release, &context.identity)?;
    Ok(release)
}

fn verify_release_root_identity(release: &Path, expected: &VersionInfo) -> Result<()> {
    let bytes = run_bounded(
        &release.join("bin/moon"),
        &["--json", "--version"],
        64 * 1024,
    )?;
    let identity: VersionInfo = serde_json::from_slice(&bytes)?;
    ensure!(
        identity.version == expected.version
            && identity.git_commit == expected.git_commit
            && identity.build_target == expected.build_target,
        "prior release identity does not match the running updater"
    );
    let package = read_bounded_file(
        &release.join("openclaw-plugin/package.json"),
        MAX_CONFIG_BYTES,
    )?;
    let package: Value = serde_json::from_slice(&package)?;
    ensure!(
        package.get("version").and_then(Value::as_str) == Some(expected.version.as_str()),
        "prior adapter version does not match the running updater"
    );
    Ok(())
}

fn create_rollback_bundle(
    context: &ApplyContext,
    release: &VerifiedRelease,
    plan: &UpdatePlan,
    health: &crate::model::HealthReport,
    transaction_id: &str,
) -> Result<PathBuf> {
    let backup = context.home.join("backups").join(transaction_id);
    ensure!(!backup.exists(), "rollback bundle already exists");
    create_private_dir_all(&backup)?;
    let database = context.home.join("state/moon.sqlite");
    let jobs = learning_snapshot(&database, None)?;
    if bridge::uses_prior_reader(context) {
        bridge::prior_backup(context, &database, &backup)?;
    } else {
        let store = crate::Store::open_existing(&database, context.dimensions)?;
        store.backup_to(&backup.join("moon.sqlite"))?;
        store.export_memories(&backup.join("memory-export.md"))?;
    }
    verify_learning_jobs(&backup.join("moon.sqlite"), &jobs)?;
    write_new_file(
        &backup.join("learning-jobs.json"),
        &serde_json::to_vec(&jobs)?,
        0o600,
    )?;
    write_new_file(
        &backup.join("health.json"),
        &serde_json::to_vec(health)?,
        0o600,
    )?;
    write_new_file(&backup.join("plan.json"), &serde_json::to_vec(plan)?, 0o600)?;
    write_new_file(
        &backup.join("openclaw-moon.json"),
        &serde_json::to_vec(&context.openclaw)?,
        0o600,
    )?;
    write_new_file(
        &backup.join("release-manifest.json"),
        &release.manifest_bytes,
        0o600,
    )?;
    write_new_file(
        &backup.join("release-manifest.sig.json"),
        &release.signature_bytes,
        0o600,
    )?;
    let files = backup.join("files");
    create_private_dir_all(&files.join("bin"))?;
    copy_regular_file(
        &PathBuf::from(&context.identity.executable),
        &files.join("bin/moon"),
        0o755,
    )?;
    copy_tree(
        &fs::canonicalize(context.home.join("openclaw-plugin"))?,
        &files.join("openclaw-plugin"),
    )?;
    let skill_root = skill_root(&context.skill_path)?;
    let original_exists = skill_root.exists();
    let original_hashes = if original_exists {
        copy_tree(skill_root, &files.join("skill"))?;
        checked_skill_hashes(&files.join("skill"))?
    } else {
        BTreeMap::new()
    };
    write_new_file(
        &backup.join("skill-layout.json"),
        &serde_json::to_vec(&SkillLayout {
            schema_version: 1,
            original_path: Some(std::path::absolute(&context.skill_path)?),
            original_exists,
            original_hashes,
            installed_hashes: None,
            managed_paths: BTreeSet::new(),
        })?,
        0o600,
    )?;
    let hashes = hash_tree(&files)?;
    write_new_file(
        &backup.join("file-hashes.json"),
        &serde_json::to_vec(&hashes)?,
        0o600,
    )?;
    let verified = if bridge::uses_prior_reader(context) {
        bridge::prior_health(context, &backup.join("moon.sqlite"))?
    } else {
        crate::Store::open_existing(backup.join("moon.sqlite"), context.dimensions)?.health()?
    };
    ensure!(verified.ok, "rollback database verification failed");
    Ok(backup)
}

fn materialize_release(
    context: &ApplyContext,
    stage: &Path,
    asset: &ReleaseAsset,
) -> Result<PathBuf> {
    let destination = context
        .home
        .join("releases")
        .join(&asset.bundle.moon_version);
    if destination.exists() {
        ensure!(
            fs::symlink_metadata(&destination)?.file_type().is_dir(),
            "retained release is not a regular directory"
        );
        ensure!(
            !paths_match(&destination, &context.home.join("current")),
            "refusing to reuse the active release"
        );
        verify_release_files(&destination, asset).context(
            "retained release does not match the verified candidate; preserve it for inspection",
        )?;
        fs::remove_dir_all(stage).context("failed to remove redundant verified staging")?;
        return Ok(destination);
    }
    create_private_dir_all(destination.parent().expect("release parent"))?;
    fs::rename(stage, &destination).context("failed to materialize target release")?;
    sync_parent(&destination)?;
    Ok(destination)
}

fn switch_current(
    context: &ApplyContext,
    target_release: &Path,
    transaction_id: &str,
) -> Result<()> {
    #[cfg(not(unix))]
    return fail(
        "unsupported_platform",
        "versioned switching requires Unix symlinks",
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let releases = context.home.join("releases");
        ensure!(
            target_release.starts_with(&releases),
            "release path is outside runtime"
        );
        let relative = Path::new("releases").join(
            target_release
                .file_name()
                .context("release directory has no version name")?,
        );
        let attempt = format!("{transaction_id}-{:032x}", rand::random::<u128>());
        let temporary = context.home.join(format!(".current-{attempt}"));
        symlink(&relative, &temporary)?;
        fs::rename(&temporary, context.home.join("current"))?;

        let bin = context.home.join("bin");
        create_private_dir_all(&bin)?;
        let moon_temp = bin.join(format!(".moon-{attempt}"));
        symlink("../current/bin/moon", &moon_temp)?;
        fs::rename(&moon_temp, bin.join("moon"))?;
        sync_parent(&bin.join("moon"))?;

        let plugin = context.home.join("openclaw-plugin");
        if fs::symlink_metadata(&plugin).is_ok_and(|metadata| !metadata.file_type().is_symlink()) {
            let retired = context
                .home
                .join("update/retired")
                .join(format!("{attempt}-openclaw-plugin"));
            create_private_dir_all(retired.parent().expect("retired parent"))?;
            fs::rename(&plugin, &retired).context("failed to retain prior adapter directory")?;
        }
        let plugin_temp = context.home.join(format!(".openclaw-plugin-{attempt}"));
        symlink("current/openclaw-plugin", &plugin_temp)?;
        fs::rename(&plugin_temp, &plugin)?;
        sync_parent(&context.home.join("current"))
    }
}

// Legacy rollback bundles only captured this file. They cannot reconstruct
// historical docs, so retain their original file-only restoration behaviour.
fn install_legacy_skill_file(
    source: &Path,
    destination: &Path,
    transaction_id: &str,
) -> Result<()> {
    let parent = destination.parent().context("skill path has no parent")?;
    fs::create_dir_all(parent)?;
    let bytes = read_bounded_file(source, MAX_CONFIG_BYTES)?;
    let temporary = parent.join(format!(".SKILL.md-{transaction_id}"));
    if temporary.exists() {
        fs::remove_file(&temporary)?;
    }
    write_new_file(&temporary, &bytes, 0o644)?;
    fs::rename(&temporary, destination)?;
    sync_parent(destination)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillLayout {
    schema_version: u32,
    #[serde(default)]
    original_path: Option<PathBuf>,
    original_exists: bool,
    original_hashes: BTreeMap<String, String>,
    installed_hashes: Option<BTreeMap<String, String>>,
    #[serde(default)]
    managed_paths: BTreeSet<String>,
}

fn skill_root(path: &Path) -> Result<&Path> {
    ensure!(
        path.file_name().is_some_and(|name| name == "SKILL.md"),
        "skill path must name SKILL.md"
    );
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .context("skill path has no directory")
}

fn validate_skill_location(path: &Path) -> Result<()> {
    let root = skill_root(path)?;
    if fs::symlink_metadata(root).is_ok() {
        checked_skill_hashes(root)?;
        ensure!(path.is_file(), "existing skill directory has no SKILL.md");
    }
    Ok(())
}

fn checked_skill_hashes(root: &Path) -> Result<BTreeMap<String, String>> {
    ensure!(
        fs::symlink_metadata(root)?.file_type().is_dir(),
        "skill root must be a physical directory"
    );
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = entry?;
        ensure!(
            entry.path().strip_prefix(root)?.to_str().is_some(),
            "skill path is not UTF-8"
        );
        ensure!(
            entry.file_type().is_dir() || entry.file_type().is_file(),
            "skill tree contains a symlink or special file"
        );
    }
    hash_tree(root)
}

fn write_skill_layout(backup: &Path, layout: &SkillLayout) -> Result<()> {
    let temporary = backup.join(format!(".skill-layout-{:032x}", rand::random::<u128>()));
    write_new_file(&temporary, &serde_json::to_vec(layout)?, 0o600)?;
    fs::rename(&temporary, backup.join("skill-layout.json"))?;
    sync_parent(&backup.join("skill-layout.json"))
}

fn read_skill_layout(backup: &Path) -> Result<Option<SkillLayout>> {
    let path = backup.join("skill-layout.json");
    if !path.exists() {
        return Ok(None);
    }
    let layout: SkillLayout = serde_json::from_slice(&read_bounded_file(&path, MAX_CONFIG_BYTES)?)?;
    ensure!(
        layout.schema_version == 1,
        "unsupported skill backup layout"
    );
    for path in layout
        .original_hashes
        .keys()
        .chain(
            layout
                .installed_hashes
                .iter()
                .flat_map(|hashes| hashes.keys()),
        )
        .chain(layout.managed_paths.iter())
    {
        ensure!(
            !path.is_empty()
                && !path.contains('\\')
                && Path::new(path)
                    .components()
                    .all(|component| matches!(component, std::path::Component::Normal(_))),
            "skill rollback path is unsafe"
        );
    }
    Ok(Some(layout))
}

fn overlay_skill_tree(source: &Path, destination: &Path) -> Result<()> {
    checked_skill_hashes(source)?;
    for entry in walkdir::WalkDir::new(source)
        .follow_links(false)
        .min_depth(1)
    {
        let entry = entry?;
        let target = destination.join(entry.path().strip_prefix(source)?);
        if entry.file_type().is_dir() {
            create_private_dir_all(&target)?;
        } else {
            if fs::symlink_metadata(&target).is_ok() {
                ensure!(
                    fs::symlink_metadata(&target)?.file_type().is_file(),
                    "skill file conflicts with an existing directory"
                );
                fs::remove_file(&target)?;
            }
            copy_regular_file(entry.path(), &target, file_mode(entry.path())?)?;
        }
    }
    Ok(())
}

fn ensure_skill_case_compatible(
    existing: &BTreeMap<String, String>,
    candidate: &BTreeMap<String, String>,
) -> Result<()> {
    let mut spellings = BTreeMap::new();
    for path in existing.keys().chain(candidate.keys()) {
        for ancestor in Path::new(path)
            .ancestors()
            .filter(|path| !path.as_os_str().is_empty())
        {
            let spelling = ancestor.to_str().context("skill path is not UTF-8")?;
            let prior = spellings.insert(spelling.to_lowercase(), spelling);
            ensure!(
                prior.is_none_or(|prior| prior == spelling),
                "skill paths collide on case-insensitive filesystems"
            );
        }
    }
    Ok(())
}

fn publish_skill_tree(
    stage: tempfile::TempDir,
    destination: &Path,
    expected: &BTreeMap<String, String>,
) -> Result<()> {
    if destination.exists() {
        ensure!(
            checked_skill_hashes(destination)? == *expected,
            "skill changed while the update was staging"
        );
    } else {
        ensure!(
            expected.is_empty(),
            "skill disappeared while the update was staging"
        );
    }
    // Keep the stage on error/crash: it may own the only copy of a concurrent
    // user edit. The update journal already records switch intent and recovery
    // restores the complete private backup if interrupted between these moves.
    let stage = stage.keep();
    if destination.exists() {
        fs::rename(destination, stage.join("previous"))?;
        sync_parent(destination)?;
    }
    fs::rename(stage.join("next"), destination)?;
    sync_parent(destination)?;
    if stage.join("previous").exists() {
        ensure!(
            checked_skill_hashes(&stage.join("previous"))? == *expected,
            "skill was edited during replacement; previous directory retained for inspection"
        );
    }
    fs::remove_dir_all(stage)?;
    Ok(())
}

fn install_skill(
    source: &Path,
    destination: &Path,
    transaction_id: &str,
    backup: &Path,
) -> Result<()> {
    let destination = skill_root(destination)?;
    let parent = destination
        .parent()
        .context("skill directory has no parent")?;
    fs::create_dir_all(parent)?;
    let existing = if destination.exists() {
        checked_skill_hashes(destination)?
    } else {
        BTreeMap::new()
    };
    let candidate = checked_skill_hashes(skill_root(source)?)?;
    let mut existing_paths = existing.clone();
    if destination.exists() {
        for entry in walkdir::WalkDir::new(destination).min_depth(1) {
            let entry = entry?;
            if entry.file_type().is_dir() {
                existing_paths.insert(
                    entry
                        .path()
                        .strip_prefix(destination)?
                        .to_str()
                        .context("skill path is not UTF-8")?
                        .to_owned(),
                    String::new(),
                );
            }
        }
    }
    ensure_skill_case_compatible(&existing_paths, &candidate)?;
    let stage = tempfile::Builder::new()
        .prefix(&format!(".moon-skill-{transaction_id}-"))
        .tempdir_in(parent)?;
    let next = stage.path().join("next");
    if destination.exists() {
        copy_tree(destination, &next)?;
    } else {
        create_private_dir(&next)?;
    }
    // Merge into a staged copy so unrelated files in the skill directory stay
    // available. The full pre-change directory remains in the rollback bundle.
    overlay_skill_tree(skill_root(source)?, &next)?;
    let mut layout =
        read_skill_layout(backup)?.context("complete skill rollback evidence is missing")?;
    ensure!(
        layout.original_hashes == existing,
        "skill changed after the rollback snapshot"
    );
    layout.installed_hashes = Some(checked_skill_hashes(&next)?);
    ensure!(
        candidate
            .iter()
            .all(|(path, hash)| layout.installed_hashes.as_ref().unwrap().get(path) == Some(hash)),
        "staged skill does not preserve candidate path spelling and content"
    );
    layout.managed_paths = candidate.into_keys().collect();
    write_skill_layout(backup, &layout)?;
    publish_skill_tree(stage, destination, &existing)
}

fn validate_skill_rollback(context: &ApplyContext, backup: &Path) -> Result<()> {
    let Some(layout) = read_skill_layout(backup)? else {
        return Ok(());
    };
    if let Some(path) = &layout.original_path {
        ensure!(
            paths_match(path, &std::path::absolute(&context.skill_path)?),
            "select the original OpenClaw skill path before recovering this update"
        );
    }
    let Some(installed) = layout.installed_hashes else {
        return Ok(());
    };
    let root = skill_root(&context.skill_path)?;
    if root.exists() {
        let current = checked_skill_hashes(root)?;
        for path in &layout.managed_paths {
            ensure!(
                current.get(path) == installed.get(path)
                    || current.get(path) == layout.original_hashes.get(path),
                "skill file changed after installation; refusing to overwrite the edit during rollback"
            );
        }
    }
    if layout.original_exists {
        ensure!(
            checked_skill_hashes(&backup.join("files/skill"))? == layout.original_hashes,
            "skill rollback snapshot was modified"
        );
    }
    Ok(())
}

fn restore_skill(context: &ApplyContext, backup: &Path, transaction_id: &str) -> Result<()> {
    let Some(layout) = read_skill_layout(backup)? else {
        let source = backup.join("files/skill/SKILL.md");
        return if source.is_file() {
            install_legacy_skill_file(&source, &context.skill_path, transaction_id)
        } else {
            Ok(())
        };
    };
    let Some(_) = layout.installed_hashes else {
        return Ok(());
    };
    validate_skill_rollback(context, backup)?;
    let root = skill_root(&context.skill_path)?;
    let parent = root.parent().context("skill directory has no parent")?;
    let stage = tempfile::Builder::new()
        .prefix(".moon-skill-rollback-")
        .tempdir_in(parent)?;
    let next = stage.path().join("next");
    let current = if root.exists() {
        checked_skill_hashes(root)?
    } else {
        BTreeMap::new()
    };
    if root.exists() {
        copy_tree(root, &next)?;
    } else if layout.original_exists {
        copy_tree(&backup.join("files/skill"), &next)?;
    } else {
        create_private_dir(&next)?;
    }
    // Roll back only paths supplied by the candidate. Unrelated additions,
    // edits and deletions in the installed directory retain their current state.
    for path in &layout.managed_paths {
        let destination = next.join(path);
        if destination.exists() {
            fs::remove_file(&destination)?;
        }
        if layout.original_hashes.contains_key(path) {
            let source = backup.join("files/skill").join(path);
            copy_regular_file(&source, &destination, file_mode(&source)?)?;
        }
    }
    publish_skill_tree(stage, root, &current)?;
    if !layout.original_exists && fs::read_dir(root)?.next().is_none() {
        fs::remove_dir(root)?;
        sync_parent(root)?;
    }
    Ok(())
}

fn run_migration(context: &ApplyContext) -> Result<()> {
    let binary = context.home.join("bin/moon");
    let home = context.home.to_string_lossy().into_owned();
    let database = context
        .home
        .join("state/moon.sqlite")
        .to_string_lossy()
        .into_owned();
    let dimensions = context.dimensions.to_string();
    run_bounded(
        &binary,
        &[
            "--home",
            &home,
            "--database",
            &database,
            "--dimensions",
            &dimensions,
            "--json",
            "init",
        ],
        128 * 1024,
    )
    .map(|_| ())
    .map_err(|error| {
        UpdateFailure {
            code: "migration_failed",
            message: format!("Moon migration failed: {error:#}"),
        }
        .into()
    })
}

fn verify_installed_identity(context: &ApplyContext, asset: &ReleaseAsset) -> Result<()> {
    let binary = context.home.join("bin/moon");
    let bytes = run_bounded(&binary, &["--json", "--version"], 64 * 1024)?;
    let identity: VersionInfo = serde_json::from_slice(&bytes)?;
    ensure!(
        identity.version == asset.bundle.moon_version
            && identity.git_commit == asset.bundle.git_commit
            && identity.build_target == asset.bundle.target
            && identity.git_dirty == Some(false),
        "installed Moon identity does not match the signed manifest"
    );
    let release_root = fs::canonicalize(context.home.join("current"))?;
    verify_release_files(&release_root, asset)
}

fn verify_release_files(release_root: &Path, asset: &ReleaseAsset) -> Result<()> {
    let manifest = read_bounded_file(
        &release_root.join("bundle-manifest.json"),
        MAX_MANIFEST_BYTES as u64,
    )?;
    asset.verify_bundle_manifest_bytes(&manifest)?;
    let expected = asset
        .bundle
        .files
        .iter()
        .map(|file| file.path.as_str())
        .chain(std::iter::once("bundle-manifest.json"))
        .collect::<BTreeSet<_>>();
    for entry in walkdir::WalkDir::new(release_root).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_dir() {
            continue;
        }
        ensure!(
            entry.file_type().is_file(),
            "retained release contains a non-file entry"
        );
        let relative = entry.path().strip_prefix(release_root)?.to_string_lossy();
        ensure!(
            expected.contains(relative.as_ref()),
            "retained release contains an unexpected file"
        );
    }
    for file in &asset.bundle.files {
        let installed = release_root.join(&file.path);
        let bytes = read_bounded_file(&installed, MAX_ARCHIVE_BYTES)?;
        asset
            .bundle
            .verify_payload_file(&file.path, file_mode(&installed)?, &bytes)?;
    }
    Ok(())
}

fn run_local_canary(context: &ApplyContext) -> Result<()> {
    let binary = context.home.join("bin/moon");
    let home = context.home.to_string_lossy().into_owned();
    let database = context
        .home
        .join("state/moon.sqlite")
        .to_string_lossy()
        .into_owned();
    let dimensions = context.dimensions.to_string();
    if context.openclaw.context_engine_slot.as_deref() != Some("moon") {
        let manifest: Value = serde_json::from_slice(&read_bounded_file(
            &context.home.join("openclaw-plugin/openclaw.plugin.json"),
            MAX_CONFIG_BYTES,
        )?)?;
        if manifest
            .pointer("/contracts/tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| tools.iter().any(|t| t == "moon_read"))
        {
            // Exercise the public SQL visibility/read path without model downloads
            // or putting synthetic records in the operator's migrated vault.
            let absent = format!("moon:pub:{:032x}:{:064x}", 0, 0);
            let result = run_bounded(
                &binary,
                &[
                    "--home",
                    &home,
                    "--database",
                    &database,
                    "--dimensions",
                    &dimensions,
                    "--json",
                    "vault",
                    "read",
                    "--reference",
                    &absent,
                ],
                4096,
            )?;
            ensure!(
                serde_json::from_slice::<Value>(&result)? == serde_json::json!({"record": null}),
                "vault exact-read canary returned an unexpected record"
            );
            return Ok(());
        }
    }
    run_bounded(
        &binary,
        &[
            "--home",
            &home,
            "--database",
            &database,
            "--dimensions",
            &dimensions,
            "--json",
            "context",
            "--query",
            "Moon post-update canary",
            "--mode",
            "hybrid",
            "--provider",
            "local",
            "--max-chars",
            "512",
        ],
        256 * 1024,
    )
    .map(|_| ())
    .map_err(|error| {
        UpdateFailure {
            code: "candidate_failed",
            message: format!("post-update Moon canary failed: {error:#}"),
        }
        .into()
    })
}

fn rollback_update(
    context: &ApplyContext,
    journal: &mut UpdateJournal,
    journal_path: &Path,
    openclaw: &dyn OpenClawControl,
) -> Result<()> {
    if journal.changed && !journal.current_switched {
        let prior = journal
            .prior_release
            .as_deref()
            .context("journal has no prior release")?;
        ensure!(
            fs::canonicalize(context.home.join("current"))? == fs::canonicalize(prior)?,
            "restored rollback no longer owns the current release"
        );
    } else if journal.current_switched {
        // The candidate gateway may already be running. Quiesce its worker
        // before changing the release or restoring SQLite and its sidecars.
        openclaw.stop()?;
        // A failed update may have briefly restarted the candidate gateway.
        // Do not overwrite an in-flight learning run when recovering it.
        ensure_learning_quiescent_before_restore(&context.home.join("state/moon.sqlite"))?;
        let backup = journal
            .backup_path
            .as_deref()
            .context("journal has no rollback bundle")?;
        let mut locked_candidate = if journal.candidate_gateway_started {
            // Ordinary operator writes (including unscoped evidence) can leave all
            // learning-job and privacy counters untouched. Older journals only
            // checkpointed those counters and cannot establish safe restoration.
            let fingerprint = read_bounded_file(&backup.join("candidate-database.sha256"), 64)
                .context("candidate database checkpoint unavailable; operator recovery required")?;
            let database = context.home.join("state/moon.sqlite");
            let connection = lock_candidate_database(&database)
                .context("candidate database cannot be locked; operator recovery required")?;
            let current = database_fingerprint(&connection, backup)
                .context("candidate database cannot be verified; operator recovery required")?;
            if current.as_bytes() != fingerprint {
                return fail(
                    "database_changed_after_restart",
                    "database changed after candidate restart; current database retained and operator recovery required",
                );
            }
            Some(connection)
        } else {
            None
        };
        validate_skill_rollback(context, backup)?;
        let prior = journal
            .prior_release
            .as_deref()
            .context("journal has no prior release")?;
        switch_current(
            context,
            prior,
            &format!("rollback-{}", journal.transaction_id),
        )?;
        restore_skill(
            context,
            backup,
            &format!("rollback-{}", journal.transaction_id),
        )?;
        restore_database(
            context,
            &backup.join("moon.sqlite"),
            &journal.transaction_id,
            locked_candidate.as_mut(),
        )?;
        // Once the prior gateway starts it can accept new writes. Make later
        // recovery availability-only before allowing that gateway to run.
        journal.current_switched = false;
        journal.changed = true;
        journal.gateway_stopped = true;
        persist_journal(journal_path, journal)?;
    }
    if journal.gateway_stopped || journal.current_switched {
        openclaw.start()?;
        openclaw.wait_ready(Duration::from_secs(60))?;
        openclaw.validate(&journal.from_version, &context.openclaw)?;
    }
    let health = healthy_installed_runtime(context)?;
    ensure!(
        journal
            .schema_before
            .is_none_or(|schema| health.schema_version == schema),
        "rollback schema does not match the pre-update schema"
    );
    Ok(())
}

fn lock_candidate_database(database: &Path) -> Result<rusqlite::Connection> {
    ensure!(
        fs::symlink_metadata(database)?.file_type().is_file(),
        "candidate database is not a regular file"
    );
    let connection = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
    // Exclusive locking mode retains the lock after COMMIT, so this connection
    // can both back up and restore without leaving a writer race between them.
    connection.execute_batch(
        "PRAGMA locking_mode=EXCLUSIVE; PRAGMA synchronous=FULL; BEGIN EXCLUSIVE; COMMIT;",
    )?;
    Ok(connection)
}

fn restore_database(
    context: &ApplyContext,
    backup: &Path,
    transaction_id: &str,
    locked_candidate: Option<&mut rusqlite::Connection>,
) -> Result<()> {
    ensure!(
        fs::symlink_metadata(backup)?.file_type().is_file(),
        "rollback database is not a regular file"
    );
    let state = context.home.join("state");
    let database = state.join("moon.sqlite");
    let staged = tempfile::Builder::new()
        .prefix(".moon-restore-")
        .tempdir_in(&state)?;
    let staged_database = staged.path().join("moon.sqlite");
    let mut source = File::open(backup)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut destination = options.open(&staged_database)?;
    std::io::copy(&mut source, &mut destination).context("failed to stage rollback database")?;
    destination.sync_all()?;
    drop(destination);
    // Use the restored release's reader: its schema may differ from this updater.
    healthy_installed_database(context, &staged_database)?;
    let preserved = state.join(format!(
        "moon.sqlite.failed-{transaction_id}-{:032x}",
        rand::random::<u128>()
    ));
    create_private_dir(&preserved)?;
    if let Some(candidate) = locked_candidate {
        let saved = preserved.join("moon.sqlite");
        candidate.backup(rusqlite::MAIN_DB, &saved, rusqlite::backup::NO_PROGRESS)?;
        set_mode(&saved, 0o600)?;
        sync_parent(&saved)?;
        // Preserve the locked inode, including for other processes waiting to
        // open it. SQLite performs the restore as one durable transaction.
        candidate.restore(
            rusqlite::MAIN_DB,
            &staged_database,
            rusqlite::backup::NO_PROGRESS,
        )?;
        return Ok(());
    }
    for name in ["moon.sqlite", "moon.sqlite-wal", "moon.sqlite-shm"] {
        let path = state.join(name);
        if fs::symlink_metadata(&path).is_ok() {
            fs::rename(&path, preserved.join(name))
                .context("failed to preserve candidate database files")?;
        }
    }
    sync_parent(&preserved.join("moon.sqlite"))?;
    fs::rename(&staged_database, &database)
        .context("failed to install validated rollback database")?;
    sync_parent(&database)
}

fn ensure_queue_preserved(
    before: &crate::model::HealthReport,
    after: &InstalledHealthReport,
) -> Result<()> {
    ensure!(after.ok, "post-update health is not ok");
    ensure!(
        after.failed_embeddings <= before.failed_embeddings
            && after.dead_embeddings <= before.dead_embeddings,
        "update introduced failed or dead embedding work"
    );
    Ok(())
}

fn required_free_space(context: &ApplyContext, archive_size: u64) -> Result<u64> {
    let database = context.home.join("state/moon.sqlite");
    let database_size = fs::metadata(database)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let installed_size = directory_size(&context.home.join("openclaw-plugin"))?.saturating_add(
        fs::metadata(&context.identity.executable)
            .map(|metadata| metadata.len())
            .unwrap_or(0),
    );
    let skill_size = directory_size(skill_root(&context.skill_path)?)?;
    Ok(archive_size
        .saturating_mul(3)
        .saturating_add(database_size.saturating_mul(4))
        .saturating_add(installed_size.saturating_mul(2))
        .saturating_add(skill_size.saturating_mul(3))
        .saturating_add(64 * 1024 * 1024))
}

#[cfg(unix)]
fn available_bytes(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let result = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) };
    ensure!(result == 0, "failed to inspect free disk space");
    let stats = unsafe { stats.assume_init() };
    let available = u128::from(stats.f_bavail) * u128::from(stats.f_frsize);
    Ok(u64::try_from(available).unwrap_or(u64::MAX))
}

#[cfg(not(unix))]
fn available_bytes(_path: &Path) -> Result<u64> {
    fail(
        "unsupported_platform",
        "disk space inspection requires Unix",
    )
}

fn ensure_openclaw_version(current: &str, minimum: &str) -> Result<()> {
    let current = numeric_version_core(current)?;
    let minimum = numeric_version_core(minimum)?;
    if current < minimum {
        return fail(
            "plugin_validation_failed",
            format!("OpenClaw {current} is older than required {minimum}"),
        );
    }
    Ok(())
}

fn ensure_os_version(minimum: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let output = run_output_bounded(
            Path::new("/usr/bin/sw_vers"),
            &["-productVersion"],
            1024,
            Duration::from_secs(5),
        )?;
        ensure!(output.status.success(), "sw_vers failed");
        let current = dotted_version(std::str::from_utf8(&output.stdout)?.trim())?;
        let minimum = dotted_version(minimum)?;
        if current < minimum {
            return fail(
                "unsupported_platform",
                format!("macOS {current} is older than required {minimum}"),
            );
        }
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let required = minimum
            .strip_prefix("glibc-")
            .context("Linux minimum_os_version must use glibc-X.Y")?;
        let current = unsafe {
            std::ffi::CStr::from_ptr(libc::gnu_get_libc_version())
                .to_str()
                .context("glibc version is not UTF-8")?
        };
        let current = dotted_version(current)?;
        let required = dotted_version(required)?;
        if current < required {
            return fail(
                "unsupported_platform",
                format!("glibc {current} is older than required {required}"),
            );
        }
    }
    #[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
    return fail(
        "unsupported_platform",
        "Moon updater does not support this operating system",
    );
    Ok(())
}

fn dotted_version(value: &str) -> Result<Version> {
    let mut components = value.split('.').collect::<Vec<_>>();
    ensure!(
        (2..=3).contains(&components.len()),
        "invalid operating-system version {value}"
    );
    while components.len() < 3 {
        components.push("0");
    }
    Version::parse(&components.join("."))
        .with_context(|| format!("invalid operating-system version {value}"))
}

fn numeric_version_core(value: &str) -> Result<Version> {
    let core = value
        .split_once('-')
        .map_or(value, |(core, _)| core)
        .split_once('+')
        .map_or_else(
            || value.split_once('-').map_or(value, |(core, _)| core),
            |(core, _)| core,
        );
    Version::parse(core).with_context(|| format!("invalid version {value}"))
}

fn duplicate_warnings(context: &ApplyContext) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Some(path) = resolve_path_executable("moon")
        && fs::canonicalize(&path).ok()
            != fs::canonicalize(&context.identity.canonical_executable).ok()
    {
        warnings.push(format!(
            "inactive Moon executable remains at {}",
            path.display()
        ));
    }
    warnings
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(source)?.file_type().is_dir(),
        "{} is not a physical directory",
        source.display()
    );
    create_private_dir_all(destination)?;
    for entry in walkdir::WalkDir::new(source).follow_links(false) {
        let entry = entry?;
        let relative = entry.path().strip_prefix(source)?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = destination.join(relative);
        if entry.file_type().is_dir() {
            create_private_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            let mode = file_mode(entry.path())?;
            copy_regular_file(entry.path(), &target, mode)?;
        } else {
            bail!("refusing to copy non-file {}", entry.path().display());
        }
    }
    Ok(())
}

fn copy_regular_file(source: &Path, destination: &Path, mode: u32) -> Result<()> {
    let bytes = read_bounded_file(source, MAX_ARCHIVE_BYTES)?;
    if let Some(parent) = destination.parent() {
        create_private_dir_all(parent)?;
    }
    write_new_file(destination, &bytes, mode)
}

fn hash_tree(root: &Path) -> Result<BTreeMap<String, String>> {
    let mut hashes = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_file() {
            let relative = entry
                .path()
                .strip_prefix(root)?
                .to_string_lossy()
                .into_owned();
            hashes.insert(
                relative,
                sha256_hex(&read_bounded_file(entry.path(), MAX_ARCHIVE_BYTES)?),
            );
        }
    }
    Ok(hashes)
}

fn directory_size(path: &Path) -> Result<u64> {
    if !path.exists() {
        return Ok(0);
    }
    let mut total = 0_u64;
    for entry in walkdir::WalkDir::new(path).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_file() {
            total = total.saturating_add(entry.metadata()?.len());
        }
    }
    Ok(total)
}

#[cfg(unix)]
fn file_mode(path: &Path) -> Result<u32> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::metadata(path)?.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn file_mode(_path: &Path) -> Result<u32> {
    Ok(0o644)
}

fn run_bounded(program: &Path, args: &[&str], limit: usize) -> Result<Vec<u8>> {
    let output = run_output_bounded(program, args, limit, Duration::from_secs(120))?;
    if !output.status.success() {
        bail!(
            "{} failed: {}",
            program.display(),
            bounded_command_error(&output)
        );
    }
    Ok(output.stdout)
}

fn run_output_bounded(
    program: &Path,
    args: &[&str],
    limit: usize,
    timeout: Duration,
) -> Result<Output> {
    use std::process::Stdio;
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to execute {}", program.display()))?;
    let mut stdout = child
        .stdout
        .take()
        .context("command stdout is unavailable")?;
    let mut stderr = child
        .stderr
        .take()
        .context("command stderr is unavailable")?;
    let stdout_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        (&mut stdout)
            .take(limit.saturating_add(1) as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        (&mut stderr)
            .take(limit.saturating_add(1) as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let status = match child.wait_timeout(timeout)? {
        Some(status) => status,
        None => {
            child.kill()?;
            let _ = child.wait();
            bail!("{} exceeded its execution timeout", program.display());
        }
    };
    let stdout = stdout_thread
        .join()
        .map_err(|_| anyhow::anyhow!("stdout reader panicked"))??;
    let stderr = stderr_thread
        .join()
        .map_err(|_| anyhow::anyhow!("stderr reader panicked"))??;
    ensure!(
        stdout.len() <= limit && stderr.len() <= limit,
        "command output exceeds size limit"
    );
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn moon_worker_is_running() -> Result<bool> {
    // Inspect executable names, never command arguments: a shell or editor can
    // mention `moon serve` without running Moon. All actual Moon processes can
    // hold SQLite state; even nominal read commands may open a migrating store.
    let output = run_output_bounded(
        Path::new("/bin/ps"),
        &["-ww", "-axo", "pid=,comm="],
        8 * 1024 * 1024,
        Duration::from_secs(5),
    )?;
    moon_processes_from_ps(&output, std::process::id())
}

fn moon_processes_from_ps(output: &Output, updater_pid: u32) -> Result<bool> {
    ensure!(output.status.success(), "process inspection failed");
    let processes =
        std::str::from_utf8(&output.stdout).context("process inspection is not UTF-8")?;
    let mut inspected = false;
    let mut active = false;
    for line in processes
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let (pid, executable) = line
            .split_once(char::is_whitespace)
            .context("process inspection row is malformed")?;
        let pid = pid
            .parse::<u32>()
            .context("process inspection PID is invalid")?;
        let executable = executable.trim();
        ensure!(
            !executable.is_empty(),
            "process inspection executable is missing"
        );
        inspected = true;
        // macOS comm includes the executable path; Linux usually reports just
        // its basename. Keeping the entire remainder also handles path spaces.
        active |= pid != updater_pid
            && Path::new(executable)
                .file_name()
                .is_some_and(|name| name == "moon");
    }
    ensure!(inspected, "process inspection returned no processes");
    Ok(active)
}

fn bounded_command_error(output: &Output) -> String {
    let bytes = if output.stderr.is_empty() {
        &output.stdout
    } else {
        &output.stderr
    };
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]);
    crate::redaction::redact_text(&text).value
}

#[cfg(unix)]
fn pid_is_alive(pid: u32) -> bool {
    let result = unsafe { libc::kill(pid as i32, 0) };
    if result == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn pid_is_alive(_pid: u32) -> bool {
    true
}

fn sync_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn validate_relative_path(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && !value.contains('\\'),
        "archive path is unsafe"
    );
    let path = Path::new(value);
    ensure!(!path.is_absolute(), "archive path must be relative");
    ensure!(
        path.components()
            .all(|component| matches!(component, Component::Normal(_))),
        "archive path contains unsafe components"
    );
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<()> {
    fs::create_dir(path).with_context(|| format!("failed to create {}", path.display()))?;
    set_mode(path, 0o700)
}

fn create_private_dir_all(path: &Path) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("failed to create {}", path.display()))?;
    set_mode(path, 0o700)
}

fn write_new_file(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("failed to create {}", path.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    set_mode(path, mode)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("failed to set permissions on {}", path.display()))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::{
        ArchiveDescriptor, BUNDLE_MANIFEST_SCHEMA, BundleFile, BundleManifest,
        RELEASE_MANIFEST_SCHEMA, ReleaseChannel, RollbackCompatibility, encode_bundle_manifest,
    };
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::sync::Mutex;
    use tar::{Builder, EntryType, Header};

    #[test]
    fn openclaw_snapshot_excludes_credentials_and_unrelated_fields() {
        let root: Value = json5::from_str(
            r#"{
              plugins: {
                entries: { moon: { enabled: true, config: {
                  moonPath: "/moon",
                  mode: "hybrid",
                  primaryModel: "vllm/local-primary",
                  fallbackModel: "openai/remote-fallback",
                  compactionModel: "vllm/local-compaction",
                  compactionReasoning: "off",
                  compactionTimeoutMs: 180000,
                  compactionMaxTokens: 4096,
                  codexProvider: "legacy-must-not-copy",
                  token: "secret"
                } } },
                slots: { contextEngine: "moon", memory: "none" }
              },
              secrets: { token: "never-copy-me" }
            }"#,
        )
        .expect("fixture");
        let config = root
            .pointer("/plugins/entries/moon/config")
            .unwrap()
            .as_object()
            .unwrap();
        let copied = allowed_moon_config_keys()
            .iter()
            .filter_map(|key| {
                config
                    .get(*key)
                    .map(|value| ((*key).to_owned(), value.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        let serialized = serde_json::to_string(&copied).unwrap();
        assert!(serialized.contains("moonPath"));
        assert!(serialized.contains("vllm/local-primary"));
        assert!(serialized.contains("openai/remote-fallback"));
        assert_eq!(copied["compactionModel"], "vllm/local-compaction");
        assert_eq!(copied["compactionReasoning"], "off");
        assert_eq!(copied["compactionTimeoutMs"], 180000);
        assert_eq!(copied["compactionMaxTokens"], 4096);
        assert!(!serialized.contains("codexProvider"));
        assert!(!serialized.contains("legacy-must-not-copy"));
        assert!(!serialized.contains("secret"));
        assert!(!serialized.contains("token"));
    }

    #[test]
    fn provider_routing_preflight_rejects_retired_settings_before_update_writes() {
        for key in [
            "codexProvider",
            "codexModel",
            "codexReasoning",
            "learningModel",
            "learningReasoning",
        ] {
            let mut fixture = transaction_fixture();
            fixture.release.manifest.moon_version = "2.4.0".to_owned();
            let config_path = fixture.context.openclaw.config_path.as_ref().unwrap();
            let mut config: Value =
                serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
            config["plugins"]["entries"]["moon"]["config"][key] =
                Value::String("private-retired-setting-value".to_owned());
            let config_bytes = serde_json::to_vec(&config).unwrap();
            fs::write(config_path, &config_bytes).unwrap();
            let openclaw = MockOpenClaw::default();
            let error = apply_update(
                &fixture.context,
                &fixture.release,
                &fixture.archive,
                &openclaw,
            )
            .expect_err("retired setting must fail preflight");
            assert_eq!(error_code(&error), Some("plugin_validation_failed"));
            let message = format!("{error:#}");
            assert!(message.contains(key));
            assert!(message.contains("docs/updating.md"));
            assert!(!message.contains("private-retired-setting-value"));
            assert!(!fixture.context.home.join("update").exists());
            assert!(openclaw.events.lock().unwrap().is_empty());
            assert_eq!(fs::read(config_path).unwrap(), config_bytes);
            let snapshot = inspect_openclaw_config_at(Some(config_path)).unwrap();
            assert!(!serde_json::to_string(&snapshot).unwrap().contains(key));
        }
    }

    #[test]
    fn provider_routing_preflight_accepts_supported_settings_and_legacy_targets() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("openclaw.json");
        fs::write(
            &config,
            "{plugins: {entries: {moon: {config: {codexModel: null}}}}}",
        )
        .unwrap();
        validate_provider_routing_transition(Some(&config), "2.3.2").unwrap();
        assert!(validate_provider_routing_transition(Some(&config), "2.4.0").is_err());
        fs::write(
            &config,
            "{plugins: {entries: {moon: {config: {primaryModel: 'vllm/local', compactionModel: 'vllm/summary', primaryReasoning: 'off'}}}}}",
        )
        .unwrap();
        validate_provider_routing_transition(Some(&config), "2.4.0").unwrap();
        validate_provider_routing_transition(Some(&config), "2.5.1").unwrap();
    }

    #[test]
    fn provider_routing_preflight_bounds_config_and_hides_parse_errors() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("openclaw.json");
        fs::write(&config, "{secret: private-malformed-config-value").unwrap();
        let error = validate_provider_routing_transition(Some(&config), "2.4.0")
            .expect_err("invalid JSON5 must fail");
        assert_eq!(error_code(&error), Some("plugin_validation_failed"));
        assert!(!format!("{error:#}").contains("private-malformed-config-value"));
        File::create(&config)
            .unwrap()
            .set_len(MAX_CONFIG_BYTES + 1)
            .unwrap();
        let error = validate_provider_routing_transition(Some(&config), "2.4.0")
            .expect_err("oversized config must fail");
        assert_eq!(error_code(&error), Some("plugin_validation_failed"));
    }

    #[test]
    fn release_urls_are_restricted_to_https_github_hosts() {
        assert!(
            validate_release_url(
                &Url::parse("https://github.com/zhuisDEV/moon/releases").unwrap(),
                false
            )
            .is_ok()
        );
        assert!(
            validate_release_url(
                &Url::parse("http://github.com/zhuisDEV/moon/releases").unwrap(),
                false
            )
            .is_err()
        );
        assert!(
            validate_release_url(&Url::parse("https://example.com/moon").unwrap(), false).is_err()
        );
        assert!(
            validate_release_url(
                &Url::parse("https://user:pass@github.com/moon").unwrap(),
                false
            )
            .is_err()
        );
    }

    #[test]
    fn archive_paths_reject_traversal_and_platform_separators() {
        assert!(validate_relative_path("bin/moon").is_ok());
        assert!(validate_relative_path("../moon").is_err());
        assert!(validate_relative_path("bin\\moon").is_err());
        assert!(validate_relative_path("/bin/moon").is_err());
    }

    #[test]
    fn extractor_rejects_symlinks_duplicates_and_checksum_changes() {
        let mut symlink_archive = Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name("../../outside").unwrap();
        header.set_cksum();
        symlink_archive
            .append_data(&mut header, "moon-release/bin/moon", &[][..])
            .unwrap();
        let bytes = symlink_archive.into_inner().unwrap().finish().unwrap();
        let mut asset = sample_asset();
        asset.archive.size = bytes.len() as u64;
        asset.archive.sha256 = sha256_hex(&bytes);
        let temp = tempfile::tempdir().unwrap();
        assert!(extract_verified_archive(&bytes, &asset, &temp.path().join("symlink")).is_err());

        let mut duplicate_archive = Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        append_fixture(&mut duplicate_archive, "moon-release/bin/moon", 0o755, b"x");
        append_fixture(&mut duplicate_archive, "moon-release/bin/moon", 0o755, b"x");
        let bytes = duplicate_archive.into_inner().unwrap().finish().unwrap();
        asset.archive.size = bytes.len() as u64;
        asset.archive.sha256 = sha256_hex(&bytes);
        assert!(extract_verified_archive(&bytes, &asset, &temp.path().join("duplicate")).is_err());

        let mut altered = bytes;
        altered[0] ^= 1;
        let error = extract_verified_archive(&altered, &asset, &temp.path().join("altered"))
            .expect_err("altered archive");
        assert_eq!(error_code(&error), Some("checksum_mismatch"));
    }

    #[test]
    fn skill_docs_must_exactly_match_the_verified_archive_manifest() {
        let fixture = transaction_fixture();
        let mut original = BTreeMap::new();
        let mut archive = Archive::new(GzDecoder::new(fixture.archive.as_slice()));
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry
                .path()
                .unwrap()
                .to_string_lossy()
                .strip_prefix("moon-release/")
                .unwrap()
                .to_owned();
            let mode = entry.header().mode().unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            original.insert(path, (mode, bytes));
        }
        let bundle = original.remove("bundle-manifest.json").unwrap().1;
        for mutation in ["missing", "extra", "tampered"] {
            let mut payload = original.clone();
            match mutation {
                "missing" => {
                    payload.remove("skill/docs/workflow.md");
                }
                "extra" => {
                    payload.insert(
                        "skill/docs/unlisted.md".into(),
                        (0o644, b"unlisted doc".to_vec()),
                    );
                }
                _ => {
                    payload.get_mut("skill/docs/workflow.md").unwrap().1 =
                        b"changed workflow".to_vec();
                }
            }
            let bytes = fixture_archive(&payload, &bundle);
            let mut asset = fixture.release.manifest.assets[0].clone();
            asset.archive.size = bytes.len() as u64;
            asset.archive.sha256 = sha256_hex(&bytes);
            assert!(
                extract_verified_archive(&bytes, &asset, &fixture._root.path().join(mutation))
                    .is_err(),
                "{mutation}"
            );
        }
    }

    fn sample_asset() -> ReleaseAsset {
        let files = [
            ("bin/moon", 0o755),
            ("openclaw-plugin/README.md", 0o644),
            ("openclaw-plugin/index.js", 0o644),
            ("openclaw-plugin/openclaw.plugin.json", 0o644),
            ("openclaw-plugin/package.json", 0o644),
            ("skill/SKILL.md", 0o644),
        ]
        .iter()
        .map(|(path, mode)| BundleFile {
            path: (*path).to_owned(),
            size: 1,
            sha256: sha256_hex(b"x"),
            mode: *mode,
        })
        .collect();
        let bundle = BundleManifest {
            schema_version: BUNDLE_MANIFEST_SCHEMA,
            bundle_format: 1,
            moon_version: "2.2.0".to_owned(),
            git_tag: "v2.2.0".to_owned(),
            git_commit: "a".repeat(40),
            target: current_target().to_owned(),
            minimum_os_version: test_minimum_os_version().to_owned(),
            adapter_version: "2.2.0".to_owned(),
            skill_version: "2.2.0".to_owned(),
            database_schema_min: 7,
            database_schema_max: crate::store::SCHEMA_VERSION,
            openclaw_min_version: "2026.7.1".to_owned(),
            rollback: RollbackCompatibility {
                previous_release_supported: true,
                database_restore_required_if_schema_changes: true,
            },
            files,
        };
        let bundle_bytes = crate::release::encode_bundle_manifest(&bundle).unwrap();
        ReleaseAsset {
            archive: ArchiveDescriptor {
                file_name: format!("moon-2.2.0-{}.tar.gz", current_target()),
                size: 1,
                sha256: sha256_hex(b"x"),
                bundle_manifest_sha256: sha256_hex(&bundle_bytes),
            },
            bundle,
        }
    }

    fn test_minimum_os_version() -> &'static str {
        if cfg!(target_os = "linux") {
            "glibc-2.35"
        } else {
            "13.0"
        }
    }

    #[test]
    fn current_target_has_a_supported_manifest_shape() {
        let asset = sample_asset();
        assert!(asset.bundle.validate().is_ok());
        let manifest = ReleaseManifest {
            schema_version: RELEASE_MANIFEST_SCHEMA,
            release_channel: ReleaseChannel::Stable,
            moon_version: asset.bundle.moon_version.clone(),
            git_tag: asset.bundle.git_tag.clone(),
            git_commit: asset.bundle.git_commit.clone(),
            published_at: "2026-08-12T00:00:00Z".to_owned(),
            assets: vec![asset],
        };
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn update_check_is_read_only_for_a_missing_runtime() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("missing moon home");
        let asset = sample_asset();
        let manifest = ReleaseManifest {
            schema_version: RELEASE_MANIFEST_SCHEMA,
            release_channel: ReleaseChannel::Stable,
            moon_version: asset.bundle.moon_version.clone(),
            git_tag: asset.bundle.git_tag.clone(),
            git_commit: asset.bundle.git_commit.clone(),
            published_at: "2026-08-12T00:00:00Z".to_owned(),
            assets: vec![asset],
        };
        let release = VerifiedRelease {
            manifest_bytes: crate::release::encode_release_manifest(&manifest).unwrap(),
            signature_bytes: vec![],
            manifest,
            manifest_url: Url::parse(
                "https://github.com/zhuisDEV/moon/releases/latest/download/release-manifest.json",
            )
            .unwrap(),
            verified_key_ids: vec!["test".to_owned()],
        };
        let report = check_for_update(&home, 64, None, &release).unwrap();
        assert_eq!(report.database_schema, None);
        assert!(!home.exists());
    }

    #[test]
    fn active_and_stale_update_locks_are_distinguished() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("moon");
        fs::create_dir_all(&home).unwrap();
        let mut first = UpdateLock::acquire(&home).unwrap();
        let error = UpdateLock::acquire(&home).expect_err("active lock");
        assert_eq!(error_code(&error), Some("update_locked"));
        let mut document: LockDocument =
            serde_json::from_slice(&fs::read(&first.path).unwrap()).unwrap();
        document.pid = i32::MAX as u32;
        fs::write(&first.path, serde_json::to_vec(&document).unwrap()).unwrap();
        first.released = true;
        let mut reclaimed = UpdateLock::acquire(&home).expect("stale lock reclaimed");
        reclaimed.release().unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn slow_gateway_start_and_plugin_doctor_finish_without_hiding_failure() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("openclaw");
        write_new_file(
            &executable,
            br##"#!/bin/sh
sleep 31
if [ "$*" = "gateway start --json" ]; then
    printf '%s\n' '{"ok":true}'
    exit 0
fi
printf '%s\n' 'synthetic plugin load failure' >&2
exit 1
"##,
            0o700,
        )
        .unwrap();
        let openclaw = SystemOpenClaw { executable };
        std::thread::scope(|scope| {
            let start = scope.spawn(|| openclaw.start());
            let doctor = scope.spawn(|| openclaw.run(&["plugins", "doctor"]));
            start.join().unwrap().unwrap();
            let error = doctor.join().unwrap().unwrap_err();
            assert_eq!(error_code(&error), Some("plugin_validation_failed"));
            assert!(error.to_string().contains("synthetic plugin load failure"));
        });
    }

    #[test]
    #[cfg(unix)]
    fn approved_gateway_stop_passes_noninteractive_consent_before_checking_workers() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("openclaw");
        write_new_file(
            &executable,
            br##"#!/bin/sh
if [ "$*" != "gateway stop --force --json" ]; then
    printf '%s\n' '{"ok":false,"error":"non-interactive stop requires --force"}'
    exit 1
fi
printf '%s\n' "$@" > "$0.calls"
printf '%s\n' '{"action":"stop","ok":true}'
"##,
            0o700,
        )
        .unwrap();
        let openclaw = SystemOpenClaw { executable };
        let worker_checks = std::cell::Cell::new(0);
        openclaw
            .stop_with_worker_check(|| {
                assert!(temp.path().join("openclaw.calls").exists());
                worker_checks.set(worker_checks.get() + 1);
                Ok(false)
            })
            .unwrap();
        assert_eq!(worker_checks.get(), 1);
        assert_eq!(
            fs::read_to_string(temp.path().join("openclaw.calls")).unwrap(),
            "gateway\nstop\n--force\n--json\n"
        );
    }

    #[test]
    #[cfg(unix)]
    fn rejected_gateway_stop_does_not_continue_to_worker_checks() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("openclaw");
        write_new_file(
            &executable,
            b"#!/bin/sh\nprintf '%s\\n' 'stop failed' >&2\nexit 1\n",
            0o700,
        )
        .unwrap();
        let openclaw = SystemOpenClaw { executable };
        let error = openclaw
            .stop_with_worker_check(|| panic!("worker check must follow a successful stop"))
            .unwrap_err();
        assert_eq!(error_code(&error), Some("plugin_validation_failed"));
    }

    #[test]
    #[cfg(unix)]
    fn process_quiescence_detects_every_moon_executable_and_excludes_this_updater() {
        use std::os::unix::process::ExitStatusExt;
        for executable in [
            "moon",
            "/Users/lilac/.moon/bin/moon",
            "/home/operator/.moon/releases/2.6.0/bin/moon",
            "/Users/Operator Name/Moon Runtime/bin/moon",
        ] {
            // Executable identity covers serve and transient record, distill,
            // learning apply/prepare/fail, metrics and future CLI commands.
            let output = Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: format!("  123 {executable}\n  456 /bin/ps\n").into_bytes(),
                stderr: vec![],
            };
            assert!(moon_processes_from_ps(&output, 999).unwrap());
            assert!(!moon_processes_from_ps(&output, 123).unwrap());
        }
        let output = Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: b"123 moon\n124 moon\n456 /bin/ps\n".to_vec(),
            stderr: vec![],
        };
        assert!(moon_processes_from_ps(&output, 123).unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn process_quiescence_ignores_other_executables_and_fails_closed() {
        use std::os::unix::process::ExitStatusExt;
        // ps emits comm only, so shell/editor arguments containing `moon`,
        // `record`, or `serve` never enter the classifier or its output.
        let mut output = Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: b"10 /bin/zsh\n11 /usr/bin/rg\n12 moon-helper\n13 /opt/moon/bin/node\n14 /Applications/Moon Tools/editor\n".to_vec(),
            stderr: vec![],
        };
        assert!(!moon_processes_from_ps(&output, 999).unwrap());
        output.status = std::process::ExitStatus::from_raw(1 << 8);
        assert!(moon_processes_from_ps(&output, 999).is_err());
        output.status = std::process::ExitStatus::from_raw(0);
        for malformed in ["", "   \n", "invalid /bin/ps", "12", "12   "] {
            output.stdout = malformed.as_bytes().to_vec();
            assert!(moon_processes_from_ps(&output, 999).is_err());
        }
        output.stdout = vec![0xff];
        assert!(moon_processes_from_ps(&output, 999).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn gateway_stop_waits_for_transient_writers_and_propagates_inspection_errors() {
        let openclaw = SystemOpenClaw {
            executable: PathBuf::from("/usr/bin/true"),
        };
        let checks = std::cell::Cell::new(0);
        openclaw
            .stop_with_worker_check(|| {
                checks.set(checks.get() + 1);
                Ok(checks.get() == 1)
            })
            .unwrap();
        assert_eq!(checks.get(), 2);
        let error = openclaw
            .stop_with_worker_check(|| anyhow::bail!("synthetic process inspection failure"))
            .unwrap_err();
        assert!(error.to_string().contains("process inspection failure"));
    }

    #[derive(Default)]
    struct MockOpenClaw {
        events: Mutex<Vec<String>>,
        gateway_start: Option<SystemOpenClaw>,
        stop_failure_call: Option<usize>,
        validation_failures: Mutex<usize>,
        ready_failures: Mutex<usize>,
        check_rollback_marker: Option<PathBuf>,
        complete_source_on_validate: Option<PathBuf>,
    }

    impl OpenClawControl for MockOpenClaw {
        fn version(&self) -> Result<String> {
            Ok("2026.7.1-2".to_owned())
        }

        fn stop(&self) -> Result<()> {
            let mut events = self.events.lock().unwrap();
            events.push("stop".to_owned());
            let calls = events
                .iter()
                .filter(|event| event.as_str() == "stop")
                .count();
            if self.stop_failure_call == Some(calls) {
                return fail(
                    "active_embedding_lease",
                    "injected failure after service stop",
                );
            }
            Ok(())
        }

        fn start(&self) -> Result<()> {
            let mut events = self.events.lock().unwrap();
            events.push("start".to_owned());
            if let Some(home) = &self.complete_source_on_validate {
                let path = fs::read_dir(home.join("update/journals"))?
                    .next()
                    .context("missing journal")??
                    .path();
                let journal: UpdateJournal = serde_json::from_slice(&fs::read(path)?)?;
                assert!(
                    journal.candidate_gateway_started,
                    "candidate restart intent must be durable before start"
                );
            }
            if events
                .iter()
                .filter(|event| event.as_str() == "start")
                .count()
                == 2
                && let Some(home) = &self.check_rollback_marker
            {
                let path = fs::read_dir(home.join("update/journals"))?
                    .next()
                    .context("missing journal")??
                    .path();
                let journal: UpdateJournal = serde_json::from_slice(&fs::read(path)?)?;
                assert!(journal.changed && journal.gateway_stopped && !journal.current_switched);
            }
            if let Some(gateway) = &self.gateway_start {
                gateway.start()?;
            }
            Ok(())
        }

        fn verify_slots(&self, snapshot: &MoonIntegrationSnapshot) -> Result<()> {
            let path = snapshot
                .config_path
                .as_deref()
                .context("missing fixture profile")?;
            let config: Value = serde_json::from_slice(&fs::read(path)?)?;
            check_gateway_slots(
                &serde_json::json!({"valid":true,"path":path,"config":config}),
                snapshot,
            )
        }

        fn validate(
            &self,
            expected_version: &str,
            snapshot: &MoonIntegrationSnapshot,
        ) -> Result<()> {
            self.events
                .lock()
                .unwrap()
                .push(format!("validate:{expected_version}"));
            if expected_version == "2.2.0"
                && let Some(home) = &self.complete_source_on_validate
            {
                let mut store = crate::Store::open(home.join("state/moon.sqlite"), 64)?;
                let status = store.source_learning_status("update-test", None, 20)?;
                let review = status["jobs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|job| job["status"] == "review")
                    .unwrap();
                store.source_learning_accept(
                    "update-test",
                    review["job_id"].as_str().unwrap(),
                    review["result_hash"].as_str().unwrap(),
                )?;
                return fail(
                    "plugin_validation_failed",
                    "injected failure after acknowledging learning work",
                );
            }
            self.verify_slots(snapshot)?;
            let mut failures = self.validation_failures.lock().unwrap();
            if *failures > 0 {
                *failures -= 1;
                fail(
                    "plugin_validation_failed",
                    "injected plugin validation failure",
                )
            } else {
                Ok(())
            }
        }

        fn wait_ready(&self, _timeout: Duration) -> Result<()> {
            self.events.lock().unwrap().push("ready".to_owned());
            let mut failures = self.ready_failures.lock().unwrap();
            if *failures > 0 {
                *failures -= 1;
                fail("gateway_unreachable", "injected readiness failure")
            } else {
                Ok(())
            }
        }
    }

    struct TransactionFixture {
        _root: tempfile::TempDir,
        context: ApplyContext,
        release: VerifiedRelease,
        archive: Vec<u8>,
    }

    fn transaction_fixture() -> TransactionFixture {
        transaction_fixture_with_failures(false, false)
    }

    fn transaction_fixture_with_candidate_failure(fail_candidate: bool) -> TransactionFixture {
        transaction_fixture_with_failures(fail_candidate, false)
    }

    fn require_explicit_database(script: &str) -> String {
        script.replacen(
            "#!/bin/sh\n",
            r#"#!/bin/sh
# Every storage subprocess must override any ambient MOON_DATABASE.
database_arg=
version_arg=
previous=
for value in "$@"; do
  if [ "$previous" = --database ]; then database_arg=$value; fi
  if [ "$value" = --version ]; then version_arg=1; fi
  previous=$value
done
if [ -z "$version_arg" ] && [ -z "$database_arg" ]; then exit 91; fi
"#,
            1,
        )
    }

    fn transaction_fixture_with_failures(
        fail_candidate: bool,
        fail_migration: bool,
    ) -> TransactionFixture {
        let root = tempfile::tempdir().expect("tempdir");
        let home = root.path().join("moon home");
        fs::create_dir_all(home.join("bin")).expect("bin");
        let old_commit = "a".repeat(40);
        let old_script = format!(
            "#!/bin/sh\nprintf '%s\\n' '{{\"ok\":true,\"name\":\"moon\",\"version\":\"2.1.0\",\"git_commit\":\"{old_commit}\",\"git_dirty\":false,\"build_target\":\"{}\",\"build_profile\":\"release\",\"executable\":\"fixture-old\",\"canonical_executable\":\"fixture-old\",\"canonical\":true,\"bundle_format\":1}}'\n",
            current_target()
        );
        let old_script = old_script.replacen(
            "#!/bin/sh\n",
            r#"#!/bin/sh
for value in "$@"; do
  if [ "$value" = health ]; then
    printf '%s\n' '{"ok":true,"schema_version":__FIXTURE_SCHEMA__,"failed_embeddings":0,"dead_embeddings":0}'
    exit 0
  fi
done
"#,
            1,
        );
        fs::write(
            home.join("bin/moon"),
            require_explicit_database(&old_script.replace(
                "__FIXTURE_SCHEMA__",
                &crate::store::SCHEMA_VERSION.to_string(),
            )),
        )
        .expect("old binary");
        set_mode(&home.join("bin/moon"), 0o755).expect("mode");
        for (path, bytes) in [
            ("README.md", b"old adapter".as_slice()),
            ("index.js", b"export default {};".as_slice()),
            ("openclaw.plugin.json", br#"{"id":"moon"}"#.as_slice()),
            (
                "package.json",
                br#"{"name":"moon","version":"2.1.0"}"#.as_slice(),
            ),
        ] {
            let destination = home.join("openclaw-plugin").join(path);
            fs::create_dir_all(destination.parent().unwrap()).expect("plugin parent");
            fs::write(destination, bytes).expect("plugin file");
        }
        let skill = root.path().join("openclaw/skills/moon/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).expect("skill parent");
        fs::write(&skill, "<!-- moon-version: 2.1.0 -->\n# Moon\n").expect("skill");
        fs::create_dir(skill.parent().unwrap().join("docs")).unwrap();
        fs::write(
            skill.parent().unwrap().join("docs/workflow.md"),
            "old workflow",
        )
        .unwrap();
        fs::write(
            skill.parent().unwrap().join("local-notes.txt"),
            "original user note",
        )
        .unwrap();
        let config = root.path().join("openclaw/openclaw.json");
        fs::write(
            &config,
            serde_json::to_vec(&serde_json::json!({
                "plugins": {
                    "entries": {"moon": {"enabled": true, "config": {
                        "moonPath": home.join("bin/moon"),
                        "moonHome": home,
                        "mode": "lexical"
                    }}},
                    "slots": {"contextEngine": "moon", "memory": "none"}
                },
                "secrets": {"sentinel": "must-never-be-backed-up"}
            }))
            .unwrap(),
        )
        .expect("config");
        let mut store = crate::Store::open(home.join("state/moon.sqlite"), 64).expect("store");
        store
            .remember(crate::MemoryInput {
                memory_kind: "fact".to_owned(),
                scope: "test".to_owned(),
                title: Some("fixture".to_owned()),
                content: "rollback data".to_owned(),
                importance: 0.5,
                confidence: 1.0,
                pinned: false,
            })
            .expect("memory");
        drop(store);

        let commit = "b".repeat(40);
        let candidate_failure = if fail_candidate {
            "  if [ \"$value\" = \"remember\" ]; then exit 9; fi\n"
        } else {
            ""
        };
        let migration_failure = if fail_migration {
            format!(
                "  if [ \"$value\" = '{}' ]; then production_home=1; fi\n",
                home.display()
            )
        } else {
            String::new()
        };
        let migration_exit = if fail_migration {
            "if [ \"${production_home:-0}\" = 1 ]; then\n  for value in \"$@\"; do\n    if [ \"$value\" = \"init\" ]; then exit 10; fi\n  done\nfi\n"
        } else {
            ""
        };
        let script = format!(
            "#!/bin/sh\nfor value in \"$@\"; do\n  if [ \"$value\" = \"--version\" ]; then\n    printf '%s\\n' '{{\"ok\":true,\"name\":\"moon\",\"version\":\"2.2.0\",\"git_commit\":\"{commit}\",\"git_dirty\":false,\"build_target\":\"{}\",\"build_profile\":\"release\",\"executable\":\"fixture\",\"canonical_executable\":\"fixture\",\"canonical\":true,\"bundle_format\":1}}'\n    exit 0\n  fi\n{migration_failure}done\n{migration_exit}for value in \"$@\"; do\n{candidate_failure}  if [ \"$value\" = \"health\" ]; then printf '%s\\n' '{{\"ok\":true,\"schema_version\":{schema},\"failed_embeddings\":0,\"dead_embeddings\":0}}'; exit 0; fi\n  if [ \"$value\" = \"search\" ]; then printf '%s\\n' '[{{\"content\":\"Moon isolated update canary\"}}]'; exit 0; fi\ndone\nprintf '%s\\n' '{{\"ok\":true}}'\n",
            current_target(),
            schema = crate::store::SCHEMA_VERSION
        );
        let script = require_explicit_database(&script).into_bytes();
        let payload = BTreeMap::from([
            ("bin/moon".to_owned(), (0o755, script)),
            (
                "openclaw-plugin/README.md".to_owned(),
                (0o644, b"new adapter".to_vec()),
            ),
            (
                "openclaw-plugin/index.js".to_owned(),
                (0o644, b"export default {};\n".to_vec()),
            ),
            (
                "openclaw-plugin/openclaw.plugin.json".to_owned(),
                (0o644, br#"{"id":"moon","kind":"context-engine"}"#.to_vec()),
            ),
            (
                "openclaw-plugin/package.json".to_owned(),
                (0o644, br#"{"name":"moon","version":"2.2.0"}"#.to_vec()),
            ),
            (
                "skill/SKILL.md".to_owned(),
                (0o644, b"<!-- moon-version: 2.2.0 -->\n# Moon\n".to_vec()),
            ),
            (
                "skill/docs/workflow.md".to_owned(),
                (0o644, b"new workflow".to_vec()),
            ),
            (
                "skill/docs/source-learning.md".to_owned(),
                (0o644, b"new source learning workflow".to_vec()),
            ),
        ]);
        let files = payload
            .iter()
            .map(|(path, (mode, bytes))| BundleFile {
                path: path.clone(),
                size: bytes.len() as u64,
                sha256: sha256_hex(bytes),
                mode: *mode,
            })
            .collect::<Vec<_>>();
        let bundle = BundleManifest {
            schema_version: BUNDLE_MANIFEST_SCHEMA,
            bundle_format: 1,
            moon_version: "2.2.0".to_owned(),
            git_tag: "v2.2.0".to_owned(),
            git_commit: commit,
            target: current_target().to_owned(),
            minimum_os_version: test_minimum_os_version().to_owned(),
            adapter_version: "2.2.0".to_owned(),
            skill_version: "2.2.0".to_owned(),
            database_schema_min: 7,
            database_schema_max: crate::store::SCHEMA_VERSION,
            openclaw_min_version: "2026.7.1".to_owned(),
            rollback: RollbackCompatibility {
                previous_release_supported: true,
                database_restore_required_if_schema_changes: true,
            },
            files,
        };
        let bundle_bytes = encode_bundle_manifest(&bundle).expect("bundle");
        let archive = fixture_archive(&payload, &bundle_bytes);
        let asset = ReleaseAsset {
            archive: ArchiveDescriptor {
                file_name: format!("moon-2.2.0-{}.tar.gz", current_target()),
                size: archive.len() as u64,
                sha256: sha256_hex(&archive),
                bundle_manifest_sha256: sha256_hex(&bundle_bytes),
            },
            bundle,
        };
        let manifest = ReleaseManifest {
            schema_version: RELEASE_MANIFEST_SCHEMA,
            release_channel: ReleaseChannel::Stable,
            moon_version: "2.2.0".to_owned(),
            git_tag: "v2.2.0".to_owned(),
            git_commit: "b".repeat(40),
            published_at: "2026-08-12T00:00:00Z".to_owned(),
            assets: vec![asset],
        };
        manifest.validate().expect("manifest");
        let identity = VersionInfo {
            ok: true,
            name: "moon".to_owned(),
            version: "2.1.0".to_owned(),
            git_commit: old_commit,
            git_dirty: Some(false),
            build_target: current_target().to_owned(),
            build_profile: "release".to_owned(),
            executable: home.join("bin/moon").to_string_lossy().into_owned(),
            canonical_executable: home.join("bin/moon").to_string_lossy().into_owned(),
            canonical: true,
            bundle_format: 1,
        };
        let snapshot = inspect_openclaw_config_at(Some(&config)).expect("snapshot");
        use ed25519_dalek::Signer;
        let key = ed25519_dalek::SigningKey::from_bytes(&[7_u8; 32]);
        let manifest_bytes = crate::release::encode_release_manifest(&manifest).unwrap();
        let signature_bytes =
            crate::release::encode_signature_envelope(&crate::release::SignatureEnvelope {
                schema_version: crate::release::SIGNATURE_SCHEMA,
                algorithm: "ed25519".into(),
                signatures: vec![crate::release::ManifestSignature {
                    key_id: "test-release-key".into(),
                    signature: hex::encode(key.sign(&manifest_bytes).to_bytes()),
                }],
            })
            .unwrap();
        let verified = crate::release::verify_release_manifest(
            &manifest_bytes,
            &signature_bytes,
            &[
                crate::release::TrustedKey::new("test-release-key", key.verifying_key().to_bytes())
                    .unwrap(),
            ],
        )
        .unwrap();
        let release = VerifiedRelease {
            manifest_bytes,
            signature_bytes,
            manifest: verified.manifest,
            manifest_url: Url::parse(
                "https://github.com/zhuisDEV/moon/releases/download/v2.2.0/release-manifest.json",
            )
            .unwrap(),
            verified_key_ids: verified.verified_key_ids,
        };
        TransactionFixture {
            _root: root,
            context: ApplyContext {
                home,
                dimensions: 64,
                identity,
                openclaw: snapshot,
                skill_path: skill,
                allow_downgrade: false,
            },
            release,
            archive,
        }
    }

    fn fixture_archive(payload: &BTreeMap<String, (u32, Vec<u8>)>, bundle: &[u8]) -> Vec<u8> {
        let gzip = GzEncoder::new(Vec::new(), Compression::best());
        let mut archive = Builder::new(gzip);
        for (path, (mode, bytes)) in payload {
            append_fixture(&mut archive, &format!("moon-release/{path}"), *mode, bytes);
        }
        append_fixture(
            &mut archive,
            "moon-release/bundle-manifest.json",
            0o644,
            bundle,
        );
        archive.into_inner().unwrap().finish().unwrap()
    }

    fn append_fixture(
        archive: &mut Builder<GzEncoder<Vec<u8>>>,
        path: &str,
        mode: u32,
        bytes: &[u8],
    ) {
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_size(bytes.len() as u64);
        header.set_mode(mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_cksum();
        archive.append_data(&mut header, path, bytes).unwrap();
    }

    #[test]
    fn signed_updates_preserve_builtin_engine_and_memory_selection() {
        let profiles = [
            serde_json::json!({"contextEngine":"legacy","memory":"memory-core"}),
            serde_json::json!({"memory":"custom-memory"}),
            serde_json::json!({"contextEngine":"legacy","memory":"none"}),
            serde_json::Value::Null,
        ];
        for slots in profiles {
            for rollback in [false, true] {
                let mut f = transaction_fixture();
                let path = f.context.openclaw.config_path.clone().unwrap();
                let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                if slots.is_null() {
                    config["plugins"].as_object_mut().unwrap().remove("slots");
                } else {
                    config["plugins"]["slots"] = slots.clone();
                }
                let original = serde_json::to_vec_pretty(&config).unwrap();
                fs::write(&path, &original).unwrap();
                f.context.openclaw = inspect_openclaw_config_at(Some(&path)).unwrap();
                let control = MockOpenClaw {
                    validation_failures: Mutex::new(usize::from(rollback)),
                    ..Default::default()
                };
                let outcome = apply_update(&f.context, &f.release, &f.archive, &control);
                if rollback {
                    assert_eq!(
                        error_code(&outcome.unwrap_err()),
                        Some("rollback_completed")
                    );
                    assert_eq!(
                        fs::canonicalize(f.context.home.join("current")).unwrap(),
                        fs::canonicalize(f.context.home.join("releases/2.1.0")).unwrap()
                    );
                } else {
                    let ok = outcome.unwrap();
                    assert_eq!(ok.verified_key_ids, ["test-release-key"]);
                    let safe =
                        fs::read(ok.rollback_bundle.unwrap().join("openclaw-moon.json")).unwrap();
                    assert!(!String::from_utf8_lossy(&safe).contains("must-never-be-backed-up"));
                    let saved: MoonIntegrationSnapshot = serde_json::from_slice(&safe).unwrap();
                    assert_eq!(saved, f.context.openclaw);
                }
                assert_eq!(fs::read(&path).unwrap(), original);
            }
        }
    }

    #[test]
    fn slot_verification_rejects_drift_and_vault_hooks_without_disclosing_config() {
        let mut snapshot = empty_snapshot(None);
        let report = |slots: Value| {
            serde_json::json!({"valid":true,"config":{"plugins":{"slots":slots},
            "credentials":"sensitive_unrelated_marker"},"configRevisionHash":"v1","appliedConfigHash":"v1"})
        };
        let mut current =
            report(serde_json::json!({"contextEngine":"legacy","memory":"memory-core"}));
        check_gateway_slots(&current, &snapshot).unwrap();
        current["appliedConfigHash"] = serde_json::json!("v0");
        assert!(check_gateway_slots(&current, &snapshot).is_err());
        snapshot.memory_slot = Some("none".into());
        for bad in [
            serde_json::json!({"contextEngine":"legacy","memory":"memory-core"}),
            serde_json::json!({"contextEngine":"moon","memory":"none"}),
            serde_json::json!({"contextEngine":[],"memory":"none"}),
        ] {
            let e = check_gateway_slots(&report(bad), &snapshot).unwrap_err();
            assert!(!e.to_string().contains("sensitive_unrelated_marker"));
        }
        assert!(validate_slot_policy(Some("moon"), Some("memory-core")).is_err());
        assert!(validate_slot_policy(Some("moon"), Some("none")).is_ok());
        let manifest = serde_json::json!({"contracts":{"tools":["moon_search","moon_read"]}});
        let mut inspection = serde_json::json!({"plugin":{"toolNames":["moon_search","moon_read"],"hookNames":[],"hookCount":0}});
        assert!(check_vault_tools(&manifest, &inspection, true).unwrap());
        inspection["plugin"]["hookCount"] = serde_json::json!(1);
        assert!(check_vault_tools(&manifest, &inspection, true).is_err());
        assert!(check_vault_tools(&manifest, &inspection, false).unwrap());
        inspection["plugin"]["toolNames"] = serde_json::json!(["moon_search"]);
        assert!(check_vault_tools(&manifest, &inspection, false).is_err());
        let live = serde_json::json!({"plugins":[{"id":"moon","version":"2.9.5","runtime":{"state":"active"}}]});
        check_gateway_adapter(&live, "2.9.5").unwrap();
        assert!(check_gateway_adapter(&live, "2.9.4").is_err());
        let offline = serde_json::json!({"plugins":[{"id":"moon","version":"2.9.5","runtime":{"state":"unloaded","error":"sensitive_unrelated_marker"}}]});
        let e = check_gateway_adapter(&offline, "2.9.5").unwrap_err();
        assert!(!e.to_string().contains("sensitive_unrelated_marker"));
    }

    #[test]
    fn isolated_transaction_switches_complete_bundle_and_retains_rollback() {
        let fixture = transaction_fixture();
        let openclaw = MockOpenClaw::default();
        let health_before = healthy_runtime(&fixture.context).unwrap();
        let result = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect("apply update");
        assert!(result.ok && result.changed && result.gateway_reachable);
        assert_eq!(result.from_version, "2.1.0");
        assert_eq!(result.to_version, "2.2.0");
        assert_eq!(result.schema_after, Some(crate::store::SCHEMA_VERSION));
        assert_eq!(result.verified_key_ids, ["test-release-key"]);
        assert!(fixture.context.home.join("current").is_symlink());
        assert!(fixture.context.home.join("bin/moon").is_symlink());
        assert!(fixture.context.home.join("openclaw-plugin").is_symlink());
        assert!(
            fixture
                .context
                .home
                .join("releases/2.1.0/bin/moon")
                .is_file()
        );
        assert!(
            fixture
                .context
                .home
                .join("releases/2.2.0/bin/moon")
                .is_file()
        );
        let backup = result.rollback_bundle.expect("rollback bundle");
        let skill = fixture.context.skill_path.parent().unwrap();
        assert_eq!(
            fs::read_to_string(skill.join("docs/workflow.md")).unwrap(),
            "new workflow"
        );
        assert_eq!(
            fs::read_to_string(skill.join("docs/source-learning.md")).unwrap(),
            "new source learning workflow"
        );
        assert_eq!(
            fs::read_to_string(skill.join("local-notes.txt")).unwrap(),
            "original user note"
        );
        assert_eq!(
            fs::read_to_string(backup.join("files/skill/docs/workflow.md")).unwrap(),
            "old workflow"
        );
        assert!(backup.join("moon.sqlite").is_file());
        assert_eq!(file_mode(&backup).unwrap(), 0o700);
        assert_eq!(file_mode(&backup.join("moon.sqlite")).unwrap(), 0o600);
        let snapshot = fs::read_to_string(backup.join("openclaw-moon.json")).unwrap();
        assert!(!snapshot.contains("must-never-be-backed-up"));
        let health_after = healthy_runtime(&fixture.context).unwrap();
        assert_eq!(
            health_after.pending_embeddings,
            health_before.pending_embeddings
        );
        assert!(health_after.failed_embeddings <= health_before.failed_embeddings);
        assert!(health_after.dead_embeddings <= health_before.dead_embeddings);
        assert!(!fixture.context.home.join("update/update.lock").exists());
        assert_eq!(
            openclaw.events.lock().unwrap().as_slice(),
            ["stop", "start", "ready", "validate:2.2.0"]
        );
    }

    #[cfg(unix)]
    mod gateway_start {
        use super::*;

        const START: &str = "gateway start --json";
        const STATUS: &str = "gateway status --no-probe --json";
        const STARTING: &str = r#"{"action":"start","ok":false,"result":"still-starting","warnings":["Service runtime: status=running, state=running, pid=42"]}"#;
        const TIMED_OUT: &str = r#"{"action":"start","ok":false,"error":"Gateway start timed out after 45s waiting for health checks.","warnings":["Service runtime: status=running, pid=42, lastExit=0","Gateway HTTP readiness: /healthz=200; /readyz=503."]}"#;
        const RUNNING: &str =
            r#"{"service":{"loaded":true,"runtime":{"status":"running","pid":42}}}"#;
        const READY: &str = r#"{"action":"start","ok":true,"result":"already-running"}"#;

        fn scripted_gateway(dir: &Path, replies: &[(&str, i32, &str)]) -> SystemOpenClaw {
            // Launch an existing executable. Parallel tests that fork while a
            // script is being written can briefly inherit its writable handle.
            let executable = dir.join("openclaw");
            let script =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scripted-gateway.sh");
            std::os::unix::fs::symlink(script, &executable).unwrap();
            for (index, (command, exit_code, json)) in replies.iter().enumerate() {
                let reply = format!("{command}\n{exit_code}\n{json}\n");
                let path = dir.join(format!("openclaw.{}", index + 1));
                write_new_file(&path, reply.as_bytes(), 0o600).unwrap();
            }
            SystemOpenClaw { executable }
        }

        #[test]
        fn slow_gateway_start_commits_after_the_same_service_is_ready() {
            for (exit_code, pending) in [(2, STARTING), (1, TIMED_OUT)] {
                let fixture = transaction_fixture();
                let gateway = scripted_gateway(
                    &fixture.context.home,
                    &[
                        (START, exit_code, pending),
                        (STATUS, 0, RUNNING),
                        (START, 0, READY),
                        (STATUS, 0, RUNNING),
                    ],
                );
                let openclaw = MockOpenClaw {
                    gateway_start: Some(gateway),
                    ..Default::default()
                };
                let result = apply_update(
                    &fixture.context,
                    &fixture.release,
                    &fixture.archive,
                    &openclaw,
                )
                .unwrap();
                assert!(result.changed && result.gateway_reachable);
                assert_eq!(result.to_version, "2.2.0");
                assert_eq!(
                    *openclaw.events.lock().unwrap(),
                    ["stop", "start", "ready", "validate:2.2.0"]
                );
            }
        }

        #[test]
        fn genuine_gateway_start_failure_rolls_back_without_retrying_candidate() {
            let fixture = transaction_fixture();
            let failure = r#"{"action":"start","ok":false,"error":"Gateway start failed: activated plugins reported load errors.","warnings":["Service runtime: status=running, pid=42","Gateway HTTP readiness: /healthz=200; /readyz=503."]}"#;
            let gateway = scripted_gateway(
                &fixture.context.home,
                &[
                    (START, 1, failure),
                    (
                        START,
                        0,
                        r#"{"action":"start","ok":true,"result":"started"}"#,
                    ),
                ],
            );
            let openclaw = MockOpenClaw {
                gateway_start: Some(gateway),
                ..Default::default()
            };
            let error = apply_update(
                &fixture.context,
                &fixture.release,
                &fixture.archive,
                &openclaw,
            )
            .unwrap_err();
            assert_eq!(error_code(&error), Some("rollback_completed"));
            assert!(
                error
                    .to_string()
                    .contains("activated plugins reported load errors")
            );
            assert_eq!(
                fs::canonicalize(fixture.context.home.join("current")).unwrap(),
                fs::canonicalize(fixture.context.home.join("releases/2.1.0")).unwrap()
            );
            assert_eq!(
                *openclaw.events.lock().unwrap(),
                ["stop", "start", "stop", "start", "ready", "validate:2.1.0"]
            );
        }

        #[test]
        fn gateway_start_recheck_requires_readiness_from_the_original_process() {
            let replacement =
                r#"{"service":{"loaded":true,"runtime":{"status":"running","pid":99}}}"#;
            for replies in [
                vec![(START, 2, STARTING), (STATUS, 0, replacement)],
                vec![
                    (START, 2, STARTING),
                    (STATUS, 0, RUNNING),
                    (START, 1, TIMED_OUT),
                ],
                vec![
                    (START, 2, STARTING),
                    (STATUS, 0, RUNNING),
                    (START, 0, READY),
                    (STATUS, 0, replacement),
                ],
            ] {
                let temp = tempfile::tempdir().unwrap();
                let gateway = scripted_gateway(temp.path(), &replies);
                let error = gateway
                    .start()
                    .expect_err("readiness was never confirmed for the original process");
                let expected = if replies.last().unwrap().0 == START {
                    "plugin_validation_failed"
                } else {
                    "gateway_unreachable"
                };
                assert_eq!(error_code(&error), Some(expected), "{error:#}");
                let calls = fs::read_to_string(temp.path().join("openclaw.calls")).unwrap();
                assert!(calls.lines().eq(replies.iter().map(|(args, _, _)| *args)));
            }
        }
    }

    #[test]
    fn partial_gateway_stop_failure_restarts_without_switching_or_restoring_database() {
        let fixture = transaction_fixture();
        let prior_binary = fs::read(fixture.context.home.join("bin/moon")).unwrap();
        let openclaw = MockOpenClaw {
            stop_failure_call: Some(1),
            ..MockOpenClaw::default()
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect_err("injected post-stop failure");
        assert_eq!(error_code(&error), Some("rollback_completed"));
        assert_eq!(
            fs::read(fixture.context.home.join("bin/moon")).unwrap(),
            prior_binary
        );
        assert!(healthy_runtime(&fixture.context).unwrap().ok);
        assert!(!fixture.context.home.join("update/update.lock").exists());
        assert_eq!(
            fs::read_dir(fixture.context.home.join("state"))
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().contains("failed-"))
                .count(),
            0
        );
        assert_eq!(
            openclaw.events.lock().unwrap().as_slice(),
            ["stop", "start", "ready", "validate:2.1.0"]
        );
    }

    #[test]
    fn post_switch_failure_restores_prior_release_database_and_gateway() {
        let fixture = transaction_fixture();
        let openclaw = MockOpenClaw {
            validation_failures: Mutex::new(1),
            ..MockOpenClaw::default()
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect_err("injected failure");
        assert_eq!(error_code(&error), Some("rollback_completed"));
        assert_eq!(
            fs::canonicalize(fixture.context.home.join("current")).unwrap(),
            fs::canonicalize(fixture.context.home.join("releases/2.1.0")).unwrap()
        );
        assert!(healthy_runtime(&fixture.context).unwrap().ok);
        assert!(!fixture.context.home.join("update/update.lock").exists());
        let events = openclaw.events.lock().unwrap();
        assert_eq!(
            events.as_slice(),
            [
                "stop",
                "start",
                "ready",
                "validate:2.2.0",
                "stop",
                "start",
                "ready",
                "validate:2.1.0"
            ]
        );
    }

    #[test]
    fn rollback_stop_failure_preserves_candidate_runtime_and_database() {
        let fixture = transaction_fixture();
        let openclaw = MockOpenClaw {
            stop_failure_call: Some(2),
            validation_failures: Mutex::new(1),
            ..MockOpenClaw::default()
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect_err("injected rollback stop failure");
        assert_eq!(error_code(&error), Some("rollback_failed"));
        assert_eq!(
            fs::canonicalize(fixture.context.home.join("current")).unwrap(),
            fs::canonicalize(fixture.context.home.join("releases/2.2.0")).unwrap()
        );
        assert!(fixture.context.home.join("state/moon.sqlite").is_file());
        assert!(fixture.context.home.join("update/update.lock").exists());
        assert!(
            fs::read_dir(fixture.context.home.join("state"))
                .unwrap()
                .filter_map(Result::ok)
                .all(|entry| !entry.file_name().to_string_lossy().contains("failed-"))
        );
        let journal_path = fs::read_dir(fixture.context.home.join("update/journals"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let journal: UpdateJournal =
            serde_json::from_slice(&fs::read(journal_path).unwrap()).unwrap();
        assert_eq!(journal.phase, UpdatePhase::RollbackFailed);
        assert_eq!(
            openclaw.events.lock().unwrap().as_slice(),
            ["stop", "start", "ready", "validate:2.2.0", "stop"]
        );
    }

    #[test]
    fn gateway_readiness_failure_rolls_back_and_restores_connectivity() {
        let fixture = transaction_fixture();
        let openclaw = MockOpenClaw {
            ready_failures: Mutex::new(1),
            ..MockOpenClaw::default()
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect_err("readiness failure");
        assert_eq!(error_code(&error), Some("rollback_completed"));
        assert_eq!(
            fs::canonicalize(fixture.context.home.join("current")).unwrap(),
            fs::canonicalize(fixture.context.home.join("releases/2.1.0")).unwrap()
        );
        let events = openclaw.events.lock().unwrap();
        assert_eq!(
            events.as_slice(),
            [
                "stop",
                "start",
                "ready",
                "stop",
                "start",
                "ready",
                "validate:2.1.0"
            ]
        );
    }

    #[test]
    fn migration_failure_restores_prior_release_database_and_gateway() {
        let fixture = transaction_fixture_with_failures(false, true);
        let openclaw = MockOpenClaw::default();
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect_err("migration failure");
        assert_eq!(error_code(&error), Some("rollback_completed"));
        assert_eq!(
            fs::canonicalize(fixture.context.home.join("current")).unwrap(),
            fs::canonicalize(fixture.context.home.join("releases/2.1.0")).unwrap()
        );
        assert!(healthy_runtime(&fixture.context).unwrap().ok);
        let journal_path = fs::read_dir(fixture.context.home.join("update/journals"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let journal: UpdateJournal =
            serde_json::from_slice(&fs::read(journal_path).unwrap()).unwrap();
        assert_eq!(journal.phase, UpdatePhase::RolledBack);
        assert_eq!(journal.error_code.as_deref(), Some("migration_failed"));
        assert_eq!(
            openclaw.events.lock().unwrap().as_slice(),
            ["stop", "stop", "start", "ready", "validate:2.1.0"]
        );
    }

    #[test]
    fn preflight_rejects_shadow_downgrade_active_lease_and_corruption_without_writes() {
        let fixture = transaction_fixture();
        let openclaw = MockOpenClaw::default();

        let mut shadow = fixture.context.clone();
        shadow.identity.canonical = false;
        let error = apply_update(&shadow, &fixture.release, &fixture.archive, &openclaw)
            .expect_err("shadowed updater");
        assert_eq!(error_code(&error), Some("shadowed_executable"));

        let mut downgrade = fixture.release.clone();
        downgrade.manifest.moon_version = "2.0.0".to_owned();
        downgrade.manifest.git_tag = "v2.0.0".to_owned();
        let asset = &mut downgrade.manifest.assets[0];
        asset.bundle.moon_version = "2.0.0".to_owned();
        asset.bundle.git_tag = "v2.0.0".to_owned();
        asset.bundle.adapter_version = "2.0.0".to_owned();
        asset.bundle.skill_version = "2.0.0".to_owned();
        asset.archive.file_name = format!("moon-2.0.0-{}.tar.gz", current_target());
        let error = plan_update(&fixture.context, &downgrade).expect_err("downgrade");
        assert_eq!(error_code(&error), Some("downgrade_refused"));

        let mut wrong_platform = fixture.release.clone();
        wrong_platform.manifest.assets[0].bundle.target = match current_target() {
            "aarch64-apple-darwin" => "x86_64-apple-darwin",
            _ => "aarch64-apple-darwin",
        }
        .to_owned();
        let error = plan_update(&fixture.context, &wrong_platform).expect_err("wrong platform");
        assert_eq!(error_code(&error), Some("unsupported_platform"));
        assert!(!fixture.context.home.join("update/update.lock").exists());

        let connection =
            rusqlite::Connection::open(fixture.context.home.join("state/moon.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE embedding_queue SET claimed_by = 'fixture', lease_until_ms = ?1",
                [chrono::Utc::now().timestamp_millis() + 60_000],
            )
            .unwrap();
        drop(connection);
        let error = preflight_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect_err("active lease");
        assert_eq!(error_code(&error), Some("active_embedding_lease"));
        assert!(!fixture.context.home.join("update/update.lock").exists());

        let connection =
            rusqlite::Connection::open(fixture.context.home.join("state/moon.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE embedding_queue SET claimed_by = NULL, lease_until_ms = NULL",
                [],
            )
            .unwrap();
        drop(connection);
        let error = preflight_update_with_available_bytes(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
            Some(0),
        )
        .expect_err("insufficient space");
        assert_eq!(error_code(&error), Some("insufficient_space"));
        assert!(!fixture.context.home.join("update/update.lock").exists());

        let mut corrupted = fixture.archive.clone();
        corrupted[0] ^= 1;
        let error = preflight_update(&fixture.context, &fixture.release, &corrupted, &openclaw)
            .expect_err("checksum mismatch");
        assert_eq!(error_code(&error), Some("checksum_mismatch"));
        assert!(!fixture.context.home.join("update/update.lock").exists());
    }

    #[test]
    fn candidate_failure_leaves_live_compatibility_set_unchanged() {
        let fixture = transaction_fixture_with_candidate_failure(true);
        let openclaw = MockOpenClaw::default();
        let binary_before = sha256_hex(&fs::read(&fixture.context.identity.executable).unwrap());
        let plugin_before =
            sha256_hex(&fs::read(fixture.context.home.join("openclaw-plugin/index.js")).unwrap());
        let database_before =
            sha256_hex(&fs::read(fixture.context.home.join("state/moon.sqlite")).unwrap());
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect_err("candidate failure");
        assert_eq!(error_code(&error), Some("candidate_failed"));
        assert_eq!(
            sha256_hex(&fs::read(&fixture.context.identity.executable).unwrap()),
            binary_before
        );
        assert_eq!(
            sha256_hex(&fs::read(fixture.context.home.join("openclaw-plugin/index.js")).unwrap()),
            plugin_before
        );
        assert_eq!(
            sha256_hex(&fs::read(fixture.context.home.join("state/moon.sqlite")).unwrap()),
            database_before
        );
        assert!(!fixture.context.home.join("current").exists());
        assert!(openclaw.events.lock().unwrap().is_empty());
        assert!(!fixture.context.home.join("update/update.lock").exists());
    }

    #[test]
    fn exact_current_version_is_an_idempotent_no_op() {
        let mut fixture = transaction_fixture();
        fixture.context.identity.version = "2.2.0".to_owned();
        fixture.context.identity.git_commit = "b".repeat(40);
        let openclaw = MockOpenClaw::default();
        let result = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .expect("no-op");
        assert!(result.ok && !result.changed);
        assert_eq!(result.verified_key_ids, ["test-release-key"]);
        assert!(result.rollback_bundle.is_none());
        assert!(!fixture.context.home.join("update").exists());
        assert_eq!(
            openclaw.events.lock().unwrap().as_slice(),
            ["ready", "validate:2.2.0"]
        );
    }

    #[test]
    fn interrupted_journal_phases_recover_deterministically() {
        let phases = [
            UpdatePhase::Ownership,
            UpdatePhase::Preflight,
            UpdatePhase::FetchVerified,
            UpdatePhase::CandidateValidated,
            UpdatePhase::RollbackReady,
            UpdatePhase::Quiesced,
            UpdatePhase::Switched,
            UpdatePhase::Migrated,
            UpdatePhase::PostSwitchVerified,
        ];
        for phase in phases {
            let fixture = transaction_fixture();
            let skill_before =
                checked_skill_hashes(fixture.context.skill_path.parent().unwrap()).unwrap();
            let openclaw = MockOpenClaw::default();
            let error = apply_update_inner(
                &fixture.context,
                &fixture.release,
                &fixture.archive,
                &openclaw,
                Some(phase),
            )
            .expect_err("injected crash");
            assert_eq!(
                error_code(&error),
                Some("injected_crash"),
                "phase {phase:?}"
            );

            let lock_path = fixture.context.home.join("update/update.lock");
            let mut lock_document: LockDocument =
                serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
            lock_document.pid = i32::MAX as u32;
            fs::write(&lock_path, serde_json::to_vec(&lock_document).unwrap()).unwrap();

            let journal_path = fs::read_dir(fixture.context.home.join("update/journals"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let mut journal: UpdateJournal =
                serde_json::from_slice(&fs::read(&journal_path).unwrap()).unwrap();
            journal.pid = i32::MAX as u32;
            persist_journal(&journal_path, &journal).unwrap();

            let mut recovery_lock = UpdateLock::acquire(&fixture.context.home).unwrap();
            recover_incomplete_update(&fixture.context, &openclaw).unwrap();
            recovery_lock.release().unwrap();
            let recovered: UpdateJournal =
                serde_json::from_slice(&fs::read(&journal_path).unwrap()).unwrap();
            assert_eq!(
                checked_skill_hashes(fixture.context.skill_path.parent().unwrap()).unwrap(),
                skill_before,
                "phase {phase:?}"
            );
            assert_eq!(recovered.phase, UpdatePhase::RolledBack, "phase {phase:?}");
            assert!(
                healthy_runtime(&fixture.context).unwrap().ok,
                "phase {phase:?}"
            );
            if phase >= UpdatePhase::Switched {
                assert_eq!(
                    fs::canonicalize(fixture.context.home.join("current")).unwrap(),
                    fs::canonicalize(fixture.context.home.join("releases/2.1.0")).unwrap(),
                    "phase {phase:?}"
                );
                assert!(
                    openclaw.events.lock().unwrap().ends_with(&[
                        "stop".to_owned(),
                        "start".to_owned(),
                        "ready".to_owned(),
                        "validate:2.1.0".to_owned(),
                    ]),
                    "recovery must restart the old gateway after phase {phase:?}"
                );
            }
        }
    }

    fn dead_interrupted_fixture() -> (TransactionFixture, PathBuf, UpdateJournal) {
        let fixture = transaction_fixture();
        let error = apply_update_inner(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &MockOpenClaw::default(),
            Some(UpdatePhase::Switched),
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("injected_crash"));
        let path = fs::read_dir(fixture.context.home.join("update/journals"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut journal: UpdateJournal = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        journal.pid = i32::MAX as u32;
        persist_journal(&path, &journal).unwrap();
        let lock_path = fixture.context.home.join("update/update.lock");
        let mut lock: LockDocument =
            serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
        lock.pid = i32::MAX as u32;
        fs::write(lock_path, serde_json::to_vec(&lock).unwrap()).unwrap();
        (fixture, path, journal)
    }

    fn seed_review_jobs(fixture: &TransactionFixture) {
        use crate::source_learning::{SourcePrepareRequest, SourceProposalInput};
        use crate::topics::{TopicInput, TopicPrepareRequest, TopicProposalInput};
        let mut store =
            crate::Store::open(fixture.context.home.join("state/moon.sqlite"), 64).unwrap();
        let quote = "The update fixture retains evidence and review proposals.";
        let mut claim = String::new();
        for key in ["pending", "review", "accepted"] {
            let input = serde_json::from_value(serde_json::json!({"schema_version":1,"source_key":key,"kind":"external_document","author":"Fixture","content":quote})).unwrap();
            store
                .source_import("update-test", input, None, true)
                .unwrap();
            if key == "pending" {
                continue;
            }
            let prepared = store
                .source_learning_prepare(&SourcePrepareRequest {
                    scope: "update-test".into(),
                    key: Some(key.into()),
                    max_bytes: 65536,
                    lease_ms: 60000,
                    preview: false,
                })
                .unwrap();
            let proposal: SourceProposalInput = serde_json::from_value(
                serde_json::json!({"schema_version":1,"claims":[{"quote":quote}]}),
            )
            .unwrap();
            let job = prepared["job_id"].as_str().unwrap();
            let review = store
                .source_learning_submit(
                    "update-test",
                    job,
                    prepared["lease_token"].as_str().unwrap(),
                    proposal,
                )
                .unwrap();
            if key == "accepted" {
                let accepted = store
                    .source_learning_accept(
                        "update-test",
                        job,
                        review["result_hash"].as_str().unwrap(),
                    )
                    .unwrap();
                claim = accepted["claim_ids"][0].as_str().unwrap().to_owned();
            }
        }
        for key in ["pending", "review"] {
            let input: TopicInput = serde_json::from_value(serde_json::json!({"schema_version":1,"key":key,"title":"Update preservation","claim_ids":[claim],"topic_ids":[]})).unwrap();
            store.topic_put("update-test", input, None).unwrap();
            if key == "pending" {
                continue;
            }
            let prepared = store
                .topic_prepare(&TopicPrepareRequest {
                    scope: "update-test".into(),
                    key: Some(key.into()),
                    max_bytes: 65536,
                    lease_ms: 60000,
                    preview: false,
                })
                .unwrap();
            let proposal: TopicProposalInput = serde_json::from_value(serde_json::json!({"schema_version":1,"review_complete":true,"statements":[{"kind":"fact","text":quote,"input_ids":[claim]}]})).unwrap();
            store
                .topic_submit(
                    "update-test",
                    prepared["job_id"].as_str().unwrap(),
                    prepared["lease_token"].as_str().unwrap(),
                    proposal,
                )
                .unwrap();
        }
        rusqlite::Connection::open(store.path()).unwrap().execute(
            "INSERT INTO learning_runs(run_id,run_key,scope,status,created_at_ms,snapshot_hash,snapshot_json) VALUES('fixture-run','fixture-key','update-test','failed',1,'fixture','private snapshot sentinel')", []).unwrap();
    }

    #[test]
    fn all_learning_leases_block_preflight_and_recovery_without_clobbering_jobs() {
        for (table, _, expiry) in LEARNING_JOB_TABLES {
            let (fixture, path, journal) = dead_interrupted_fixture();
            seed_review_jobs(&fixture);
            let database = fixture.context.home.join("state/moon.sqlite");
            let connection = rusqlite::Connection::open(&database).unwrap();
            let now = chrono::Utc::now().timestamp_millis();
            match *table {
                "l1_intake_jobs" => {
                    let mut store = crate::Store::open(&database, 64).unwrap();
                    let key = "e".repeat(64);
                    let owners = vec!["discord:10000000000000001".to_string()];
                    let session = "synthetic-leased-l1";
                    store
                        .bind_turn_owners(&key, &owners, &owners[0], &owners)
                        .unwrap();
                    let scope = store.admitted_memory_scope(&key, session).unwrap();
                    store
                        .record_turn_intake(
                            crate::EvidenceInput {
                                session_id: session.into(),
                                scope,
                                title: None,
                                content: "User:\nThe fixture label is silver.".into(),
                                completed_at_ms: 1,
                                metadata_json: "{}".into(),
                            },
                            Some(&key),
                            crate::memory::IntakeMode::QueueL1,
                        )
                        .unwrap();
                    store.l1_prepare(Some(session), 60000).unwrap();
                }
                "source_learning_jobs" => {
                    crate::Store::open(&database, 64)
                        .unwrap()
                        .source_learning_prepare(&crate::source_learning::SourcePrepareRequest {
                            scope: "update-test".into(),
                            key: Some("pending".into()),
                            max_bytes: 65536,
                            lease_ms: 60000,
                            preview: false,
                        })
                        .unwrap();
                }
                "topic_jobs" => {
                    crate::Store::open(&database, 64)
                        .unwrap()
                        .topic_prepare(&crate::topics::TopicPrepareRequest {
                            scope: "update-test".into(),
                            key: Some("pending".into()),
                            max_bytes: 65536,
                            lease_ms: 60000,
                            preview: false,
                        })
                        .unwrap();
                }
                "learning_runs" => {
                    connection.execute("UPDATE learning_runs SET status='prepared',lease_until_ms=?1 WHERE run_id='fixture-run'", [now+60000]).unwrap();
                }
                "relationship_jobs" => {
                    let mut store = crate::Store::open(&database, 64).unwrap();
                    let actor = "discord:10000000000000001";
                    for text in [
                        "The silversmith uses nickel.",
                        "The silversmith uses copper.",
                    ] {
                        store.publish_memory(actor, "fact", text, None).unwrap();
                    }
                    let result = crate::relationships::review::prepare(
                        &mut store, "l1", 1, None, 60000, None, false,
                    )
                    .unwrap();
                    assert_eq!(result["status"], "prepared");
                }
                "weekly_attempts" => {
                    let mut store = crate::Store::open(&database, 64).unwrap();
                    store
                        .publish_memory(
                            "discord:10000000000000001",
                            "fact",
                            "The weekly fixture uses an amber seal.",
                            None,
                        )
                        .unwrap();
                    let cutoff = crate::store::now_ms();
                    let date = chrono::Utc::now().date_naive().to_string();
                    let claimed =
                        crate::weekly::prepare(&mut store, &date, cutoff, 8, 4, 8, 60000).unwrap();
                    assert_eq!(claimed["status"], "prepared");
                }
                "knowledge_review_attempts" => {
                    connection.execute("INSERT INTO knowledge_review_jobs(job_id,source_job,created_at_ms) SELECT job_id,job_id,1 FROM source_learning_jobs WHERE status='review' LIMIT 1",[]).unwrap();
                    connection.execute("INSERT INTO knowledge_review_attempts(job_id,occurrence,lease_token,lease_until_ms,packet_hash,status) SELECT job_id,'2026-10-04','fixture',?1,'fixture','leased' FROM knowledge_review_jobs",[now+60000]).unwrap();
                }
                _ => unreachable!("unhandled learning lease"),
            }
            let before = learning_snapshot(&database, None).unwrap();
            let openclaw = MockOpenClaw::default();
            let error = preflight_update(
                &fixture.context,
                &fixture.release,
                &fixture.archive,
                &openclaw,
            )
            .unwrap_err();
            assert_eq!(error_code(&error), Some("active_learning_lease"), "{table}");
            assert!(openclaw.events.lock().unwrap().is_empty());
            let mut recovering = journal.clone();
            let error =
                rollback_update(&fixture.context, &mut recovering, &path, &openclaw).unwrap_err();
            assert_eq!(error_code(&error), Some("active_learning_lease"), "{table}");
            assert_eq!(learning_snapshot(&database, None).unwrap(), before);
            assert_eq!(
                fs::canonicalize(fixture.context.home.join("current")).unwrap(),
                fs::canonicalize(fixture.context.home.join("releases/2.2.0")).unwrap()
            );
            connection
                .execute(
                    &format!("UPDATE {table} SET {expiry}=0 WHERE {expiry} IS NOT NULL"),
                    [],
                )
                .unwrap();
            ensure_learning_quiescent(&database).unwrap();
        }
    }

    #[test]
    fn updates_and_rollbacks_preserve_pending_review_and_completed_learning_jobs() {
        for fail_validation in [false, true] {
            let fixture = transaction_fixture();
            seed_review_jobs(&fixture);
            let database = fixture.context.home.join("state/moon.sqlite");
            let before = learning_snapshot(&database, None).unwrap();
            assert_eq!(before["source_learning_jobs"].rows.len(), 3);
            assert_eq!(before["topic_jobs"].rows.len(), 2);
            let openclaw = MockOpenClaw {
                validation_failures: Mutex::new(usize::from(fail_validation)),
                ..MockOpenClaw::default()
            };
            let result = apply_update(
                &fixture.context,
                &fixture.release,
                &fixture.archive,
                &openclaw,
            );
            if fail_validation {
                assert_eq!(error_code(&result.unwrap_err()), Some("rollback_completed"));
            } else {
                assert!(result.unwrap().ok);
            }
            assert_eq!(learning_snapshot(&database, None).unwrap(), before);
            let backup = fs::read_dir(fixture.context.home.join("backups"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_eq!(read_learning_snapshot(&backup).unwrap(), before);
            assert!(
                !fs::read_to_string(backup.join("learning-jobs.json"))
                    .unwrap()
                    .contains("private snapshot sentinel")
            );
        }
    }

    #[test]
    fn rollback_preserves_learning_completed_after_candidate_restart() {
        let fixture = transaction_fixture();
        seed_review_jobs(&fixture);
        let database = fixture.context.home.join("state/moon.sqlite");
        let before = learning_snapshot(&database, None).unwrap();
        let openclaw = MockOpenClaw {
            complete_source_on_validate: Some(fixture.context.home.clone()),
            ..MockOpenClaw::default()
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("rollback_failed"));
        assert!(error.to_string().contains("operator recovery required"));
        let after = learning_snapshot(&database, None).unwrap();
        assert_ne!(after, before);
        let completed: i64 = rusqlite::Connection::open(&database)
            .unwrap()
            .query_row(
                "SELECT count(*) FROM source_learning_jobs WHERE status='complete'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(completed, 2);
        assert_eq!(
            fs::canonicalize(fixture.context.home.join("current")).unwrap(),
            fs::canonicalize(fixture.context.home.join("releases/2.2.0")).unwrap()
        );
        assert_eq!(
            openclaw.events.lock().unwrap().as_slice(),
            ["stop", "start", "ready", "validate:2.2.0", "stop"]
        );
        let path = fs::read_dir(fixture.context.home.join("update/journals"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut journal: UpdateJournal = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(journal.candidate_gateway_started && journal.current_switched);
        journal.pid = i32::MAX as u32;
        persist_journal(&path, &journal).unwrap();
        let lock_path = fixture.context.home.join("update/update.lock");
        let mut lock: LockDocument =
            serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
        lock.pid = i32::MAX as u32;
        fs::write(lock_path, serde_json::to_vec(&lock).unwrap()).unwrap();
        let error = recover_pending_update(&fixture.context, &MockOpenClaw::default()).unwrap_err();
        assert_eq!(error_code(&error), Some("rollback_failed"));
        assert_eq!(learning_snapshot(&database, None).unwrap(), after);
    }

    #[test]
    fn managed_skill_follows_openclaw_profile_precedence() {
        let home = Path::new("/home/operator");
        for (profile, state, config, root, config_path) in [
            (
                None,
                Some("/custom/state"),
                Some("/config/openclaw.json"),
                "/custom/state",
                "/config/openclaw.json",
            ),
            (
                None,
                None,
                Some("~/config/custom.json"),
                "/home/operator/config",
                "/home/operator/config/custom.json",
            ),
            (
                Some("Dev"),
                None,
                None,
                "/home/operator/.openclaw-Dev",
                "/home/operator/.openclaw-Dev/openclaw.json",
            ),
            (
                Some("DEFAULT"),
                None,
                None,
                "/home/operator/.openclaw",
                "/home/operator/.openclaw/openclaw.json",
            ),
        ] {
            assert_eq!(
                resolve_profile_paths(home, profile, state, config).unwrap(),
                (
                    PathBuf::from(config_path),
                    Path::new(root).join("skills/moon/SKILL.md")
                )
            );
        }
    }

    #[test]
    fn restart_checkpoint_includes_tables_absent_from_the_old_schema() {
        let (fixture, path, mut journal) = dead_interrupted_fixture();
        let database = fixture.context.home.join("state/moon.sqlite");
        let backup = journal.backup_path.as_ref().unwrap();
        let mut old = learning_snapshot(&database, None).unwrap();
        old.retain(|table, _| table.starts_with("learning_"));
        fs::write(
            backup.join("learning-jobs.json"),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        write_new_file(
            &backup.join("candidate-database.sha256"),
            database_fingerprint(&learning_connection(&database).unwrap(), backup)
                .unwrap()
                .as_bytes(),
            0o600,
        )
        .unwrap();
        // The old schema projection cannot detect work in newly added tables.
        let mut store = crate::Store::open(&database, 64).unwrap();
        let input = serde_json::from_value(serde_json::json!({"schema_version":1,"source_key":"new-source","kind":"external_document","content":"New acknowledged candidate work."})).unwrap();
        store
            .source_import("update-test", input, None, true)
            .unwrap();
        drop(store);
        verify_learning_jobs(&database, &old).unwrap();
        journal.candidate_gateway_started = true;
        persist_journal(&path, &journal).unwrap();
        let error = rollback_update(
            &fixture.context,
            &mut journal,
            &path,
            &MockOpenClaw::default(),
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("database_changed_after_restart"));
        assert_eq!(
            learning_snapshot(&database, None).unwrap()["source_learning_jobs"]
                .rows
                .len(),
            1
        );
    }

    #[test]
    fn restart_checkpoint_preserves_ordinary_writes_and_refuses_incomplete_proof() {
        let (fixture, path, mut journal) = dead_interrupted_fixture();
        let database = fixture.context.home.join("state/moon.sqlite");
        let backup = journal.backup_path.clone().unwrap();
        journal.candidate_gateway_started = true;
        let control = MockOpenClaw::default();
        let error = rollback_update(&fixture.context, &mut journal, &path, &control).unwrap_err();
        assert!(error.to_string().contains("checkpoint unavailable"));
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection.execute_batch("PRAGMA wal_autocheckpoint=0; INSERT INTO metadata(key,value) VALUES ('test-wal','present')").unwrap();
        assert!(
            fs::metadata(database.with_file_name("moon.sqlite-wal"))
                .unwrap()
                .len()
                > 32
        );
        let fingerprint =
            database_fingerprint(&learning_connection(&database).unwrap(), &backup).unwrap();
        write_new_file(
            &backup.join("candidate-database.sha256"),
            fingerprint.as_bytes(),
            0o600,
        )
        .unwrap();
        connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        assert_eq!(
            database_fingerprint(&learning_connection(&database).unwrap(), &backup).unwrap(),
            fingerprint
        );
        drop(connection);
        let jobs = learning_snapshot(&database, None).unwrap();
        let store = crate::Store::open(&database, 64).unwrap();
        let acknowledged = serde_json::json!("acknowledged");
        store.set_state("operator-state", &acknowledged).unwrap();
        drop(store);
        assert_eq!(learning_snapshot(&database, None).unwrap(), jobs);
        let error = rollback_update(&fixture.context, &mut journal, &path, &control).unwrap_err();
        assert_eq!(error_code(&error), Some("database_changed_after_restart"));
        assert!(journal.current_switched);
        assert_eq!(
            crate::Store::open_existing(&database, 64)
                .unwrap()
                .get_state("operator-state")
                .unwrap(),
            Some(acknowledged)
        );
    }

    #[test]
    fn verified_restore_excludes_intervening_writers_and_keeps_the_database_inode() {
        let (fixture, _, journal) = dead_interrupted_fixture();
        let database = fixture.context.home.join("state/moon.sqlite");
        let backup = journal.backup_path.unwrap().join("moon.sqlite");
        let mut locked = lock_candidate_database(&database).unwrap();
        let competing = rusqlite::Connection::open(&database).unwrap();
        competing.busy_timeout(Duration::ZERO).unwrap();
        let error = competing.execute_batch("BEGIN IMMEDIATE").unwrap_err();
        assert_eq!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy)
        );
        #[cfg(unix)]
        let inode = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&database).unwrap());
        restore_database(&fixture.context, &backup, "locked-test", Some(&mut locked)).unwrap();
        #[cfg(unix)]
        assert_eq!(
            inode,
            std::os::unix::fs::MetadataExt::ino(&fs::metadata(&database).unwrap())
        );
        assert!(competing.execute_batch("BEGIN IMMEDIATE").is_err());
        drop(locked);
        competing
            .execute_batch("BEGIN IMMEDIATE; ROLLBACK;")
            .unwrap();
    }

    #[test]
    fn job_checkpoint_accepts_additive_columns_but_rejects_changed_or_missing_jobs() {
        let fixture = transaction_fixture();
        seed_review_jobs(&fixture);
        let database = fixture.context.home.join("state/moon.sqlite");
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection
            .execute_batch(concat!(
                concat!(
                    include_str!("../tests/fixtures/pre_graph_schema.sql"),
                    include_str!("../tests/fixtures/pre_weekly_schema.sql"),
                    include_str!("../tests/fixtures/pre_relationship_schema.sql")
                ),
                include_str!("../tests/fixtures/pre_speaker_schema.sql"),
                include_str!("../tests/fixtures/pre_audience_schema.sql")
            ))
            .unwrap();
        // Recreate schema 12 to check both added columns and the new retry tables.
        connection
            .execute_batch(
                "DROP TABLE learning_retry_terms; DROP TABLE learning_evidence_retries;
            DELETE FROM schema_migrations WHERE version >= 13;
            ALTER TABLE source_learning_jobs DROP COLUMN failure_code;
            ALTER TABLE topic_jobs DROP COLUMN failure_code; PRAGMA user_version=12;",
            )
            .unwrap();
        let before = learning_snapshot(&database, None).unwrap();
        crate::Store::open(&database, 64).unwrap();
        verify_learning_jobs(&database, &before).unwrap();
        let migrated = learning_snapshot(&database, None).unwrap();
        connection
            .execute_batch("DROP TABLE master_discord_principals")
            .unwrap();
        assert!(
            verify_learning_jobs(&database, &migrated)
                .unwrap_err()
                .to_string()
                .contains("removed a learning job table")
        );
        for sql in [
            "UPDATE source_learning_jobs SET proposals_json='changed proposal' WHERE status='review'",
            "UPDATE topic_jobs SET result_hash='changed result' WHERE status='review'",
            "DELETE FROM learning_runs",
            "DELETE FROM topic_dependencies",
            "INSERT INTO learning_runs SELECT 'new-run',run_key,scope,status,created_at_ms,completed_at_ms,lease_until_ms,snapshot_hash,snapshot_json,outcome_json FROM learning_runs LIMIT 1",
        ] {
            let mutated = transaction_fixture();
            seed_review_jobs(&mutated);
            let database = mutated.context.home.join("state/moon.sqlite");
            let before = learning_snapshot(&database, None).unwrap();
            rusqlite::Connection::open(&database)
                .unwrap()
                .execute_batch(sql)
                .unwrap();
            let error = verify_learning_jobs(&database, &before).unwrap_err();
            assert_eq!(error_code(&error), Some("learning_jobs_changed"));
        }
    }

    #[test]
    fn whole_skill_rollback_preserves_unrelated_edits_and_handles_missing_directory() {
        for missing_directory in [false, true] {
            let (fixture, _, _) = dead_interrupted_fixture();
            let root = fixture.context.skill_path.parent().unwrap();
            let retained = root.with_file_name("interrupted-previous");
            if missing_directory {
                fs::rename(root, &retained).unwrap();
            } else {
                fs::write(root.join("local-notes.txt"), "edited user note").unwrap();
                fs::write(root.join("new-local-note.txt"), "new user note").unwrap();
            }
            recover_pending_update(&fixture.context, &MockOpenClaw::default()).unwrap();
            assert_eq!(
                fs::read_to_string(root.join("docs/workflow.md")).unwrap(),
                "old workflow"
            );
            assert!(!root.join("docs/source-learning.md").exists());
            assert_eq!(
                fs::read_to_string(root.join("local-notes.txt")).unwrap(),
                if missing_directory {
                    "original user note"
                } else {
                    "edited user note"
                }
            );
            if !missing_directory {
                assert_eq!(
                    fs::read_to_string(root.join("new-local-note.txt")).unwrap(),
                    "new user note"
                );
            } else {
                assert!(retained.is_dir());
            }
        }
    }

    #[test]
    fn rollback_refuses_changed_managed_docs_without_overwriting_them() {
        let (fixture, _, _) = dead_interrupted_fixture();
        let document = fixture
            .context
            .skill_path
            .parent()
            .unwrap()
            .join("docs/workflow.md");
        fs::write(&document, "user edit after update").unwrap();
        let error = recover_pending_update(&fixture.context, &MockOpenClaw::default()).unwrap_err();
        assert_eq!(error_code(&error), Some("rollback_failed"));
        assert_eq!(
            fs::read_to_string(document).unwrap(),
            "user edit after update"
        );
        assert_eq!(
            fs::canonicalize(fixture.context.home.join("current")).unwrap(),
            fs::canonicalize(fixture.context.home.join("releases/2.2.0")).unwrap()
        );
    }

    #[test]
    fn legacy_file_only_skill_backup_remains_recoverable() {
        let (fixture, _, journal) = dead_interrupted_fixture();
        let backup = journal.backup_path.unwrap();
        fs::remove_file(backup.join("skill-layout.json")).unwrap();
        fs::remove_dir_all(backup.join("files/skill/docs")).unwrap();
        recover_pending_update(&fixture.context, &MockOpenClaw::default()).unwrap();
        assert!(
            fs::read_to_string(&fixture.context.skill_path)
                .unwrap()
                .contains("2.1.0")
        );
        assert_eq!(
            fs::read_to_string(
                fixture
                    .context
                    .skill_path
                    .parent()
                    .unwrap()
                    .join("docs/workflow.md")
            )
            .unwrap(),
            "new workflow"
        );
    }

    #[cfg(unix)]
    #[test]
    fn skill_symlinks_and_unsafe_rollback_paths_are_rejected() {
        let fixture = transaction_fixture();
        let root = fixture.context.skill_path.parent().unwrap();
        let outside = fixture._root.path().join("outside-note");
        fs::write(&outside, "outside sentinel").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("docs/unsafe.md")).unwrap();
        assert!(validate_skill_location(&fixture.context.skill_path).is_err());
        assert_eq!(fs::read_to_string(outside).unwrap(), "outside sentinel");
        let (fixture, _, journal) = dead_interrupted_fixture();
        let backup = journal.backup_path.unwrap();
        let mut layout = read_skill_layout(&backup).unwrap().unwrap();
        layout.managed_paths.insert("../../outside".into());
        write_skill_layout(&backup, &layout).unwrap();
        assert!(
            read_skill_layout(&backup)
                .unwrap_err()
                .to_string()
                .contains("unsafe")
        );
        assert!(recover_pending_update(&fixture.context, &MockOpenClaw::default()).is_err());
    }

    #[test]
    fn skill_merge_rejects_case_ambiguous_files_and_directories() {
        for existing in ["docs/Workflow.md", "Docs/local.md"] {
            let prior = BTreeMap::from([(existing.into(), "prior".into())]);
            let candidate = BTreeMap::from([("docs/workflow.md".into(), "candidate".into())]);
            assert!(ensure_skill_case_compatible(&prior, &candidate).is_err());
        }
        let prior = BTreeMap::from([("docs/local.md".into(), "prior".into())]);
        let candidate = BTreeMap::from([("docs/workflow.md".into(), "candidate".into())]);
        ensure_skill_case_compatible(&prior, &candidate).unwrap();

        let fixture = transaction_fixture();
        let root = fixture.context.skill_path.parent().unwrap();
        fs::remove_file(root.join("docs/workflow.md")).unwrap();
        fs::rename(root.join("docs"), root.join("Docs")).unwrap();
        let before = checked_skill_hashes(root).unwrap();
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &MockOpenClaw::default(),
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("rollback_completed"));
        assert_eq!(checked_skill_hashes(root).unwrap(), before);
        assert!(root.join("Docs").is_dir());
    }

    #[test]
    fn invalid_skill_is_rejected_before_switching_or_stopping_gateway() {
        let fixture = transaction_fixture();
        fs::remove_file(&fixture.context.skill_path).unwrap();
        fs::create_dir(&fixture.context.skill_path).unwrap();
        let openclaw = MockOpenClaw::default();
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .unwrap_err();
        assert!(error.to_string().contains("no SKILL.md"));
        assert!(!fixture.context.home.join("current").exists());
        assert!(!fixture.context.home.join("update/update.lock").exists());
        assert!(openclaw.events.lock().unwrap().is_empty());
        assert!(healthy_runtime(&fixture.context).unwrap().ok);
    }

    #[test]
    fn retry_after_rollback_reuses_only_the_verified_inactive_release() {
        let mut fixture = transaction_fixture();
        let openclaw = MockOpenClaw {
            validation_failures: Mutex::new(1),
            ..MockOpenClaw::default()
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("rollback_completed"));
        fixture.context.identity.executable =
            fs::canonicalize(fixture.context.home.join("bin/moon"))
                .unwrap()
                .to_string_lossy()
                .into_owned();
        let result = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .unwrap();
        assert!(result.ok && result.changed);
        assert_eq!(
            fs::canonicalize(fixture.context.home.join("current")).unwrap(),
            fs::canonicalize(fixture.context.home.join("releases/2.2.0")).unwrap()
        );

        let bad = transaction_fixture();
        let retained = bad.context.home.join("releases/2.2.0");
        fs::create_dir_all(&retained).unwrap();
        fs::write(retained.join("unverified"), "preserve this evidence").unwrap();
        let untouched = MockOpenClaw::default();
        assert!(apply_update(&bad.context, &bad.release, &bad.archive, &untouched).is_err());
        assert!(untouched.events.lock().unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(retained.join("unverified")).unwrap(),
            "preserve this evidence"
        );
    }

    #[test]
    fn recovery_precedes_same_version_and_unhealthy_preflight() {
        let (mut fixture, path, _) = dead_interrupted_fixture();
        fixture.context.identity.version = "2.2.0".to_owned();
        fixture.context.identity.git_commit = "b".repeat(40);
        // A partial migration may be unreadable to normal preflight.
        fs::write(
            fixture.context.home.join("state/moon.sqlite"),
            "interrupted migration",
        )
        .unwrap();
        let openclaw = MockOpenClaw::default();
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("interrupted_update_recovered"));
        let journal: UpdateJournal = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(journal.phase, UpdatePhase::RolledBack);
        assert!(healthy_runtime(&fixture.context).unwrap().ok);
        assert_eq!(
            openclaw.events.lock().unwrap().as_slice(),
            ["stop", "start", "ready", "validate:2.1.0"]
        );
        assert!(!has_incomplete_update(&fixture.context.home).unwrap());
    }

    #[test]
    fn recovery_recognises_legacy_switch_intent_and_failed_rollbacks() {
        for legacy_flag in [false, true] {
            let (fixture, path, mut journal) = dead_interrupted_fixture();
            if legacy_flag {
                journal.current_switched = false;
                journal.changed = false;
                journal.target_release = None;
                journal.phase = UpdatePhase::Quiesced;
            } else {
                journal.phase = UpdatePhase::RollbackFailed;
            }
            persist_journal(&path, &journal).unwrap();
            assert!(recover_pending_update(&fixture.context, &MockOpenClaw::default()).unwrap());
            assert_eq!(
                fs::canonicalize(fixture.context.home.join("current")).unwrap(),
                fs::canonicalize(fixture.context.home.join("releases/2.1.0")).unwrap()
            );
        }
    }

    #[test]
    fn restored_rollback_readiness_failure_preserves_new_writes_on_retry() {
        let fixture = transaction_fixture();
        let openclaw = MockOpenClaw {
            ready_failures: Mutex::new(2),
            check_rollback_marker: Some(fixture.context.home.clone()),
            ..MockOpenClaw::default()
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("rollback_failed"));
        let path = fs::read_dir(fixture.context.home.join("update/journals"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut journal: UpdateJournal = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(journal.changed && journal.gateway_stopped && !journal.current_switched);
        let mut store =
            crate::Store::open(fixture.context.home.join("state/moon.sqlite"), 64).unwrap();
        store
            .remember(crate::MemoryInput {
                memory_kind: "fact".to_owned(),
                scope: "test".to_owned(),
                title: None,
                content:
                    "A new memory accepted by the restored gateway after the readiness probe failed"
                        .to_owned(),
                importance: 0.5,
                confidence: 1.0,
                pinned: false,
            })
            .unwrap();
        drop(store);
        journal.pid = i32::MAX as u32;
        persist_journal(&path, &journal).unwrap();
        let lock_path = fixture.context.home.join("update/update.lock");
        let mut lock: LockDocument =
            serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
        lock.pid = i32::MAX as u32;
        fs::write(lock_path, serde_json::to_vec(&lock).unwrap()).unwrap();
        let retry = MockOpenClaw::default();
        assert!(recover_pending_update(&fixture.context, &retry).unwrap());
        assert_eq!(
            healthy_runtime(&fixture.context).unwrap().active_memories,
            2
        );
        assert_eq!(
            retry.events.lock().unwrap().as_slice(),
            ["start", "ready", "validate:2.1.0"]
        );
        let completed: UpdateJournal = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(completed.phase, UpdatePhase::RolledBack);
        assert!(!completed.current_switched);
    }

    #[test]
    fn legacy_rollback_already_on_prior_release_requires_manual_inspection() {
        let (fixture, path, mut journal) = dead_interrupted_fixture();
        switch_current(
            &fixture.context,
            journal.prior_release.as_deref().unwrap(),
            "legacy-restored",
        )
        .unwrap();
        journal.phase = UpdatePhase::RollbackFailed;
        persist_journal(&path, &journal).unwrap();
        let before = fs::read(fixture.context.home.join("state/moon.sqlite")).unwrap();
        let openclaw = MockOpenClaw::default();
        let error = recover_pending_update(&fixture.context, &openclaw).unwrap_err();
        assert_eq!(error_code(&error), Some("recovery_ambiguous"));
        assert!(openclaw.events.lock().unwrap().is_empty());
        assert_eq!(
            fs::read(fixture.context.home.join("state/moon.sqlite")).unwrap(),
            before
        );
    }

    #[test]
    fn recovery_preserves_superseded_journals_and_refuses_equal_timestamp_ambiguity() {
        let (fixture, path, mut old) = dead_interrupted_fixture();
        old.phase = UpdatePhase::RollbackFailed;
        old.started_at = "2026-09-01T00:00:00Z".to_owned();
        persist_journal(&path, &old).unwrap();
        let mut committed = old.clone();
        committed.transaction_id = "newer-completed".to_owned();
        committed.phase = UpdatePhase::Committed;
        committed.gateway_stopped = false;
        committed.started_at = "2026-09-01T00:00:01Z".to_owned();
        let committed_path = path.parent().unwrap().join("newer-completed.json");
        persist_journal(&committed_path, &committed).unwrap();
        let before = fs::read(fixture.context.home.join("state/moon.sqlite")).unwrap();
        let openclaw = MockOpenClaw::default();
        assert!(!recover_pending_update(&fixture.context, &openclaw).unwrap());
        assert!(openclaw.events.lock().unwrap().is_empty());
        assert_eq!(
            fs::read(fixture.context.home.join("state/moon.sqlite")).unwrap(),
            before
        );
        let preserved: UpdateJournal = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(preserved.phase, UpdatePhase::RollbackFailed);
        old.started_at = committed.started_at;
        persist_journal(&path, &old).unwrap();
        let error = recover_pending_update(&fixture.context, &openclaw).unwrap_err();
        assert_eq!(error_code(&error), Some("recovery_ambiguous"));
        assert!(openclaw.events.lock().unwrap().is_empty());
        assert_eq!(
            fs::read(fixture.context.home.join("state/moon.sqlite")).unwrap(),
            before
        );
        fs::remove_file(committed_path).unwrap();
        let mut competing = old.clone();
        competing.transaction_id = "competing-incomplete".to_owned();
        competing.started_at = "2026-09-01T00:00:02Z".to_owned();
        persist_journal(
            &path.parent().unwrap().join("competing-incomplete.json"),
            &competing,
        )
        .unwrap();
        let error = recover_pending_update(&fixture.context, &openclaw).unwrap_err();
        assert_eq!(error_code(&error), Some("recovery_ambiguous"));
        assert!(openclaw.events.lock().unwrap().is_empty());
    }

    #[test]
    fn rollback_snapshot_includes_writes_accepted_before_stop() {
        struct WriteBeforeStop {
            home: PathBuf,
            calls: Mutex<usize>,
            inner: MockOpenClaw,
        }
        impl OpenClawControl for WriteBeforeStop {
            fn version(&self) -> Result<String> {
                self.inner.version()
            }
            fn stop(&self) -> Result<()> {
                let mut calls = self.calls.lock().unwrap();
                *calls += 1;
                if *calls == 1 {
                    let mut store = crate::Store::open(self.home.join("state/moon.sqlite"), 64)?;
                    store.remember(crate::MemoryInput {
                        memory_kind: "fact".to_owned(),
                        scope: "test".to_owned(),
                        title: Some("before shutdown".to_owned()),
                        content: "A memory committed immediately before shutdown".to_owned(),
                        importance: 0.5,
                        confidence: 1.0,
                        pinned: false,
                    })?;
                    assert_eq!(store.health()?.active_memories, 2);
                }
                self.inner.stop()
            }
            fn start(&self) -> Result<()> {
                self.inner.start()
            }
            fn verify_slots(&self, s: &MoonIntegrationSnapshot) -> Result<()> {
                self.inner.verify_slots(s)
            }
            fn validate(&self, v: &str, s: &MoonIntegrationSnapshot) -> Result<()> {
                self.inner.validate(v, s)
            }
            fn wait_ready(&self, t: Duration) -> Result<()> {
                self.inner.wait_ready(t)
            }
        }
        let fixture = transaction_fixture();
        let openclaw = WriteBeforeStop {
            home: fixture.context.home.clone(),
            calls: Mutex::new(0),
            inner: MockOpenClaw {
                validation_failures: Mutex::new(1),
                ..MockOpenClaw::default()
            },
        };
        let error = apply_update(
            &fixture.context,
            &fixture.release,
            &fixture.archive,
            &openclaw,
        )
        .unwrap_err();
        assert_eq!(error_code(&error), Some("rollback_completed"));
        assert_eq!(
            healthy_runtime(&fixture.context).unwrap().active_memories,
            2
        );
    }

    #[test]
    fn database_restoration_is_staged_and_not_limited_by_release_archive_size() {
        let fixture = transaction_fixture();
        let database = fixture.context.home.join("state/moon.sqlite");
        let backup = fixture._root.path().join("large-backup.sqlite");
        crate::Store::open_existing(&database, 64)
            .unwrap()
            .backup_to(&backup)
            .unwrap();
        let file = OpenOptions::new().write(true).open(&backup).unwrap();
        file.set_len(MAX_ARCHIVE_BYTES + 4096).unwrap();
        drop(file);
        assert!(
            crate::Store::open_existing(&backup, 64)
                .unwrap()
                .health()
                .unwrap()
                .ok
        );
        restore_database(&fixture.context, &backup, "large", None).unwrap();
        assert!(fs::metadata(&database).unwrap().len() > MAX_ARCHIVE_BYTES);
        assert!(healthy_runtime(&fixture.context).unwrap().ok);

        let rejected = transaction_fixture();
        let database = rejected.context.home.join("state/moon.sqlite");
        let backup = rejected._root.path().join("rejected.sqlite");
        crate::Store::open_existing(&database, 64)
            .unwrap()
            .backup_to(&backup)
            .unwrap();
        let original = fs::read(&database).unwrap();
        fs::write(
            rejected.context.home.join("bin/moon"),
            "#!/bin/sh\nexit 9\n",
        )
        .unwrap();
        let error = restore_database(&rejected.context, &backup, "rejected", None).unwrap_err();
        assert!(error.to_string().contains("health check failed"));
        assert_eq!(fs::read(&database).unwrap(), original);
        assert!(
            fs::read_dir(database.parent().unwrap())
                .unwrap()
                .filter_map(Result::ok)
                .all(|entry| !entry
                    .file_name()
                    .to_string_lossy()
                    .contains("failed-rejected"))
        );
    }
}
