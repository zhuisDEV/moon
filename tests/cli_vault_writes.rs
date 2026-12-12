use assert_cmd::Command;
use moon::{EvidenceInput, Store, memory::IntakeMode};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Barrier},
};

const A: &str = "discord:10000000000000001";
const B: &str = "discord:10000000000000002";

fn db(home: &Path) -> std::path::PathBuf {
    home.join("state/moon.sqlite")
}

fn cli(home: &Path) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("moon"));
    cmd.arg("--home")
        .arg(home)
        .arg("--database")
        .arg(db(home))
        .args(["--dimensions", "8", "--json", "vault"]);
    cmd
}

fn admit(home: &Path, n: u64, actor: &str, owners: &[&str], message: &str) -> String {
    let mut store = Store::open(db(home), 8).unwrap();
    let key = format!("{n:064x}");
    let owners: Vec<String> = owners.iter().copied().map(String::from).collect();
    store
        .bind_turn_owners(&key, &owners, actor, &owners)
        .unwrap();
    let session = format!("synthetic-turn-{n}");
    let scope = store.admitted_memory_scope(&key, &session).unwrap();
    store
        .record_turn_intake(
            EvidenceInput {
                session_id: session,
                scope,
                title: None,
                content: format!("User:\n{message}"),
                completed_at_ms: n as i64,
                metadata_json: "{}".into(),
            },
            Some(&key),
            IntakeMode::ExplicitWrite,
        )
        .unwrap();
    key
}

fn write(
    home: &Path,
    key: &str,
    text: &str,
    revision: Option<&str>,
) -> std::result::Result<Value, ()> {
    let result = cli(home).arg("write")
        .write_stdin(json!({"admission_key":key,"text":text,"evidence_quote":text,"expected_revision":revision}).to_string())
        .output().unwrap();
    if result.status.success() {
        Ok(serde_json::from_slice(&result.stdout).unwrap())
    } else {
        Err(())
    }
}

