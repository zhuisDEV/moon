use super::*;
use crate::{Store, source_learning::SourcePrepareRequest, topics::TopicPrepareRequest};

const A: &str = "archive-A";
const B: &str = "archive-B";

fn source(key: &str, kind: &str, body: &str) -> crate::sources::SourceInput {
    serde_json::from_value(json!({"schema_version":1,"source_key":key,"kind":kind,
        "author":format!("Writer of {key}"),"title":format!("{key} field notes"),"content":body}))
    .unwrap()
}

fn learn(
    s: &mut Store,
    scope: &str,
    key: &str,
    kind: &str,
    body: &str,
    quote: &str,
    independent: bool,
) -> String {
    s.source_import(scope, source(key, kind, body), None, true)
        .unwrap();
    let p = s
        .source_learning_prepare(&SourcePrepareRequest {
            scope: scope.into(),
            key: Some(key.into()),
            max_bytes: 65536,
            lease_ms: 60000,
            preview: false,
        })
        .unwrap();
    let job = p["job_id"].as_str().unwrap();
    let proposal =
        serde_json::from_value(json!({"schema_version":1,"claims":[{"quote":quote}]})).unwrap();
    let r = s
        .source_learning_submit_for_review(
            scope,
            job,
            p["lease_token"].as_str().unwrap(),
            proposal,
            independent,
        )
        .unwrap();
    if independent {
        let p = s
            .knowledge_review_prepare("2026-12-06", crate::store::now_ms(), 60000)
            .unwrap();
        let x = s
            .knowledge_review_decide(
                p["lease_token"].as_str().unwrap(),
                p["packet_hash"].as_str().unwrap(),
                "accept",
            )
            .unwrap();
        assert_eq!(x["status"], "accepted");
    }
    s.source_learning_accept(scope, job, r["result_hash"].as_str().unwrap())
        .unwrap()["claim_ids"][0]
        .as_str()
        .unwrap()
        .into()
}

fn topic(s: &mut Store, key: &str, claims: &[&str], parents: &[&str], blocks: Value) -> Value {
    let def = serde_json::from_value(
        json!({"schema_version":1,"key":key,"title":key,"claim_ids":claims,"topic_ids":parents}),
    )
    .unwrap();
    s.topic_put(A, def, None).unwrap();
    let p = s
        .topic_prepare(&TopicPrepareRequest {
            scope: A.into(),
            key: Some(key.into()),
            max_bytes: 65536,
            lease_ms: 60000,
            preview: false,
        })
        .unwrap();
    let proposal = serde_json::from_value(
        json!({"schema_version":1,"review_complete":true,"statements":blocks}),
    )
    .unwrap();
    let job = p["job_id"].as_str().unwrap();
    let r = s
        .topic_submit(A, job, p["lease_token"].as_str().unwrap(), proposal)
        .unwrap();
    s.topic_accept(A, job, r["result_hash"].as_str().unwrap())
        .unwrap()
}
fn exported(s: &Store, scope: &str) -> Records {
    let t = s.connection.unchecked_transaction().unwrap();
    let rows = collect(&t, scope).unwrap();
    let result = rows
        .into_iter()
        .map(|v| (v["id"].as_str().unwrap().to_owned(), v))
        .collect::<Records>();
    for r in result.values() {
        for id in r["references"].as_array().unwrap() {
            assert!(
                result.contains_key(id.as_str().unwrap()),
                "unresolved evidence link"
            );
        }
    }
    result
}

