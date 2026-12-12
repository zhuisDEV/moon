//! Fresh personal lookups use reviewed associations without exposing graph metadata.
//! Distillation and judgements are scripted. Discovery chooses its own pairs.
#[path = "support/graph_vault.rs"]
mod graph_vault;
use graph_vault::{GUEST, OWNER, Vault, pair};
use serde_json::json;
use std::collections::BTreeMap;

const ALIAS: &str = "金丰就是我们的供应商 Golden Harvest。";
const OLD: &str = "Golden Harvest accepts instalments over 30 days.";
const NEW: &str = "Golden Harvest now allows 45 days for invoices.";
const OTHER: &str = "金丰是另一家公司的简称。";

// Check both the private tool's exact projection and each match's own evidence.
fn lookup(
    v: &Vault,
    reader: &str,
    query: &str,
    expected: &[&str],
) -> BTreeMap<String, (String, String)> {
    let hits = v.store.private_vault_search(reader, query).unwrap();
    assert_eq!(hits.len(), expected.len(), "{query}");
    let mut opened = BTreeMap::new();
    for hit in hits {
        assert_eq!(
            serde_json::to_value(&hit).unwrap(),
            json!({"reference":hit.reference,"kind":"fact","excerpt":hit.excerpt})
        );
        let record = v
            .store
            .private_vault_read(reader, &hit.reference)
            .unwrap()
            .unwrap();
        assert_eq!(record.reference, hit.reference);
        assert_eq!(record.text, hit.excerpt);
        assert_eq!(record.citation.quote, record.text);
        assert!(record.citation.reference.starts_with("moon:evidence:"));
        let stranger = if reader == OWNER { GUEST } else { OWNER };
        assert!(
            v.store
                .private_vault_read(stranger, &hit.reference)
                .unwrap()
                .is_none()
        );
        opened.insert(record.text, (record.reference, record.citation.reference));
    }
    for &text in expected {
        assert!(opened.contains_key(text), "{query}: missing {text}");
    }
    opened
}

#[test]
fn personal_alias_requires_fresh_review_and_cites_only_the_current_terms() {
    let mut v = Vault::new();
    let alias = v.fact(OWNER, "supplier:alias", ALIAS, None);
    let old = v.fact(OWNER, "supplier:terms", OLD, None);
    v.fact(
        OWNER,
        "cafe:terms",
        "Golden Harvest Café requires payment on delivery.",
        None,
    );
    let guest = v.fact(GUEST, "supplier:alias", OTHER, None);

    let old_receipt = lookup(&v, OWNER, "instalments", &[OLD])[OLD].clone();
    for (night, query, terms) in [
        ("2026-12-10", "instalments", OLD),
        ("2026-12-11", "invoices", NEW),
    ] {
        let target = if terms == OLD {
            old
        } else {
            let current = v.fact(OWNER, "supplier:terms", NEW, Some(old));
            v.reopen();
            assert!(
                v.store
                    .private_vault_read(OWNER, &old_receipt.0)
                    .unwrap()
                    .is_none()
            );
            lookup(&v, OWNER, "instalments", &[]);
            current
        };
        lookup(&v, OWNER, "金丰", &[ALIAS]);
        let mut nominated = false;
        for _ in 0..12 {
            let job = v.next(None);
            if job["status"] == "idle" {
                break;
            }
            let accept = pair(&job, alias, target);
            v.propose(&job, accept);
            nominated |= accept;
        }
        assert!(nominated);
        v.reopen();
        lookup(&v, OWNER, "金丰", &[ALIAS]);
        lookup(&v, OWNER, query, &[terms]);
        let review = v.next(Some(night));
        assert!(pair(&review, alias, target));
        v.approve(&review, "linked");
        v.reopen();

        let forward = lookup(&v, OWNER, "金丰", &[ALIAS, terms]);
        let question = lookup(&v, OWNER, "金丰的付款条件是什么？", &[ALIAS, terms]);
        assert_eq!(question, forward);
        lookup(&v, OWNER, "银丰的付款条件是什么？", &[]);
        lookup(&v, OWNER, "金丰的付款条件", &[]);
        lookup(&v, OWNER, "金丰的订单RM-728是多少？", &[]);
        let reverse = lookup(&v, OWNER, query, &[terms, ALIAS]);
        assert_eq!(forward, reverse);
        if terms == NEW {
            assert_ne!(forward[NEW].0, old_receipt.0);
            assert_ne!(forward[NEW].1, old_receipt.1);
        }
        lookup(&v, GUEST, "金丰", &[OTHER]);
        lookup(&v, GUEST, query, &[]);
        assert_eq!(v.recall("金丰", &[GUEST]), vec![guest]);
        assert!(v.recall(query, &[OWNER, GUEST]).is_empty());
    }
}

#[test]
fn a_directly_saved_edge_does_not_expand_a_private_lookup() {
    let mut v = Vault::new();
    v.fact(OWNER, "supplier:alias", ALIAS, None);
    v.fact(OWNER, "supplier:terms", OLD, None);
    let job = v.next(None);
    let left = &job["left"]["originals"][0];
    let right = &job["right"]["originals"][0];
    let receipt = moon::relationships::review::propose(
        &mut v.store,
        graph_vault::id(&job),
        job["lease_token"].as_str().unwrap(),
        json!({
            "decision":"link", "kind":"related", "basis":"explicit",
            "reason":"evidence_supports", "direction":"left_to_right",
            "left_reference":left["reference"], "left_quote":left["quote"],
            "right_reference":right["reference"], "right_quote":right["quote"]
        }),
    )
    .unwrap();
    assert_eq!(receipt["status"], "linked");
    v.reopen();
    lookup(&v, OWNER, "金丰", &[ALIAS]);
    lookup(&v, OWNER, "instalments", &[OLD]);
}

#[test]
fn reconciliation_cites_the_latest_utterance_even_when_inserted_first() {
    let mut v = Vault::new();
    let change = "They've changed payment terms to 45 days.";
    v.fact(OWNER, "supplier:alias", ALIAS, None);
    v.fact(OWNER, "note:terms", change, None);
    let run = v
        .store
        .learning_prepare(&moon::learning::PrepareRequest {
            run_key: "alias".into(),
            rule_version: "v1".into(),
            review_session: None,
            occurrence: None,
            limit: 32,
            max_chars: 64_000,
            lease_ms: 60_000,
            max_attempts: 3,
            before_ms: None,
            after_ms: None,
            preview: false,
        })
        .unwrap();
    let actions = json!({"actions":[{
        "action":"create", "canonical_key":"supplier:terms", "kind":"fact",
        "content":NEW, "importance":0.8, "confidence":0.95,
        "evidence":[{"session_id":"history-1","quote":ALIAS},
                    {"session_id":"history-2","quote":change}]
    }]});
    v.store
        .learning_apply(
            run["run_id"].as_str().unwrap(),
            serde_json::from_value(actions).unwrap(),
            false,
        )
        .unwrap();
    v.reopen();
    let hits = v.store.private_vault_search(OWNER, "invoices").unwrap();
    assert_eq!(hits.len(), 1);
    let r = v
        .store
        .private_vault_read(OWNER, &hits[0].reference)
        .unwrap()
        .unwrap();
    assert_eq!(r.text, NEW);
    assert_eq!(r.citation.quote, change);
}
