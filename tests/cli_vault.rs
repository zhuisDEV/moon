use assert_cmd::Command;
use moon::{IngestDocument, MemoryInput, Store, chunking::sha256_hex};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

const ACTOR: &str = "discord:100000000000000011";

fn moon(home: &Path) -> Command {
    cli(home, "vault")
}

fn cli(home: &Path, group: &str) -> Command {
    let mut command = Command::new(assert_cmd::cargo::cargo_bin!("moon"));
    command
        .arg("--home")
        .arg(home)
        .arg("--database")
        .arg(home.join("state/moon.sqlite"))
        .args(["--dimensions", "8", "--json", group]);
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
fn automatic_link_review_rejects_a_misleading_explicit_pair_across_replays() {
    check_required_review(false);
    check_required_review(true);
}

fn check_required_review(reload_during_attempt: bool) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let config = output(cli(home, "config").args(["init", "--automatic"]));
    assert_eq!(config["learning"]["l1"]["require_link_review"], true);
    for wording in [
        "A crane lifts cargo at the quay.",
        "A crane nests in the marsh.",
    ] {
        output(
            cli(home, "privacy")
                .args(["publish", "--actor", ACTOR, "--kind", "fact"])
                .write_stdin(wording),
        );
    }
    let pair = output(cli(home, "learning").args(["link-prepare", "--stage", "l1"]));
    assert_eq!(pair["phase"], "propose");
    if reload_during_attempt {
        // A worker that chose a reviewed proposal must retain that policy
        // when the on-disk default changes between lease and submission.
        std::fs::write(
            home.join("moon.toml"),
            "[learning.l1]\nrequire_link_review = false\n",
        )
        .unwrap();
    }
    let left = &pair["left"]["originals"][0];
    let right = &pair["right"]["originals"][0];
    // Both quotations are genuine, but "crane" names different things.
    let proposal = json!({
        "decision":"link", "reason":"evidence_supports", "kind":"related",
        "basis":"explicit", "direction":"left_to_right",
        "left_reference":left["reference"], "left_quote":left["quote"],
        "right_reference":right["reference"], "right_quote":right["quote"]
    });
    let submit = |command: &str, lease: &Value, input: &Value| {
        output(
            cli(home, "learning")
                .args([
                    command,
                    "--job-id",
                    &lease["job_id"].to_string(),
                    "--lease-token",
                    lease["lease_token"].as_str().unwrap(),
                ])
                .args(
                    (reload_during_attempt && command == "link-propose")
                        .then_some("--require-review"),
                )
                .write_stdin(input.to_string()),
        )
    };
    let no_links = || {
        let db = Connection::open(home.join("state/moon.sqlite")).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM vault_relationships", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        for original in [left, right] {
            let reference = original["reference"].as_str().unwrap();
            assert_eq!(read(home, reference)["record"]["text"], original["quote"]);
            assert_eq!(
                output(moon(home).args(["links", "--reference", reference])),
                json!({"links":[]})
            );
        }
    };
    assert_eq!(submit("link-propose", &pair, &proposal)["status"], "queued");
    no_links();

    let review = output(cli(home, "learning").args([
        "link-prepare",
        "--stage",
        "l2",
        "--occurrence",
        "2026-12-01",
    ]));
    assert_eq!(review["phase"], "review");
    assert_eq!(review["job_id"], pair["job_id"]);
    assert_ne!(review["lease_token"], pair["lease_token"]);
    assert_eq!(review["proposal"], proposal);
    let reject = json!({"decision":"reject", "reason":"spurious_similarity",
        "proposal_hash":review["proposal_hash"]});
    assert_eq!(
        submit("link-review", &review, &reject)["status"],
        "dismissed"
    );
    assert_eq!(
        submit("link-propose", &pair, &proposal)["status"],
        "replayed"
    );
    assert_eq!(
        submit("link-review", &review, &reject)["status"],
        "replayed"
    );
    assert_eq!(
        output(cli(home, "learning").args(["link-prepare", "--stage", "l1"]))["status"],
        "idle"
    );
    no_links();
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
    let typo = search(home, "garnett beacn");
    assert_eq!(typo["records"].as_array().unwrap().len(), 1);
    assert_eq!(typo["records"][0]["reference"], reference);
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
    assert_eq!(search(home, "garnett beacn"), json!({"records":[]}));
}

