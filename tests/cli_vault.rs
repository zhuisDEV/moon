use assert_cmd::Command;
use moon::{IngestDocument, MemoryInput, Store, chunking::sha256_hex};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

const ACTOR: &str = "discord:100000000000000011";

fn moon(home: &Path) -> Command {
    let mut command = Command::new(assert_cmd::cargo::cargo_bin!("moon"));
    command
        .arg("--home")
        .arg(home)
        .arg("--database")
        .arg(home.join("state/moon.sqlite"))
        .args(["--dimensions", "8", "--json", "vault"]);
    command
}

fn output(command: &mut Command) -> Value {
    serde_json::from_slice(&command.assert().success().get_output().stdout).unwrap()
}

fn search(home: &Path, query: &str) -> Value {
    output(moon(home).arg("search").write_stdin(query.to_owned()))
}

fn read(home: &Path, reference: &str) -> Value {
    output(moon(home).args(["read", "--reference", reference]))
}

#[test]
fn only_published_records_are_ranked_and_exact_reads_recheck_visibility() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let path = home.join("state/moon.sqlite");
    let mut store = Store::open(&path, 8).unwrap();
    let scope = store.public_memory_scope().unwrap();
    let private = store.register_private_audience(&[ACTOR.into()]).unwrap();
    // These higher-ranked ad hoc rows even include words in their titles.
    // Merely choosing the public namespace cannot make one a publication.
    let mut ids = Vec::new();
    for i in 0..110 {
        let id = store
            .remember(MemoryInput {
                memory_kind: "fact".into(),
                scope: if i % 2 == 0 {
                    scope.clone()
                } else {
                    private.clone()
                },
                title: Some("garnet beacon".into()),
                content: format!("garnet beacon unpublished {i}"),
                importance: 1.0,
                confidence: 1.0,
                pinned: true,
            })
            .unwrap()
            .document_id;
        ids.push(id);
    }
    let source_nonce = "0123456789abcdef".repeat(2);
    let source = store
        .ingest(IngestDocument {
            source_uri: format!("memory://publication/{source_nonce}"),
            source_kind: "note".into(),
            scope: scope.clone(),
            title: None,
            content: "garnet beacon unpublished source".into(),
            modified_at_ms: 1,
            metadata_json: "{}".into(),
        })
        .unwrap()
        .document_id;
    let wording = format!("{} garnet beacon calibration。🌘", "月光 ".repeat(250));
    let id = store
        .publish_memory(ACTOR, "skill", &wording, None)
        .unwrap()["document_id"]
        .as_i64()
        .unwrap();
    let connection = Connection::open(&path).unwrap();
    let version = || {
        connection
            .query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    let hits = search(home, "garnet beacon");
    let records = hits["records"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    let reference = record["reference"].as_str().unwrap();
    let (_, nonce_and_digest) = reference.split_once("moon:pub:").unwrap();
    let (nonce, revision) = nonce_and_digest.split_once(':').unwrap();
    assert_eq!(nonce.len(), 32);
    assert_eq!(revision.len(), 64);
    assert!(
        nonce
            .bytes()
            .chain(revision.bytes())
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    let excerpt = record["excerpt"].as_str().unwrap();
    assert!(wording.contains(excerpt) && excerpt.contains("garnet beacon"));
    assert!(excerpt.chars().count() <= 320);
    assert_eq!(
        record,
        &json!({"kind":"skill", "reference":reference, "excerpt":excerpt})
    );
    assert_eq!(
        read(home, reference),
        json!({"record":{"reference":reference,"text":wording,"kind":"skill"}})
    );
    assert_eq!(search(home, "unpublished"), json!({"records":[]}));
    let none = json!({"record":null});
    for id in [ids[0], ids[1], source] {
        // Even possession of the correct identity and content digest cannot
        // turn an unpublished or private record into an accessible one.
        let (uri, body): (String, String) = connection
            .query_row(
                "SELECT source_uri,body FROM documents WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let nonce = uri.rsplit_once('/').unwrap().1;
        let digest = sha256_hex(&serde_json::to_string(&(&uri, "fact", body)).unwrap());
        assert_eq!(read(home, &format!("moon:pub:{nonce}:{digest}")), none);
    }
    for invalid in [
        "no-record",
        "moon:pub:0:unknown",
        &format!("moon:pub:{id}:{revision}"),
        &format!("moon:pub:{nonce}:{}", "0".repeat(64)),
    ] {
        assert_eq!(read(home, invalid), none);
    }
    assert_eq!(version(), before, "search or read wrote to the vault");
    store.withdraw_publication(ACTOR, id).unwrap();
    assert_eq!(read(home, reference), none);
    assert_eq!(search(home, "garnet beacon"), json!({"records":[]}));
}

#[test]
fn private_term_frequencies_cannot_change_public_matches_or_their_order() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let mut store = Store::open(home.join("state/moon.sqlite"), 8).unwrap();
    for wording in [
        "zircon zircon zircon zircon apricot",
        "apricot apricot apricot apricot zircon",
    ] {
        store.publish_memory(ACTOR, "fact", wording, None).unwrap();
    }
    let before = search(home, "apricot zircon");
    let typo = search(home, "aprcot");
    assert_eq!(before["records"].as_array().unwrap().len(), 2);
    assert_eq!(typo["records"].as_array().unwrap().len(), 2);
    let scope = store.register_private_audience(&[ACTOR.into()]).unwrap();
    for i in 0..16 {
        store
            .remember(MemoryInput {
                memory_kind: "fact".into(),
                scope: scope.clone(),
                title: None,
                content: format!("zircon synthetic {i}"),
                importance: 1.0,
                confidence: 1.0,
                pinned: false,
            })
            .unwrap();
    }
    assert_eq!(search(home, "apricot zircon"), before);
    assert_eq!(search(home, "aprcot"), typo);
}

#[test]
fn references_follow_exact_wording_and_vault_identity() {
    let original = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let wording = "The calendar has a lavender margin.";
    let mut ids = Vec::new();
    for dir in [&original, &other] {
        let mut store = Store::open(dir.path().join("state/moon.sqlite"), 8).unwrap();
        ids.push(
            store.publish_memory(ACTOR, "fact", wording, None).unwrap()["document_id"]
                .as_i64()
                .unwrap(),
        );
    }
    assert_eq!(ids[0], ids[1]);
    let hit = search(original.path(), "lavender margin");
    let reference = hit["records"][0]["reference"].as_str().unwrap();
    assert_eq!(read(other.path(), reference), json!({"record":null}));
    let connection = Connection::open(original.path().join("state/moon.sqlite")).unwrap();
    connection
        .execute(
            "UPDATE memory_items SET valid_until_ms=1 WHERE document_id=?1",
            [ids[0]],
        )
        .unwrap();
    assert_eq!(read(original.path(), reference), json!({"record":null}));
    assert_eq!(
        search(original.path(), "lavender margin"),
        json!({"records":[]})
    );
    connection
        .execute(
            "UPDATE memory_items SET valid_until_ms=NULL,valid_from_ms=?2 WHERE document_id=?1",
            [ids[0], i64::MAX],
        )
        .unwrap();
    assert_eq!(read(original.path(), reference), json!({"record":null}));
    // Simulate restored data with a different body under the same row ID.
    connection
        .execute(
            "UPDATE memory_items SET valid_from_ms=0 WHERE document_id=?1",
            [ids[0]],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE documents SET body='Changed wording.' WHERE id=?1",
            [ids[0]],
        )
        .unwrap();
    assert_eq!(read(original.path(), reference), json!({"record":null}));
}

#[test]
fn searches_are_bounded_and_read_commands_never_bootstrap_or_migrate() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("missing-home");
    for args in [vec!["search"], vec!["read", "--reference", "unavailable"]] {
        moon(&home)
            .args(args)
            .write_stdin("telescope")
            .assert()
            .failure();
    }
    assert!(!home.exists());
    let path = home.join("state/moon.sqlite");
    let mut store = Store::open(&path, 8).unwrap();
    for i in 0..9 {
        store
            .publish_memory(
                ACTOR,
                "fact",
                &format!("{} {i}", "Telescope ruler. ".repeat(150)),
                None,
            )
            .unwrap();
    }
    let hits = search(&home, "telescope");
    let records = hits["records"].as_array().unwrap();
    assert_eq!(records.len(), 5);
    let unique: BTreeSet<_> = records
        .iter()
        .map(|r| r["reference"].as_str().unwrap())
        .collect();
    assert_eq!(unique.len(), records.len());
    for query in [String::new(), "?".into(), "月".repeat(513)] {
        moon(&home)
            .arg("search")
            .write_stdin(query)
            .assert()
            .failure();
    }
    drop(store);
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 20).unwrap();
    moon(&home)
        .arg("search")
        .write_stdin("telescope")
        .assert()
        .failure();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        20
    );
}
