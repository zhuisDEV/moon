use super::*;
use crate::release::{
    ManifestSignature, RELEASE_MANIFEST_SCHEMA, ReleaseChannel, SIGNATURE_SCHEMA,
    SignatureEnvelope, TrustedKey, encode_release_manifest, encode_signature_envelope,
    parse_release_asset,
};
use ed25519_dalek::{Signer, SigningKey};
use std::process::{Child, Stdio};
use std::sync::Mutex;

#[test]
fn bridge_accepts_only_its_signed_release_inputs() {
    let dir = tempfile::tempdir().unwrap();
    for path in ["release-manifest.json", "release-manifest.sig.json"] {
        fs::write(dir.path().join(path), b"{}").unwrap();
    }
    assert_eq!(
        error_code(&signed_release(dir.path()).unwrap_err()),
        Some("signature_invalid")
    );
}

// These tests use real distribution artifacts, supplied after a clean build.
// Only the test binary can trust this ephemeral signing key. Neither released
// executable accepts a runtime trust-root override.
fn test_signed_release(dir: &Path) -> Result<VerifiedRelease> {
    let asset = parse_release_asset(&fs::read(dir.join("release-asset.json"))?)?;
    let manifest_bytes = encode_release_manifest(&ReleaseManifest {
        schema_version: RELEASE_MANIFEST_SCHEMA,
        release_channel: ReleaseChannel::Stable,
        moon_version: asset.bundle.moon_version.clone(),
        git_tag: asset.bundle.git_tag.clone(),
        git_commit: asset.bundle.git_commit.clone(),
        published_at: "2026-01-01T00:00:00Z".into(),
        assets: vec![asset],
    })?;
    let key = SigningKey::from_bytes(&rand::random());
    let key_id = "ephemeral-rehearsal".to_owned();
    let signature_bytes = encode_signature_envelope(&SignatureEnvelope {
        schema_version: SIGNATURE_SCHEMA,
        algorithm: "ed25519".into(),
        signatures: vec![ManifestSignature {
            key_id: key_id.clone(),
            signature: hex::encode(key.sign(&manifest_bytes).to_bytes()),
        }],
    })?;
    ensure!(
        VerifiedRelease::from_bytes(
            manifest_bytes.clone(),
            signature_bytes.clone(),
            Url::parse(DEFAULT_RELEASE_BASE_URL)?
        )
        .is_err(),
        "fixture key entered production roots"
    );
    let signed = verify_release_manifest(
        &manifest_bytes,
        &signature_bytes,
        &[TrustedKey::new(key_id, key.verifying_key().to_bytes())?],
    )?;
    Ok(VerifiedRelease {
        manifest_bytes,
        signature_bytes,
        manifest: signed.manifest,
        verified_key_ids: signed.verified_key_ids,
        manifest_url: Url::parse(DEFAULT_RELEASE_BASE_URL)?,
    })
}