#[test]
fn unsegmented_han_phrases_match_only_current_reader_visible_wording() {
    use moon::recall::{RecallQuery, RecallRequest};
    use moon::{ContextRequest, SearchMode};

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let path = home.join("state/moon.sqlite");
    let mut s = Store::open(&path, 8).unwrap();
    let wording = "北台紫镜每年校准";
    let id = s.publish_memory(ACTOR, "fact", wording, None).unwrap()["document_id"]
        .as_i64()
        .unwrap();
    s.publish_memory(ACTOR, "fact", "紫色的镜架需要更换", None)
        .unwrap();
    let scope = s.register_private_audience(&[ACTOR.into()]).unwrap();
    s.remember(MemoryInput {
        memory_kind: "fact".into(),
        scope,
        title: None,
        content: "紫镜的非公开记录".into(),
        importance: 1.0,
        confidence: 1.0,
        pinned: true,
    })
    .unwrap();
    let check = |s: &Store, text: &str, expected: &[i64]| {
        let hits = search(home, text);
        let records = hits["records"].as_array().unwrap();
        assert_eq!(records.len(), expected.len(), "{text}");
        if let Some(hit) = records.first() {
            assert_eq!(hit["excerpt"], wording);
        }
        let req = RecallRequest {
            queries: vec![RecallQuery {
                text: text.into(),
                temporal: false,
            }],
            audience: vec![],
            mode: SearchMode::Lexical,
            limit: 8,
            max_chars: 3_500,
            allow_originals: false,
            observe: false,
        };
        let packet = s.recall_candidates(&req, None).unwrap();
        assert!(packet.public_only);
        let actual: Vec<_> = packet
            .candidates
            .iter()
            .map(|c| c.claim.document_id)
            .collect();
        assert_eq!(actual, expected, "{text}");
    };
    check(&s, "紫镜", &[id]);
    check(&s, "紫镜的校准周期是多少？", &[id]);
    check(&s, "蓝镜的校准周期是多少？", &[]);
    check(&s, "台紫镜每年", &[id]);
    check(&s, "蓝镜", &[]);
    check(&s, "紫镜 unrelated", &[]);
    let context = |query: &str| {
        s.assemble_audience_context(
            &ContextRequest {
                query: query.into(),
                mode: SearchMode::Lexical,
                limit: 8,
                scope: None,
                max_chars: 3_500,
                evidence_per_memory: 0,
            },
            None,
            &[],
        )
        .unwrap()
        .memories
    };
    let memories = context("紫镜");
    assert_eq!(memories.len(), 1);
    assert_eq!(memories[0].document_id, id);
    let conn = Connection::open(&path).unwrap();
    let start = "UPDATE memory_items SET valid_from_ms=?1 WHERE document_id=?2";
    conn.execute(start, [i64::MAX, id]).unwrap();
    check(&s, "紫镜", &[]);
    assert!(context(wording).is_empty());
    conn.execute(start, [0, id]).unwrap();
    check(&s, "紫镜", &[id]);
    s.withdraw_publication(ACTOR, id).unwrap();
    check(&s, "紫镜", &[]);
}