#[test]
fn exported_topic_and_claim_trace_to_attributed_utf8_originals_and_a_review() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Store::open(temp.path().join("moon.sqlite"), 8).unwrap();
    let quote = "紫色滤镜用于北台。";
    let body = format!("现场笔记\n{quote}\n第二行。");
    let left = learn(&mut s, A, "north", "external_document", &body, quote, true);
    let other = "Rowan reported a copper filter at the north station.";
    let right = learn(&mut s, A, "south", "external_document", other, other, false);
    learn(
        &mut s,
        B,
        "foreign",
        "external_document",
        "Offsite confidential specimen.",
        "Offsite confidential specimen.",
        false,
    );
    let t = topic(
        &mut s,
        "optical-review",
        &[&left, &right],
        &[],
        json!([
        {"kind":"fact","text":quote,"input_ids":[left]},
        {"kind":"interpretation","text":"The records describe the north station.","input_ids":[left,right]},
        {"kind":"disagreement","text":"The authors report different filters.","input_ids":[left,right]}]),
    );
    let all = exported(&s, A);
    let claim = &all[&format!("moon:claim:{left}")];
    let span = &all[claim["references"][0].as_str().unwrap()];
    let original = &all[span["references"][0].as_str().unwrap()];
    let bytes = original["text"].as_str().unwrap();
    assert_eq!(bytes, body);
    assert_eq!(
        &bytes[span["start_byte"].as_u64().unwrap() as usize
            ..span["end_byte"].as_u64().unwrap() as usize],
        quote
    );
    assert_eq!(span["start_line"], 2);
    assert_eq!(original["author"], "Writer of north");
    assert_eq!(
        claim["reviews"][0]["independent_reviews"][0]["decision"],
        "accepted"
    );
    let r = &all[&format!("moon:topic:{}", t["revision_id"].as_str().unwrap())];
    assert_eq!(r["statements"][1]["kind"], "interpretation");
    assert_eq!(r["statements"][2]["kind"], "disagreement");
    assert_eq!(r["statements"][2]["evidence"].as_array().unwrap().len(), 2);
    let json = serde_json::to_string(&all).unwrap();
    assert!(!json.contains("Offsite confidential") && !json.contains("lease_token"));
    assert!(
        !serde_json::to_string(&exported(&s, B))
            .unwrap()
            .contains(quote)
    );
}

#[test]
fn a_withdrawn_uncited_premise_blocks_both_topic_generations_and_their_history() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Store::open(temp.path().join("moon.sqlite"), 8).unwrap();
    let visible = "The public catalogue records a blue tile.";
    let hidden = "The draft log records a pale tile.";
    let a = learn(
        &mut s,
        A,
        "visible",
        "external_document",
        visible,
        visible,
        false,
    );
    let b = learn(
        &mut s,
        A,
        "hidden",
        "external_document",
        hidden,
        hidden,
        false,
    );
    let parent = topic(
        &mut s,
        "parent",
        &[&a, &b],
        &[],
        json!([{"kind":"fact","text":visible,"input_ids":[a]}]),
    );
    let p = parent["topic_id"].as_str().unwrap();
    let child = topic(
        &mut s,
        "child",
        &[],
        &[p],
        json!([{"kind":"interpretation","text":"The log concerns tiles.","input_ids":[p]}]),
    );
    let child_ref = format!("moon:topic:{}", child["revision_id"].as_str().unwrap());
    assert!(exported(&s, A).contains_key(&child_ref));
    let state = s.source_state(A, "hidden").unwrap();
    s.source_set_withdrawn(
        A,
        "hidden",
        state["revision_id"].as_str().unwrap(),
        state["generation"].as_i64().unwrap(),
        true,
        "document withdrawn",
    )
    .unwrap();
    let all = exported(&s, A);
    assert_eq!(
        all.values()
            .filter(|r| r["kind"] == "topic_revision")
            .count(),
        0
    );
    assert!(!serde_json::to_string(&all).unwrap().contains(hidden));
    assert!(all.contains_key(&format!("moon:claim:{a}")));
    let plan = s.source_delete_preview(A, "hidden").unwrap();
    s.source_delete_apply(A, "hidden", plan["plan_hash"].as_str().unwrap())
        .unwrap();
    assert_eq!(exported(&s, A), all);
    let state = s.source_state(A, "visible").unwrap();
    s.source_import(
        A,
        source(
            "visible",
            "external_document",
            "New edition awaiting review.",
        ),
        state["revision_id"].as_str(),
        true,
    )
    .unwrap();
    assert!(exported(&s, A).is_empty());
}