struct Gateway {
    system: SystemOpenClaw,
    process: Mutex<Option<Child>>,
    fail_candidate: bool,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl OpenClawControl for Gateway {
    fn start(&self) -> Result<()> {
        let child = Command::new(&self.system.executable)
            .args(["gateway", "run"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        *self.process.lock().unwrap() = Some(child);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        if let Some(mut child) = self.process.lock().unwrap().take()
            && child.try_wait()?.is_none()
        {
            // The child is the foreground fixture Gateway. Do not address a service manager.
            unsafe {
                libc::kill(child.id() as i32, libc::SIGTERM);
            }
            if child.wait_timeout(Duration::from_secs(10))?.is_none() {
                child.kill()?;
                child.wait()?;
            }
        }
        Ok(())
    }
    fn version(&self) -> Result<String> {
        self.system.version()
    }
    fn wait_ready(&self, timeout: Duration) -> Result<()> {
        self.system.wait_ready(timeout)
    }
    fn verify_slots(&self, snapshot: &MoonIntegrationSnapshot) -> Result<()> {
        self.system.verify_slots(snapshot)
    }
    fn validate(&self, expected: &str, snapshot: &MoonIntegrationSnapshot) -> Result<()> {
        self.system.validate(expected, snapshot)?;
        ensure!(
            !self.fail_candidate || expected == PRIOR,
            "injected failure after candidate registration"
        );
        Ok(())
    }
}

fn required_path(key: &str) -> Result<PathBuf> {
    let p = PathBuf::from(env::var_os(key).with_context(|| format!("{key} is required"))?);
    Ok(fs::canonicalize(p)?)
}

fn host(root: &Path, home: &Path, fail_candidate: bool) -> Result<(Gateway, PathBuf)> {
    let node = required_path("MOON_BRIDGE_NODE")?;
    let launcher = required_path("MOON_BRIDGE_OPENCLAW")?;
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    let state = root.join("openclaw");
    fs::create_dir(&state)?;
    let config = state.join("openclaw.json");
    let token = format!("fixture-{:032x}", rand::random::<u128>());
    let plugin = home.join("openclaw-plugin");
    fs::write(
        &config,
        serde_json::to_vec(&json!({
            "gateway":{"mode":"local","port":port,"bind":"loopback","auth":{"mode":"token"},"controlUi":{"enabled":false}},
            "agents":{"defaults":{"workspace":root.join("workspace"),"skipBootstrap":true,"heartbeat":{"every":"0m"}}},
            "browser":{"enabled":false},"cron":{"enabled":false},"discovery":{"mdns":{"mode":"off"}},"update":{"checkOnStart":false},
            "telemetry":{"enabled":false},"logging":{"file":root.join("gateway.log"),"consoleLevel":"silent"},
            "plugins":{"allow":["moon","memory-core"],"slots":{"contextEngine":"legacy","memory":"memory-core"},
            "load":{"paths":[plugin]},"entries":{"moon":{"enabled":true,"hooks":{"allowConversationAccess":true,"allowPromptInjection":true},
            "config":{"moonPath":home.join("bin/moon"),"moonHome":home}}}}
        }))?,
    )?;
    let wrapper = state.join("openclaw");
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\"'\"'"));
    let mut args = vec!["/usr/bin/env".to_owned(), "-i".into()];
    for (name, value) in [
        ("HOME", root),
        ("OPENCLAW_HOME", root),
        ("OPENCLAW_STATE_DIR", &state),
        ("OPENCLAW_CONFIG_PATH", &config),
        ("MOON_HOME", home),
        ("CODEX_HOME", &root.join("codex")),
    ] {
        args.push(format!("{name}={}", value.to_str().unwrap()));
    }
    args.extend([
        format!("PATH={}:/usr/bin:/bin", node.parent().unwrap().display()),
        format!("OPENCLAW_GATEWAY_TOKEN={token}"),
    ]);
    for (key, val) in [
        ("OPENCLAW_NO_RESPAWN", "1"),
        ("OPENCLAW_NO_AUTO_UPDATE", "1"),
        ("OPENCLAW_DISABLE_BONJOUR", "1"),
        ("OPENCLAW_SKIP_CHANNELS", "1"),
        ("OPENCLAW_EXEC_SHELL_SNAPSHOT", "0"),
        ("OPENCLAW_RELEASE_LAUNCHER_FORWARDED", "1"),
        ("DO_NOT_TRACK", "1"),
    ] {
        args.push(format!("{key}={val}"));
    }
    args.push(node.display().to_string());
    args.push(launcher.display().to_string());
    let body = format!(
        "#!/bin/sh\nexec {} \"$@\"\n",
        args.iter().map(|s| quote(s)).collect::<Vec<_>>().join(" ")
    );
    write_new_file(&wrapper, body.as_bytes(), 0o700)?;
    Ok((
        Gateway {
            system: SystemOpenClaw {
                executable: wrapper,
            },
            process: Mutex::new(None),
            fail_candidate,
        },
        config,
    ))
}

#[test]
#[ignore = "requires the published 2.9.5 and locally packaged candidate artifacts plus stock OpenClaw"]
fn signed_vault_bridge_rehearsal() -> Result<()> {
    let prior_dir = required_path("MOON_BRIDGE_PRIOR")?;
    let next_dir = required_path("MOON_BRIDGE_CANDIDATE")?;
    let prior = signed_release(&prior_dir)?;
    let next = test_signed_release(&next_dir)?;
    let old_asset = prior.asset_for_current_target()?;
    let new_asset = next.asset_for_current_target()?;
    let archive = fs::read(next_dir.join(&new_asset.archive.file_name))?;
    for rollback in [false, true] {
        let temp = tempfile::tempdir()?;
        let root = fs::canonicalize(temp.path())?;
        let home = root.join("moon");
        let installed = home.join("releases").join(PRIOR);
        fs::create_dir_all(installed.parent().unwrap())?;
        extract_verified_archive(
            &fs::read(prior_dir.join(&old_asset.archive.file_name))?,
            old_asset,
            &installed,
        )?;
        fs::create_dir(home.join("bin"))?;
        for (target, link) in [
            ("releases/2.9.5", "current"),
            ("../current/bin/moon", "bin/moon"),
            ("current/openclaw-plugin", "openclaw-plugin"),
        ] {
            std::os::unix::fs::symlink(target, home.join(link))?;
        }
        let (gateway, config) = host(&root, &home, rollback)?;
        let old = home.join("bin/moon");
        run_bounded(
            &old,
            &[
                "--home",
                home.to_str().unwrap(),
                "--json",
                "remember",
                "--scope",
                "fixture",
                "--content",
                "The retained audit stamp is indigo.",
            ],
            64 * 1024,
        )?;
        let db = home.join("state/moon.sqlite");
        // First boot applies OpenClaw's own profile migrations. Start the update
        // from that installed, verified 2.9.5 configuration.
        gateway.start()?;
        gateway.wait_ready(Duration::from_secs(50))?;
        let snapshot = inspect_openclaw_config_at(Some(&config))?;
        gateway.validate(PRIOR, &snapshot)?;
        assert_eq!(snapshot.context_engine_slot.as_deref(), Some("legacy"));
        assert_eq!(snapshot.memory_slot.as_deref(), Some("memory-core"));
        let profile = fs::read(&config)?;
        let skill = root.join("openclaw/skills/moon/SKILL.md");
        let context = bridge_context(&home, 384, snapshot, skill, &prior, &next)?;
        let before = prior_health(&context, &db)?;
        assert_eq!(before.active_memories, 1);
        let plan = execute(&context, &next, &archive, &gateway, false)?;
        assert_eq!(plan["plan"]["database_schema_before"], PRIOR_SCHEMA);
        assert!(!home.join("update").exists());
        let result = execute(&context, &next, &archive, &gateway, true);
        let expected = if rollback {
            let err = result.expect_err("rollback injection");
            assert_eq!(error_code(&err), Some("rollback_completed"), "{err:#}");
            assert_eq!(fs::canonicalize(home.join("current"))?, installed);
            assert_eq!(prior_health(&context, &db)?.active_memories, 1);
            PRIOR_SCHEMA
        } else {
            let result = result?;
            assert_eq!(result["schema_after"], new_asset.bundle.database_schema_max);
            assert_eq!(result["verified_key_ids"], json!(["ephemeral-rehearsal"]));
            verify_release_files(&fs::canonicalize(home.join("current"))?, new_asset)?;
            assert_eq!(
                crate::Store::open_existing(&db, 384)?
                    .health()?
                    .active_memories,
                1
            );
            new_asset.bundle.database_schema_max
        };
        let journal = incomplete_journals(&home)?;
        assert!(journal.is_empty());
        let schema: i64 =
            learning_connection(&db)?.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(schema, expected);
        assert!(
            fs::read(&config)? == profile,
            "the installed profile bytes changed"
        );
        gateway.verify_slots(&context.openclaw)?;
        eprintln!(
            "bridge rollback={rollback}: schema={schema}, original record present, profile bytes identical, legacy + memory-core, active release verified"
        );
    }
    Ok(())
}