#[test]
fn public_codes_are_literal_even_when_fts_collapses_separators() {
    let root = tempfile::tempdir().unwrap();
    let mut store = Store::open(root.path().join("state/moon.sqlite"), 8).unwrap();
    let target = "取件码RM-728在南门，pickup by noon.";
    for i in 0..7 {
        store
            .publish_memory(ACTOR, "fact", &format!("Pickup RM_728 at desk {i}."), None)
            .unwrap();
    }
    store.publish_memory(ACTOR, "fact", target, None).unwrap();
    for query in ["pickup rm-728", "RM-728", "核实RM-728的取件点"] {
        let results = store.vault_search(query).unwrap();
        assert_eq!(results.len(), 1, "{query}");
        assert_eq!(results[0].excerpt, target);
    }
    assert!(store.vault_search("pickup RM-729").unwrap().is_empty());
    assert!(store.vault_search("RM-728 RM_728").unwrap().is_empty());
    let plain = "Pickup RM-728 at reception.";
    store.publish_memory(ACTOR, "fact", plain, None).unwrap();
    for query in ["RM-728", "pickup RM-728"] {
        let hits = store.vault_search(query).unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.excerpt == target));
        assert!(hits.iter().any(|h| h.excerpt == plain));
    }
}

#[test]
fn multi_term_han_search_prefers_complete_matches_and_keeps_literal_fallback() {
    let root = tempfile::tempdir().unwrap();
    let mut s = Store::open(root.path().join("state/moon.sqlite"), 8).unwrap();
    let full = "北站：紫镜 标定 仅限白天。";
    let part = "库房的紫镜放在左侧。";
    for text in [part, full, "北站的标定指南"] {
        s.publish_memory(ACTOR, "fact", text, None).unwrap();
    }
    let hits = s.vault_search("紫镜 标定").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].excerpt, full);
    let hits = s.vault_search("紫镜").unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().any(|h| h.excerpt == part));
    assert_eq!(s.vault_search("紫镜 左侧").unwrap()[0].excerpt, part);
}

#[test]
fn vault_search_ranks_distinct_subjects_in_a_natural_question() {
    let root = tempfile::tempdir().unwrap();
    let mut store = Store::open(root.path().join("state/moon.sqlite"), 8).unwrap();
    let target = "Lighthouse calibration marker: cobalt.";
    store.publish_memory(ACTOR, "fact", target, None).unwrap();
    for i in 0..6 {
        store
            .publish_memory(
                ACTOR,
                "fact",
                &format!("The sensor is on the roof of the shed by the pond. Building {i}."),
                None,
            )
            .unwrap();
    }
    let question = "What is the lighthouse calibration marker?";
    let hits = store.vault_search(question).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].excerpt, target);

    // Distinct subjects take precedence even when relevant words themselves repeat.
    for i in 0..6 {
        store
            .publish_memory(
                ACTOR,
                "fact",
                &format!("Lighthouse lighthouse lighthouse lighthouse watch number {i}."),
                None,
            )
            .unwrap();
    }
    assert_eq!(store.vault_search(question).unwrap()[0].excerpt, target);
    assert_eq!(
        store
            .vault_search("archived lighthouse calibration marker")
            .unwrap()[0]
            .excerpt,
        target
    );
}

#[test]
fn vault_search_opens_an_unsegmented_chinese_phrase_in_context() {
    let root = tempfile::tempdir().unwrap();
    let mut store = Store::open(root.path().join("state/moon.sqlite"), 8).unwrap();
    let target = format!("{}我们约定蓝色标签用来标记库存。", "背景说明。".repeat(100));
    let id = store.publish_memory(ACTOR, "fact", &target, None).unwrap()["document_id"]
        .as_i64()
        .unwrap();
    for query in ["蓝色标签", "What is the 蓝色标签?"] {
        let hits = store.vault_search(query).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].excerpt.contains("蓝色标签"));
        assert_eq!(
            store.vault_read(&hits[0].reference).unwrap().unwrap().text,
            target
        );
    }
    store.withdraw_publication(ACTOR, id).unwrap();
    assert!(store.vault_search("蓝色标签").unwrap().is_empty());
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
    // Equal fuzzy scores retain the public URI as their tie-breaker.
    let records = typo["records"].as_array().unwrap();
    assert!(records[0]["reference"].as_str().unwrap() < records[1]["reference"].as_str().unwrap());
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
