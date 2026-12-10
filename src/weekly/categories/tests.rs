use super::*;
use crate::source_learning::SourcePrepareRequest;

const ACTOR: &str = "discord:100000000000000011";
fn browse(s: &Store, q: &str) -> Vec<PublicCategory> {
    s.vault_browse_categories_page(q, None).unwrap().categories
}
fn published(s: &mut Store, text: &str) -> i64 {
    s.publish_memory(ACTOR, "fact", text, None).unwrap()["document_id"]
        .as_i64()
        .unwrap()
}
fn run(s: &Store, ids: &[i64], op: &Value) -> Result<bool> {
    let tx = s.connection.unchecked_transaction()?;
    let records = ids
        .iter()
        .map(|id| endpoint(&tx, *id)?.context("fixture endpoint missing"))
        .collect::<Result<Vec<_>>>()?;
    let scope = &records[0].scope;
    let categories = snapshot(&tx, scope, &records, "2026-10-04")?;
    let changed = apply(
        &tx,
        scope,
        &records,
        &categories,
        &[],
        op,
        "clearer_navigation",
    )?;
    tx.commit()?;
    Ok(changed)
}
fn observed(s: &Store, name: &str) -> Value {
    let rows = browse(s, name);
    let result = rows.iter().find(|v| v.name == name).unwrap();
    let rev: i64 = s
        .connection
        .query_row(
            "SELECT revision FROM weekly_categories WHERE id=?1",
            [&result.reference],
            |r| r.get(0),
        )
        .unwrap();
    json!({"reference":result.reference,"revision":rev})
}
fn total(s: &Store) -> i64 {
    s.connection
        .query_row("SELECT count(*) FROM weekly_category_revisions", [], |r| {
            r.get(0)
        })
        .unwrap()
}
#[test]
fn regrouping_preserves_all_originals_and_aliases_without_duplicate_edits() {
    let home = tempfile::tempdir().unwrap();
    let s = &mut Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let a = published(s, "A meridian lens uses a quartz calibration card.");
    let b = published(s, "A meridian clock uses a brass tuning fork.");
    let c = published(s, "The Meridian Ferry uses the south pier.");
    let ids = [a, b, c];
    let create = json!({"op":"create","name":"Instrument checks","members":[a]});
    for (name, id) in [
        ("Instrument checks", a),
        ("Instrument checklists", b),
        ("Meridian ferry timetable", c),
    ] {
        assert!(run(s, &[id], &json!({"op":"create","name":name,"members":[id]})).unwrap());
    }
    let tx = s.connection.unchecked_transaction().unwrap();
    let scope = endpoint(&tx, a).unwrap().unwrap().scope;
    assert_eq!(
        matching_groups(&tx, &scope, &[a], "2026-10-04")
            .unwrap()
            .into_iter()
            .map(|group| group.premises)
            .collect::<Vec<_>>(),
        vec![vec![a], vec![b]]
    );
    drop(tx);
    assert!(!run(s, &ids, &create).unwrap());
    let one = observed(s, "Instrument checks");
    let two = observed(s, "Instrument checklists");
    let control = browse(s, "ferry")[0].reference.clone();
    assert!(browse(s, "precision maintenance").is_empty());
    let merge = json!({"op":"merge","categories":[one,two],"name":"Precision maintenance"});
    assert!(run(s, &ids, &merge).unwrap());
    let precision = observed(s, "Precision maintenance");
    assert_eq!(
        browse(s, one["reference"].as_str().unwrap())[0]
            .members
            .len(),
        2
    );
    assert_eq!(
        browse(s, "Instrument checks")[0].reference,
        precision["reference"]
    );
    let after_merge = total(s);
    assert!(run(s, &ids, &merge).is_err());
    assert!(!run(s, &ids, &create).unwrap());
    assert_eq!(total(s), after_merge);
    let partition = |parts: Value| json!({"op":"split","category":precision,"parts":parts});
    for invalid in [
        json!([{"name":"A","members":[a]},{"name":"B","members":[a]}]),
        json!([{"name":"A","members":[a]},{"name":"B","members":[c]}]),
    ] {
        assert!(run(s, &ids, &partition(invalid)).is_err());
    }
    assert_eq!(total(s), after_merge);
    assert!(
        run(
            s,
            &ids,
            &partition(json!([{"name":"Optical calibration","members":[a]},
        {"name":"Clock calibration","members":[b]}]))
        )
        .unwrap()
    );
    let optical = observed(s, "Optical calibration");
    assert!(
        run(
            s,
            &ids,
            &json!({"op":"rename","category":optical,"name":"Optical alignment"})
        )
        .unwrap()
    );
    assert_eq!(
        browse(s, "Optical calibration")[0].reference,
        optical["reference"]
    );
    let match_a = browse(s, "Optical alignment");
    assert_eq!(match_a.len(), 1);
    assert_eq!(
        match_a[0].members[0].excerpt,
        "A meridian lens uses a quartz calibration card."
    );
    assert_eq!(
        browse(s, "Clock calibration")[0].members[0].excerpt,
        "A meridian clock uses a brass tuning fork."
    );
    let old = one["reference"].as_str().unwrap();
    let branches = browse(s, old);
    assert_eq!(branches.len(), 2);
    assert!(branches.iter().all(|g| g.members.len() == 1));
    assert_eq!(browse(s, "ferry")[0].reference, control);
    let tx = s.connection.unchecked_transaction().unwrap();
    let scope = endpoint(&tx, a).unwrap().unwrap().scope;
    drop(tx);
    let history = s
        .vault_category_history(&scope, optical["reference"].as_str().unwrap())
        .unwrap();
    assert_eq!(history["revisions"][0]["reason"], "clearer_navigation");
    assert_eq!(
        history["revisions"][0]["support"].as_array().unwrap().len(),
        3
    );
    s.withdraw_publication(ACTOR, a).unwrap();
    for name in [
        old,
        "Precision maintenance",
        "Optical alignment",
        "Clock calibration",
    ] {
        assert!(browse(s, name).is_empty(), "leaked {name}");
    }
    assert_eq!(browse(s, "ferry").len(), 1);
}