fn audit(home: &Path, reference: &str) -> Value {
    serde_json::from_slice(
        &cli(home)
            .args(["history", "--reference", reference])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap()
}

fn race<T: Send>(f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let ready = Arc::new(Barrier::new(2));
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..2)
            .map(|i| {
                let ready = ready.clone();
                let f = &f;
                s.spawn(move || {
                    ready.wait();
                    f(i)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

#[test]
fn concurrent_save_replays_and_optimistic_corrections_preserve_old_citations() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let initial = "Use the copper bookmark.";
    let original = admit(home, 1, A, &[A], &format!("Remember: {initial}"));
    let saved = race(|_| write(home, &original, initial, None).unwrap());
    assert_eq!(saved[0], saved[1]);
    let record = saved[0]["record"]["reference"].as_str().unwrap();
    let rev = saved[0]["record"]["revision"].as_str().unwrap();
    assert_eq!(saved[0]["citation"]["quote"], initial);
    assert!(record.starts_with("moon:memory:") && rev.starts_with("moon:rev:"));
    assert!(write(home, &original, "invented wording", None).is_err());
    let options = ["Use the silver bookmark.", "Use the golden bookmark."];
    let keys: Vec<_> = options
        .iter()
        .enumerate()
        .map(|(i, text)| {
            admit(
                home,
                i as u64 + 2,
                A,
                &[A],
                &format!("Correct {rev}: {text}"),
            )
        })
        .collect();
    let corrected = race(|i| write(home, &keys[i], options[i], Some(rev)));
    let winners: Vec<_> = corrected
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.as_ref().ok().map(|v| (i, v)))
        .collect();
    assert_eq!(winners.len(), 1);
    let (i, winner) = winners[0];
    assert_eq!(winner["record"]["reference"], record);
    assert_ne!(winner["record"]["revision"], rev);
    assert_eq!(
        &write(home, &keys[i], options[i], Some(rev)).unwrap(),
        winner
    );
    assert_eq!(write(home, &original, initial, None).unwrap(), saved[0]);
    let history = audit(home, record);
    let rows = history["writes"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["current"], false);
    assert_eq!(rows[0]["citation"]["sender"], A);
    assert_eq!(rows[0]["citation"]["owners"], json!([A]));
    assert_eq!(rows[0]["text"], initial);
    assert_eq!(rows[1]["current"], true);
    assert_eq!(rows[1]["text"], options[i]);
    assert_eq!(rows[1]["citation"]["quote"], options[i]);
    let c = Connection::open(db(home)).unwrap();
    for (table, expected) in [
        ("vault_write_receipts", 2),
        ("memory_citations", 2),
        ("memory_heads", 1),
        ("memory_items", 2),
    ] {
        assert_eq!(
            c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            expected
        );
    }
    assert!(
        Store::open_existing(db(home), 8)
            .unwrap()
            .vault_search("bookmark")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn private_corrections_require_the_same_speaker_and_original_owners() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let key = admit(home, 1, A, &[A, B], "Remember: 茶");
    let receipt = write(home, &key, "茶", None).unwrap();
    let rev = receipt["record"]["revision"].as_str().unwrap();
    assert_eq!(receipt["record"]["text"], "茶");
    assert_eq!(receipt["citation"]["quote"], "Remember: 茶");
    let overwrite = format!("Correct {rev}: coffee beans");
    for (n, sender, owners) in [(2, B, vec![A, B]), (3, A, vec![A])] {
        let k = admit(home, n, sender, &owners, &overwrite);
        assert!(write(home, &k, "coffee beans", Some(rev)).is_err());
    }
    let redacted = "password=example-credential-ABC123";
    assert!(write(home, &key, redacted, None).is_err());
    let paraphrase = "I'd like coffee.";
    let k = admit(home, 4, A, &[A, B], &format!("Remember: {paraphrase}"));
    assert!(write(home, &k, "User said they prefer coffee.", None).is_err());
    assert_eq!(
        audit(home, receipt["record"]["reference"].as_str().unwrap())["writes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn schema_23_preserves_saved_receipts_and_rolls_back_all_review_tables_together() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let message = "Store the titanium calibration fixture.";
    let key = admit(home, 1, A, &[A], &format!("Remember: {message}"));
    let receipt = write(home, &key, message, None).unwrap();
    let conn = Connection::open(db(home)).unwrap();
    conn.execute_batch(concat!(
        include_str!("fixtures/pre_graph_schema.sql"),
        include_str!("fixtures/pre_weekly_schema.sql"),
        include_str!("fixtures/pre_relationship_schema.sql")
    ))
    .unwrap();
    conn.execute_batch(
        "CREATE TRIGGER refuse_review_schema BEFORE INSERT ON schema_migrations
        WHEN NEW.version=23 BEGIN SELECT RAISE(ABORT,'fixture'); END",
    )
    .unwrap();
    assert!(Store::open(db(home), 8).is_err());
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        22
    );
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name IN
        ('vault_relationships','relationship_jobs','knowledge_review_jobs')",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    conn.execute_batch("DROP TRIGGER refuse_review_schema")
        .unwrap();
    drop(conn);
    let store = Store::open(db(home), 8).unwrap();
    assert_eq!(
        store.learning_status().unwrap()["relationship_jobs"]["awaiting_l1"],
        0
    );
    let retried = write(home, &key, message, None).unwrap();
    assert_eq!(retried["record"], receipt["record"]);
    let history = audit(home, receipt["record"]["reference"].as_str().unwrap());
    assert_eq!(history["writes"].as_array().unwrap().len(), 1);
}

#[test]
fn migration_from_21_preserves_public_references_and_rolls_back_on_failure() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let mut store = Store::open(db(home), 8).unwrap();
    store
        .publish_memory(A, "fact", "Preserve the vermilion record.", None)
        .unwrap();
    let old = store.vault_search("vermilion").unwrap().remove(0).reference;
    drop(store);
    let c = Connection::open(db(home)).unwrap();
    c.execute_batch(concat!(
        include_str!("fixtures/pre_graph_schema.sql"),
        include_str!("fixtures/pre_weekly_schema.sql"),
        include_str!("fixtures/pre_relationship_schema.sql")
    ))
    .unwrap();
    c.execute_batch(
        "DROP TABLE vault_write_receipts; DROP TABLE vault_write_revisions;
        DROP TABLE l1_intake_jobs; DROP TABLE vault_explicit_intake;
        DELETE FROM schema_migrations WHERE version=22; PRAGMA user_version=21;
        CREATE TRIGGER deny_upgrade BEFORE INSERT ON schema_migrations WHEN NEW.version=22
            BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;",
    )
    .unwrap();
    assert!(Store::open(db(home), 8).is_err());
    assert_eq!(
        c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        21
    );
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='vault_write_receipts'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    c.execute_batch("DROP TRIGGER deny_upgrade").unwrap();
    drop(c);
    let store = Store::open(db(home), 8).unwrap();
    assert_eq!(
        store.vault_read(&old).unwrap().unwrap().text,
        "Preserve the vermilion record."
    );
}

#[test]
fn failure_before_receipt_rolls_back_memory_and_citations_then_retry_converges() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let text = "Remember";
    let key = admit(home, 1, A, &[A], "Remember: Remember");
    let c = Connection::open(db(home)).unwrap();
    c.execute_batch(
        "CREATE TRIGGER fail_write BEFORE INSERT ON vault_write_receipts
                     BEGIN SELECT RAISE(ABORT,'synthetic receipt failure'); END;",
    )
    .unwrap();
    assert!(write(home, &key, text, None).is_err());
    for table in [
        "memory_items",
        "memory_heads",
        "memory_citations",
        "vault_write_revisions",
        "vault_write_receipts",
    ] {
        assert_eq!(
            c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "{table}"
        );
    }
    c.execute_batch("DROP TRIGGER fail_write").unwrap();
    let receipt = write(home, &key, text, None).unwrap();
    assert_eq!(write(home, &key, text, None).unwrap(), receipt);
    assert_eq!(receipt["citation"]["quote"], "Remember: Remember");
    let other = admit(home, 2, A, &[A], "Remember: Remember");
    let confirmed = write(home, &other, text, None).unwrap();
    assert_eq!(confirmed["record"], receipt["record"]);
    assert_ne!(
        confirmed["citation"]["reference"],
        receipt["citation"]["reference"]
    );
    let revision = receipt["record"]["revision"].as_str().unwrap();
    let unchanged = admit(home, 3, A, &[A], &format!("Correct {revision}: {text}"));
    let again = write(home, &unchanged, text, Some(revision)).unwrap();
    assert_eq!(again["record"], receipt["record"]);
    assert_eq!(
        c.query_row("SELECT count(*) FROM memory_items", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );

    // An ordinary accepted turn cannot become an explicit action later.
    let regular = format!("{:064x}", 4);
    let mut store = Store::open(db(home), 8).unwrap();
    let owner = vec![A.to_string()];
    store.bind_turn_owners(&regular, &owner, A, &owner).unwrap();
    let session = "previously-observed-turn";
    let scope = store.admitted_memory_scope(&regular, session).unwrap();
    store
        .record_turn_evidence(
            EvidenceInput {
                session_id: session.into(),
                scope,
                title: None,
                content: "User:\nRemember: Remember".into(),
                completed_at_ms: 4,
                metadata_json: "{}".into(),
            },
            Some(&regular),
        )
        .unwrap();
    assert!(write(home, &regular, text, None).is_err());
}

#[test]
fn automatic_learning_cannot_confirm_merge_or_replace_a_managed_head() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let original = "Use the copper bookmark.";
    let first = admit(home, 1, A, &[A], &format!("Remember: {original}"));
    let saved = write(home, &first, original, None).unwrap();
    let regular = format!("{:064x}", 2);
    let mut store = Store::open(db(home), 8).unwrap();
    let owners = vec![A.to_string()];
    store
        .bind_turn_owners(&regular, &owners, A, &owners)
        .unwrap();
    let session = "ordinary-discussion";
    let scope = store.admitted_memory_scope(&regular, session).unwrap();
    let later = "Use the green bookmark.";
    store
        .record_turn_evidence(
            EvidenceInput {
                session_id: session.into(),
                scope: scope.clone(),
                title: None,
                content: format!("User:\n{later}"),
                completed_at_ms: 2,
                metadata_json: "{}".into(),
            },
            Some(&regular),
        )
        .unwrap();
    let conn = Connection::open(db(home)).unwrap();
    let (id, key): (i64, String) = conn
        .query_row(
            "SELECT document_id,canonical_key FROM memory_heads WHERE scope=?1",
            [&scope],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    for (candidate, text, supersedes) in [
        (key.as_str(), original, None),
        ("guessed.other", original, None),
        (key.as_str(), later, Some(id)),
    ] {
        let failure = store
            .distill_memory(moon::DistillInput {
                canonical_key: candidate.into(),
                memory_kind: "fact".into(),
                scope: scope.clone(),
                title: None,
                content: text.into(),
                importance: 0.7,
                confidence: 0.8,
                pinned: false,
                evidence_session_id: session.into(),
                evidence_quote: later.into(),
                supersedes,
                valid_until_ms: None,
            })
            .unwrap_err();
        assert!(
            failure.to_string().contains("explicit vault records"),
            "{failure}"
        );
    }
    // Merge, supersession and confirmation target IDs all come from this L2 snapshot.
    assert_eq!(
        store.learning_related(&scope, "bookmark", 8, 8192).unwrap()["memories"],
        json!([])
    );
    assert_eq!(
        audit(home, saved["record"]["reference"].as_str().unwrap())["writes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM memory_citations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn a_correction_cannot_merge_two_independent_record_histories() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let first = "The first basket is blue.";
    let second = "The second basket is green.";
    let key1 = admit(home, 1, A, &[A], &format!("Remember: {first}"));
    let receipt1 = write(home, &key1, first, None).unwrap();
    let key2 = admit(home, 2, A, &[A], &format!("Remember: {second}"));
    let receipt2 = write(home, &key2, second, None).unwrap();
    let original_rev = receipt1["record"]["revision"].as_str().unwrap();
    let key3 = admit(
        home,
        3,
        A,
        &[A],
        &format!("Correct {original_rev}: {second}"),
    );
    assert!(write(home, &key3, second, Some(original_rev)).is_err());
    assert!(write(home, &key3, second, Some(original_rev)).is_err());
    assert_ne!(
        receipt1["record"]["reference"],
        receipt2["record"]["reference"]
    );
    for receipt in [&receipt1, &receipt2] {
        let history = audit(home, receipt["record"]["reference"].as_str().unwrap());
        let rows = history["writes"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["current"], true);
        assert_eq!(rows[0]["revision"], receipt["record"]["revision"]);
        assert_eq!(rows[0]["text"], receipt["record"]["text"]);
    }
}

#[test]
fn schema_24_migrates_existing_links_and_originals_atomically() {
    use moon::relationships::review;
    let temp = tempfile::tempdir().unwrap();
    let path = db(temp.path());
    let mut store = Store::open(&path, 8).unwrap();
    for wording in [
        "The vermilion library opens at nine.",
        "The vermilion library opens before noon.",
    ] {
        store.publish_memory(A, "fact", wording, None).unwrap();
    }
    let pair = review::prepare(&mut store, "l1", 4, None, 60000, None, false).unwrap();
    let left = &pair["left"]["originals"][0];
    let right = &pair["right"]["originals"][0];
    let input = json!({"decision":"link","reason":"evidence_supports","kind":"supports","direction":"left_to_right",
        "basis":"explicit","left_reference":left["reference"],"left_quote":left["quote"],
        "right_reference":right["reference"],"right_quote":right["quote"]});
    let reference = pair["left"]["reference"].as_str().unwrap();
    assert_eq!(
        review::propose(
            &mut store,
            pair["job_id"].as_i64().unwrap(),
            pair["lease_token"].as_str().unwrap(),
            input
        )
        .unwrap()["status"],
        "linked"
    );
    let links = serde_json::to_value(store.vault_public_relations(reference).unwrap()).unwrap();
    let before = serde_json::to_value(store.vault_search("vermilion").unwrap()).unwrap();
    drop(store);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(concat!(
        include_str!("fixtures/pre_graph_schema.sql"),
        include_str!("fixtures/pre_weekly_schema.sql")
    ))
    .unwrap();
    conn.execute_batch(
        "CREATE TRIGGER deny24 BEFORE INSERT ON schema_migrations WHEN NEW.version=24
        BEGIN SELECT RAISE(ABORT,'schema rollback fixture'); END",
    )
    .unwrap();
    assert!(Store::open(&path, 8).is_err());
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        23
    );
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name GLOB 'weekly_*'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM relationship_receipts", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    conn.execute_batch("DROP TRIGGER deny24").unwrap();
    drop(conn);
    let mut store = Store::open(&path, 8).unwrap();
    assert_eq!(
        serde_json::to_value(store.vault_search("vermilion").unwrap()).unwrap(),
        before
    );
    assert_eq!(
        serde_json::to_value(store.vault_public_relations(reference).unwrap()).unwrap(),
        links
    );
    let p = moon::weekly::prepare(
        &mut store,
        "2026-12-06",
        chrono::Utc::now().timestamp_millis(),
        8,
        1,
        2,
        60000,
    )
    .unwrap();
    let records = p["snapshot"]["records"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.iter().any(|record| record["originals"][0] == *left));
    assert!(
        records
            .iter()
            .any(|record| record["originals"][0] == *right)
    );
}

#[test]
fn schema_25_preserves_weekly_history_without_fabricating_older_receipts() {
    let temp = tempfile::tempdir().unwrap();
    let path = db(temp.path());
    let mut store = Store::open(&path, 8).unwrap();
    store
        .publish_memory(A, "fact", "The atlas lens is violet.", None)
        .unwrap();
    let scope = store.public_memory_scope().unwrap();
    let next = |s: &mut Store| {
        moon::weekly::prepare(
            s,
            "2026-11-29",
            chrono::Utc::now().timestamp_millis(),
            8,
            1,
            2,
            60000,
        )
        .unwrap()
    };
    let packet = next(&mut store);
    let job = packet["job_id"].as_i64().unwrap();
    moon::weekly::propose(&mut store,job,packet["lease_token"].as_str().unwrap(),json!({"reason":"clearer_navigation","changes":[
        {"op":"create","name":"Atlas lens","members":[packet["snapshot"]["records"][0]["doc_id"]]}]})).unwrap();
    let review = next(&mut store);
    moon::weekly::review(
        &mut store,
        job,
        review["lease_token"].as_str().unwrap(),
        json!({"decision":"accept","proposal_hash":review["proposal_hash"]}),
    )
    .unwrap();
    let old = store
        .vault_browse_categories_page("Atlas lens", None)
        .unwrap()
        .categories[0]
        .reference
        .clone();
    drop(store);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(concat!(
        include_str!("fixtures/pre_graph_schema.sql"),
        include_str!("fixtures/pre_audit_schema.sql")
    ))
    .unwrap();
    conn.execute_batch(
        "CREATE TRIGGER deny_audit_upgrade BEFORE INSERT ON schema_migrations WHEN NEW.version=25
        BEGIN SELECT RAISE(ABORT,'fixture'); END",
    )
    .unwrap();
    assert!(Store::open(&path, 8).is_err());
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        24
    );
    assert_eq!(conn.query_row("SELECT count(*) FROM pragma_table_info('weekly_category_revisions') WHERE name='review_batch_id'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    conn.execute_batch("DROP TRIGGER deny_audit_upgrade")
        .unwrap();
    let store = Store::open(&path, 8).unwrap();
    assert!(
        conn.query_row(
            "SELECT review_batch_id IS NULL FROM weekly_category_revisions",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    let bundle = temp.path().join("older.tar.gz");
    assert_eq!(
        store
            .vault_browse_categories_page("Atlas lens", None)
            .unwrap()
            .categories[0]
            .reference,
        old
    );
    moon::audit::export(&store, &scope, &bundle).unwrap();
    let manifest = moon::audit::verify(&bundle, Some(&scope), None).unwrap();
    assert_eq!(manifest["record_counts"]["category_revision"], 1);
    assert!(manifest["record_counts"]["weekly_review"].is_null());
}

fn private_search(home: &Path, reader: &str, query: &str) -> Value {
    let output = cli(home)
        .args(["private-search", "--reader", reader])
        .write_stdin(query)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    serde_json::from_slice::<Value>(&output).unwrap()["records"].clone()
}

fn private_read(home: &Path, reader: &str, reference: &str) -> Value {
    let output = cli(home)
        .args(["private-read", "--reader", reader, "--reference", reference])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    serde_json::from_slice::<Value>(&output).unwrap()["record"].clone()
}

#[test]
fn private_search_requires_whole_identifiers_even_with_shared_words() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let owner = "openclaw:reader-a";
    for (n, code) in ["RM-728", "RM_728", "RM-729"].iter().enumerate() {
        let text = format!("Pickup 凭{code}到门口。");
        let key = admit(
            home,
            n as u64 + 1,
            owner,
            &[owner],
            &format!("Remember: {text}"),
        );
        write(home, &key, &text, None).unwrap();
    }
    let hits = private_search(home, owner, "pickup rm-728");
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["excerpt"], "Pickup 凭RM-728到门口。");
    assert_eq!(private_search(home, owner, "pickup RM-721"), json!([]));
}

#[test]
fn private_lookup_opens_only_current_authorised_revisions_and_their_originals() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let owner = "openclaw:reader-a";
    let other = "openclaw:reader-b";
    let old = "The beacon marker is amber.";
    let new = "The beacon marker is copper.";
    let initial = admit(home, 1, owner, &[owner], &format!("Remember: {old}"));
    let saved = write(home, &initial, old, None).unwrap();
    let old_revision = saved["record"]["revision"].as_str().unwrap();
    let key = admit(
        home,
        2,
        owner,
        &[owner],
        &format!("Correct {old_revision}: {new}"),
    );
    let correction = write(home, &key, new, Some(old_revision)).unwrap();
    let revision = correction["record"]["revision"].as_str().unwrap();
    let stable = saved["record"]["reference"].as_str().unwrap();
    assert_eq!(
        private_search(home, owner, "What is the beacon marker?"),
        json!([{"reference":revision,"kind":"fact","excerpt":new}])
    );
    let record =
        json!({"reference":revision,"kind":"fact","text":new,"citation":correction["citation"]});
    assert_eq!(private_read(home, owner, revision), record);
    assert_eq!(private_read(home, owner, stable), record);
    assert_eq!(private_read(home, owner, old_revision), Value::Null);
    assert_eq!(private_search(home, other, "beacon"), json!([]));
    assert_eq!(private_read(home, other, revision), Value::Null);
    assert_eq!(private_read(home, other, stable), Value::Null);
    // Deactivating the supporting original takes effect on the next read,
    // including previously issued references. No scheduler pass is needed.
    Connection::open(db(home)).unwrap().execute(
        "UPDATE documents SET active=0 WHERE id=(SELECT document_id FROM evidence_sessions WHERE session_id='synthetic-turn-2')", []).unwrap();
    assert_eq!(private_search(home, owner, "beacon"), json!([]));
    assert_eq!(private_read(home, owner, revision), Value::Null);
}

#[test]
fn private_lookup_can_cite_a_learned_decision_without_a_write_receipt() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let owner = "openclaw:reader-a";
    let key = format!("{:064x}", 3);
    let owners = vec![owner.to_owned()];
    let session = "pre-vault-intake-session";
    let mut store = Store::open(db(home), 8).unwrap();
    store
        .bind_turn_owners(&key, &owners, owner, &owners)
        .unwrap();
    let scope = store.admitted_memory_scope(&key, session).unwrap();
    let original = "我们约定蓝色标签用来标记库存。";
    store
        .record_turn_evidence(
            EvidenceInput {
                session_id: session.into(),
                scope: scope.clone(),
                title: None,
                content: format!("User:\n{original}"),
                completed_at_ms: 3,
                metadata_json: "{}".into(),
            },
            Some(&key),
        )
        .unwrap();
    store
        .distill_memory(moon::DistillInput {
            canonical_key: "stock.labels".into(),
            memory_kind: "decision".into(),
            scope: scope.clone(),
            title: None,
            content: original.into(),
            importance: 0.8,
            confidence: 1.0,
            pinned: false,
            evidence_session_id: session.into(),
            evidence_quote: original.into(),
            supersedes: None,
            valid_until_ms: None,
        })
        .unwrap();
    let hits = private_search(home, owner, "蓝色标签");
    assert_eq!(hits.as_array().unwrap().len(), 1);
    let reference = hits[0]["reference"].as_str().unwrap();
    assert!(reference.starts_with("moon:private:"));
    let record = private_read(home, owner, reference);
    assert_eq!(record["citation"]["quote"], original);
    assert_eq!(record["kind"], "decision");
    assert_eq!(record["reference"], reference);
    assert_eq!(
        private_read(home, "openclaw:another-reader", reference),
        Value::Null
    );

    let bundle = home.join("audit.tar.gz");
    moon::audit::export(&store, &scope, &bundle).unwrap();
    let archive = std::fs::File::open(bundle).unwrap();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let data = archive
        .entries()
        .unwrap()
        .map(Result::unwrap)
        .find(|e| e.path().unwrap().as_ref() == Path::new("memories.jsonl"))
        .unwrap();
    let rows: Vec<Value> = serde_json::Deserializer::from_reader(data)
        .into_iter()
        .collect::<serde_json::Result<_>>()
        .unwrap();
    let edition = rows
        .iter()
        .find(|r| r["private_reference"] == reference)
        .unwrap();
    let support = rows
        .iter()
        .find(|r| r["private_reference"] == record["citation"]["reference"])
        .unwrap();
    assert_eq!(edition["citations"][0], support["id"]);
    let source = rows
        .iter()
        .find(|r| r["id"] == support["original"])
        .unwrap();
    assert_eq!(source["text"], original);
}

#[test]
fn private_lookup_requires_the_current_master_binding_for_a_discord_principal() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let wording = "The calibration colour is green.";
    let key = admit(home, 1, A, &[A], &format!("Remember: {wording}"));
    let saved = write(home, &key, wording, None).unwrap();
    let reference = saved["record"]["revision"].as_str().unwrap();
    let args = ["private-read", "--reader", A, "--reference", reference];
    cli(home).args(args).assert().failure();
    let profile = "01234567-89ab-4cde-8123-456789abcdef";
    std::fs::write(
        home.join("moon.toml"),
        format!("[master]\nprofile_id='{profile}'\nmemory_principal='{A}'\n"),
    )
    .unwrap();
    cli(home).args(args).assert().failure();
    let bound = [
        "--master-profile-id",
        profile,
        "--master-memory-principal",
        A,
    ];
    cli(home).args(args).args(bound).assert().success();
    std::fs::write(
        home.join("moon.toml"),
        format!("[master]\nprofile_id='{profile}'\nmemory_principal='{B}'\n"),
    )
    .unwrap();
    cli(home).args(args).args(bound).assert().failure();
}