#[test]
fn generated_and_redacted_inputs_and_matching_chat_names_never_grant_source_export() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Store::open(temp.path().join("moon.sqlite"), 8).unwrap();
    let generated = "Decorative generated conclusion.";
    let g = learn(
        &mut s,
        A,
        "generated",
        "generated_analysis",
        generated,
        generated,
        false,
    );
    let other = "The standalone inscription reads seven.";
    let a = learn(
        &mut s,
        A,
        "inscription",
        "external_document",
        other,
        other,
        false,
    );
    topic(
        &mut s,
        "bad-premise",
        &[&a, &g],
        &[],
        json!([{"kind":"interpretation","text":"Decorative generated conclusion.","input_ids":[a]}]),
    );
    learn(
        &mut s,
        A,
        "redacted",
        "external_document",
        "Secret: token=sk-proj-0123456789012345678901234567890123456789\nThe granite beam is 5 m.",
        "The granite beam is 5 m.",
        false,
    );
    let records = exported(&s, A);
    let all = serde_json::to_string(&records).unwrap();
    assert!(!all.contains(generated) && !all.contains("granite") && !all.contains("bad-premise"));
    s.publish_memory(
        "discord:10000000000000001",
        "fact",
        "One published hearing date.",
        None,
    )
    .unwrap();
    let chat: String = s
        .connection
        .query_row(
            "SELECT scope FROM privacy_audiences WHERE kind='public'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    learn(
        &mut s,
        &chat,
        "not-a-publication",
        "external_document",
        other,
        other,
        false,
    );
    assert!(exported(&s, &chat).is_empty());
}

#[test]
fn portable_bundle_traces_a_weekly_refinement_and_its_predecessor_without_the_vault() {
    use crate::{audit, weekly};
    use std::io::{BufRead, BufReader};
    let out = tempfile::tempdir().unwrap();
    let bundle = out.path().join("research.tar.gz");
    let (old, phrase) = {
        let home = tempfile::tempdir().unwrap();
        let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
        let phrase = "Only the southern telescope was calibrated in autumn.";
        let claim = learn(
            &mut store,
            A,
            "south-ledger",
            "external_document",
            phrase,
            phrase,
            false,
        );
        let old = topic(
            &mut store,
            "calibration",
            &[&claim],
            &[],
            json!([{"kind":"fact","text":phrase,"input_ids":[claim]}]),
        );
        let p = weekly::prepare(
            &mut store,
            "2026-12-06",
            crate::store::now_ms(),
            8,
            1,
            2,
            60000,
        )
        .unwrap();
        let job = p["job_id"].as_i64().unwrap();
        weekly::propose(&mut store,job,p["lease_token"].as_str().unwrap(),json!({"changes":[{
            "op":"refine_topic","topic_id":old["topic_id"],"expected_revision":old["revision_id"],
            "interpretations":[{"input_ids":[claim],"text":"The record only covers the southern instrument."}]
            }],"reason":"clarified_scope"})).unwrap();
        let r = weekly::prepare(
            &mut store,
            "2026-12-06",
            crate::store::now_ms(),
            8,
            1,
            2,
            60000,
        )
        .unwrap();
        weekly::review(
            &mut store,
            job,
            r["lease_token"].as_str().unwrap(),
            json!({"decision":"accept","proposal_hash":r["proposal_hash"]}),
        )
        .unwrap();
        audit::export(&store, A, &bundle).unwrap();
        (old, phrase)
    };
    assert_eq!(
        audit::verify(&bundle, Some(A), None).unwrap()["verified"],
        true
    );
    let file = std::fs::File::open(&bundle).unwrap();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let mut records = Records::new();
    for member in archive.entries().unwrap() {
        let member = member.unwrap();
        if member.path().unwrap().as_ref() == std::path::Path::new("knowledge.jsonl") {
            for line in BufReader::new(member).lines() {
                let row: Value = serde_json::from_str(&line.unwrap()).unwrap();
                records.insert(row["id"].as_str().unwrap().into(), row);
            }
        }
    }
    let head = records
        .values()
        .find(|r| r["kind"] == "topic_revision" && r["current"] == true)
        .unwrap();
    let prev = &records[head["supersedes"].as_str().unwrap()];
    assert_eq!(
        prev["id"],
        format!("moon:topic:{}", old["revision_id"].as_str().unwrap())
    );
    assert_eq!(prev["current"], false);
    assert_eq!(head["weekly_reason"], "clarified_scope");
    let block = &head["statements"][1];
    assert_eq!(block["kind"], "interpretation");
    let range = &records[block["evidence"][0].as_str().unwrap()];
    assert_eq!(
        records[range["references"][0].as_str().unwrap()]["text"],
        phrase
    );
}