fn source_claim(s: &mut Store, scope: &str, key: &str, quote: &str) -> i64 {
    s.source_import(
        scope,
        serde_json::from_value(json!({"schema_version":1,"source_key":key,
        "kind":"external_document","content":quote}))
        .unwrap(),
        None,
        true,
    )
    .unwrap();
    let prepare = s
        .source_learning_prepare(&SourcePrepareRequest {
            scope: scope.into(),
            key: Some(key.into()),
            max_bytes: 65536,
            lease_ms: 60000,
            preview: false,
        })
        .unwrap();
    let job = prepare["job_id"].as_str().unwrap();
    let review = s
        .source_learning_submit(
            scope,
            job,
            prepare["lease_token"].as_str().unwrap(),
            serde_json::from_value(json!({"schema_version":1,"claims":[{"quote":quote}]})).unwrap(),
        )
        .unwrap();
    let accepted = s
        .source_learning_accept(scope, job, review["result_hash"].as_str().unwrap())
        .unwrap();
    s.connection
        .query_row(
            "SELECT document_id FROM source_claims WHERE claim_id=?1",
            [accepted["claim_ids"][0].as_str().unwrap()],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
}

#[test]
fn changed_or_out_of_scope_evidence_cannot_commit_and_source_deletion_scrubs_names() {
    let home = tempfile::tempdir().unwrap();
    let s = &mut Store::open(home.path().join("moon.sqlite"), 8).unwrap();
    let quote = "A private binder records the lilac reference code.";
    let scope = "private-project";
    let doc = source_claim(s, scope, "binder", quote);
    // Both revisions independently support the same claim. Removing one
    // origin should scrub its derived category wording even when the claim
    // document itself survives deletion.
    assert_eq!(source_claim(s, scope, "second-source", quote), doc);
    let public = published(s, "A different public binder uses saffron.");
    let create = json!({"op":"create","name":"Private lilac code","members":[doc]});
    assert!(run(s, &[doc, public], &create).is_err());
    assert!(run(s, &[doc], &create).unwrap());
    assert!(browse(s, "lilac").is_empty());
    let id: String = s
        .connection
        .query_row("SELECT id FROM weekly_categories", [], |r| r.get(0))
        .unwrap();
    assert!(run(s,&[doc],&json!({"op":"rename","category":{"reference":id,"revision":1},"name":"Binder secret label"})).unwrap());
    let old = s.vault_category_history(scope, &id).unwrap();
    assert_eq!(old["revisions"].as_array().unwrap().len(), 2);
    assert!(
        s.vault_category_history("other", &id).unwrap()["revisions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let tx = s.connection.unchecked_transaction().unwrap();
    let record = endpoint(&tx, doc).unwrap().unwrap();
    drop(tx);
    let plan = s.source_delete_preview(scope, "binder").unwrap();
    s.source_delete_apply(scope, "binder", plan["plan_hash"].as_str().unwrap())
        .unwrap();
    let tx = s.connection.unchecked_transaction().unwrap();
    assert!(
        apply(
            &tx,
            scope,
            &[record],
            &[],
            &[],
            &create,
            "clearer_navigation"
        )
        .is_err()
    );
    drop(tx);
    let history = s.vault_category_history(scope, &id).unwrap();
    assert_eq!(history["revisions"][0]["available"], false);
    assert!(!history.to_string().contains("Binder secret"));
    let residual: i64 = s
        .connection
        .query_row(
            "SELECT count(*) FROM weekly_category_revisions
        WHERE category_id=?1 AND (name IS NOT NULL OR lookup IS NOT NULL OR reason IS NOT NULL)",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(residual, 0);
    let tx = s.connection.unchecked_transaction().unwrap();
    assert_eq!(endpoint(&tx, doc).unwrap().unwrap().originals.len(), 1);
    drop(tx);
    assert!(run(s, &[doc], &create).unwrap());
    assert!(!run(s, &[doc], &create).unwrap());
}

#[test]
fn public_cursor_reaches_every_split_successor_and_ignores_hidden_matches() {
    let dir = tempfile::tempdir().unwrap();
    let s = &mut Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let mut ids = Vec::new();
    for n in 1..=7 {
        ids.push(published(
            s,
            &format!("The lapidary record names stone number {n}."),
        ));
    }
    run(
        s,
        &ids,
        &json!({"op":"create","name":"Historical atlas","members":ids}),
    )
    .unwrap();
    let old = observed(s, "Historical atlas");
    run(
        s,
        &ids,
        &json!({"op":"rename","category":old,"name":"Current atlas"}),
    )
    .unwrap();
    let parent = observed(s, "Current atlas");
    let parts = ids
        .iter()
        .enumerate()
        .map(|(n, id)| json!({"name":format!("Gem index {n}"),"members":[id]}))
        .collect::<Vec<_>>();
    run(
        s,
        &ids,
        &json!({"op":"split","category":parent,"parts":parts}),
    )
    .unwrap();
    for query in [
        old["reference"].as_str().unwrap(),
        "Historical atlas",
        "Current atlas",
    ] {
        let page = s.vault_browse_categories_page(query, None).unwrap();
        assert_eq!(page.categories.len(), 5);
        assert_eq!(
            page.next_after.as_deref(),
            page.categories.last().map(|c| c.reference.as_str())
        );
        let tail = s
            .vault_browse_categories_page(query, page.next_after.as_deref())
            .unwrap();
        assert_eq!(tail.categories.len(), 2);
        assert!(tail.next_after.is_none());
        let order = page
            .categories
            .into_iter()
            .chain(tail.categories)
            .map(|c| c.reference)
            .collect::<Vec<_>>();
        assert!(order.windows(2).all(|p| p[0] < p[1]));
    }

    let mut docs = Vec::new();
    for n in 1..=6 {
        let id = published(s, &format!("Separate paper calibrator number {n}."));
        run(
            s,
            &[id],
            &json!({"op":"create","name":format!("Paper fixture {n}"),"members":[id]}),
        )
        .unwrap();
        docs.push(id);
    }
    assert!(
        s.vault_browse_categories_page("paper fixture", None)
            .unwrap()
            .next_after
            .is_some()
    );
    s.withdraw_publication(ACTOR, docs[0]).unwrap();
    let visible = s
        .vault_browse_categories_page("paper fixture", None)
        .unwrap();
    assert_eq!(visible.categories.len(), 5);
    assert!(visible.next_after.is_none());
}

#[test]
fn existing_destinations_are_not_duplicated_and_stale_categories_do_not_mask_eligible_ones() {
    let dir = tempfile::tempdir().unwrap();
    let s = &mut Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let a = published(s, "The north calibration uses a test card.");
    let b = published(s, "The south calibration uses a second card.");
    let ids = [a, b];
    for (name, members) in [
        ("North", vec![a]),
        ("South", vec![b]),
        ("Complete", vec![a, b]),
    ] {
        run(
            s,
            &members,
            &json!({"op":"create","name":name,"members":members}),
        )
        .unwrap();
    }
    let north = observed(s, "North");
    let south = observed(s, "South");
    let whole = observed(s, "Complete");
    let before = total(s);
    for op in [
        json!({"op":"merge","categories":[north,south],"name":"Complete"}),
        json!({"op":"split","category":whole,"parts":[{"name":"North","members":[a]},{"name":"Other","members":[b]}]}),
    ] {
        assert!(run(s, &ids, &op).is_err());
    }
    assert_eq!(total(s), before);
    // More incomplete categories than the packet cap must not mask the ones
    // with all originals. Weekly rotation remains deterministic on replay.
    for n in 0..20 {
        run(
            s,
            &ids,
            &json!({"op":"create","name":format!("Missing source {n}"),"members":[a,b]}),
        )
        .unwrap();
        run(
            s,
            &[a],
            &json!({"op":"create","name":format!("Grounded {n}"),"members":[a]}),
        )
        .unwrap();
    }
    let tx = s.connection.unchecked_transaction().unwrap();
    let rec = endpoint(&tx, a).unwrap().unwrap();
    let records = std::slice::from_ref(&rec);
    let week = |date: &str| snapshot(&tx, &rec.scope, records, date).unwrap();
    let today = week("2026-04-05");
    assert_eq!(today, week("2026-04-05"));
    assert_eq!(today.len(), 16);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for rows in [today, week("2026-04-12"), week("2026-04-19")] {
        assert!(rows.iter().all(|r| r["members"] == json!([a])));
        seen.extend(
            rows.into_iter()
                .map(|r| r["name"].as_str().unwrap().to_owned()),
        );
    }
    assert_eq!(seen.len(), 21);
    drop(tx);
    s.withdraw_publication(ACTOR, b).unwrap();
    let tx = s.connection.unchecked_transaction().unwrap();
    assert!(
        matching_groups(&tx, &rec.scope, &[a], "2026-04-12")
            .unwrap()
            .iter()
            .all(|group| group.premises == [a])
    );
}

#[test]
fn nonmember_records_and_extra_topic_originals_fence_category_labels() {
    let dir = tempfile::tempdir().unwrap();
    let store = &mut Store::open(dir.path().join("moon.sqlite"), 8).unwrap();
    let first = published(store, "A public notebook holds 17 cards.");
    let second = published(store, "The glossary calls the case Gable.");
    run(
        store,
        &[first, second],
        &json!({"op":"create","name":"Gable","members":[first]}),
    )
    .unwrap();
    assert_eq!(browse(store, "Gable")[0].members.len(), 1);
    store.withdraw_publication(ACTOR, second).unwrap();
    assert!(browse(store, "Gable").is_empty());

    let expiring = published(store, "The temporary chart uses the southern legend.");
    run(
        store,
        &[first, expiring],
        &json!({"op":"create","name":"Southern legend","members":[first]}),
    )
    .unwrap();
    let reference = browse(store, "Southern legend")[0].reference.clone();
    store
        .connection
        .execute(
            "UPDATE memory_items SET valid_until_ms=1 WHERE document_id=?1",
            [expiring],
        )
        .unwrap();
    assert!(browse(store, "Southern legend").is_empty());
    assert!(browse(store, &reference).is_empty());

    let scope = "catalogue";
    let doc = source_claim(
        store,
        scope,
        "unrelated",
        "The log tracks the incoming boxes.",
    );
    let words = "The separate glossary describes the aurora seal.";
    let other = source_claim(store, scope, "glossary", words);
    let claim: String = store
        .connection
        .query_row(
            "SELECT claim_id FROM source_claims WHERE document_id=?1",
            [other],
            |r| r.get(0),
        )
        .unwrap();
    store.topic_put(scope,serde_json::from_value(json!({"schema_version":1,"key":"seals","title":"Seals","claim_ids":[claim],"topic_ids":[]})).unwrap(),None).unwrap();
    let job = store
        .topic_prepare(&crate::topics::TopicPrepareRequest {
            scope: scope.into(),
            key: Some("seals".into()),
            max_bytes: 65536,
            lease_ms: 60000,
            preview: false,
        })
        .unwrap();
    let jid = job["job_id"].as_str().unwrap();
    let submitted=store.topic_submit(scope,jid,job["lease_token"].as_str().unwrap(),serde_json::from_value(json!({"schema_version":1,"review_complete":true,"statements":[{"kind":"fact","text":words,"input_ids":[claim]}]})).unwrap()).unwrap();
    let accepted = store
        .topic_accept(scope, jid, submitted["result_hash"].as_str().unwrap())
        .unwrap();
    let rev = accepted["revision_id"].as_str().unwrap();
    let topic_doc: i64 = store
        .connection
        .query_row(
            "SELECT document_id FROM topic_revisions WHERE revision_id=?1",
            [rev],
            |r| r.get(0),
        )
        .unwrap();
    let topics = [json!({"document_id":topic_doc,"revision":rev})];
    let tx = store.connection.unchecked_transaction().unwrap();
    let records = [endpoint(&tx, doc).unwrap().unwrap()];
    let create = |member| json!({"op":"create","name":"Aurora seals","members":[member]});
    assert!(
        apply(
            &tx,
            scope,
            &records,
            &[],
            &topics,
            &create(topic_doc),
            "clearer_navigation"
        )
        .is_err()
    );
    assert!(
        apply(
            &tx,
            scope,
            &records,
            &[],
            &topics,
            &create(doc),
            "clearer_navigation"
        )
        .unwrap()
    );
    tx.commit().unwrap();
    let id: String = store
        .connection
        .query_row(
            "SELECT id FROM weekly_categories WHERE scope=?1",
            [scope],
            |r| r.get(0),
        )
        .unwrap();
    let history = store.vault_category_history(scope, &id).unwrap();
    let dependencies = history["revisions"][0]["support"].as_array().unwrap();
    assert_eq!(dependencies.len(), 2);
    assert!(
        dependencies
            .iter()
            .any(|p| p["document_id"] == topic_doc && p["member"] == false)
    );
    let plan = store.source_delete_preview(scope, "glossary").unwrap();
    store
        .source_delete_apply(scope, "glossary", plan["plan_hash"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        store.vault_category_history(scope, &id).unwrap()["revisions"][0]["available"],
        false
    );
    assert_eq!(
        store
            .connection
            .query_row(
                "SELECT count(*) FROM weekly_category_revisions WHERE name='Aurora seals'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn weekly_size_deferred_category_clears_when_another_batch_offers_all_premises() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Store::open(temp.path().join("moon.sqlite"), 8).unwrap();
    for name in ["Aurora guide", "Aurora kit"] {
        let docs = (0..3)
            .map(|i| {
                published(
                    &mut store,
                    &format!("{name} {i} {}", "field note ".repeat(650)),
                )
            })
            .collect::<Vec<_>>();
        assert!(
            run(
                &store,
                &docs,
                &json!({"op":"create","name":name,"members":docs})
            )
            .unwrap()
        );
    }
    for (i, expected) in [1, 0].into_iter().enumerate() {
        let p = crate::weekly::prepare(
            &mut store,
            "2026-09-06",
            crate::store::now_ms(),
            1,
            2,
            3,
            60000,
        )
        .unwrap();
        assert_eq!(p["status"], "prepared");
        assert_eq!(p["snapshot"]["categories"].as_array().unwrap().len(), 1);
        assert_eq!(p["snapshot"]["records"].as_array().unwrap().len(), 3);
        let receipt = crate::weekly::propose(
            &mut store,
            p["job_id"].as_i64().unwrap(),
            p["lease_token"].as_str().unwrap(),
            json!({"changes":[],"reason":"unchanged"}),
        )
        .unwrap();
        assert_eq!(receipt["status"], "unchanged");
        let status = crate::weekly::status(&store).unwrap();
        assert_eq!(status["deferred_categories"], expected, "batch {i}");
        if i == 1 {
            assert_eq!(status["dirty_records"], 0);
        }
    }
}
