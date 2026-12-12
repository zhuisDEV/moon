use moon::{
    DistillInput, EvidenceInput, SearchMode, Store,
    recall::{RecallQuery, RecallRequest},
    relationships::review,
};
use serde_json::{Value, json};
use tempfile::TempDir;

pub const OWNER: &str = "openclaw:archive";
pub const GUEST: &str = "openclaw:visitor";

pub struct Vault {
    home: TempDir,
    pub store: Store,
    seq: i64,
}

impl Vault {
    pub fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
        Self {
            home,
            store,
            seq: 0,
        }
    }

    pub fn reopen(&mut self) {
        self.store = Store::open(self.home.path().join("moon.sqlite"), 8).unwrap();
    }

    pub fn fact(&mut self, speaker: &str, key: &str, text: &str, old: Option<i64>) -> i64 {
        self.seq += 1;
        let admission = format!("{:064x}", self.seq);
        let owners = [speaker.to_owned()];
        self.store
            .bind_turn_owners(&admission, &owners, speaker, &owners)
            .unwrap();
        let session = format!("history-{}", self.seq);
        let scope = self
            .store
            .admitted_memory_scope(&admission, &session)
            .unwrap();
        self.store
            .record_turn_evidence(
                EvidenceInput {
                    session_id: session.clone(),
                    scope: scope.clone(),
                    title: None,
                    content: format!("User:\n{text}"),
                    completed_at_ms: 1_700_000_000_000 + self.seq * 3_600_000,
                    metadata_json: "{}".into(),
                },
                Some(&admission),
            )
            .unwrap();
        self.store
            .distill_memory(DistillInput {
                canonical_key: key.into(),
                memory_kind: "fact".into(),
                scope,
                title: None,
                content: text.into(),
                importance: 0.8,
                confidence: 0.95,
                pinned: false,
                evidence_session_id: session,
                evidence_quote: text.into(),
                supersedes: old,
                valid_until_ms: None,
            })
            .unwrap()
            .document_id
    }

    pub fn recall(&self, text: &str, readers: &[&str]) -> Vec<i64> {
        let mut ids = self
            .store
            .recall_candidates(
                &RecallRequest {
                    queries: vec![RecallQuery {
                        text: text.into(),
                        temporal: false,
                    }],
                    audience: readers.iter().map(|s| s.to_string()).collect(),
                    mode: SearchMode::Lexical,
                    limit: 8,
                    max_chars: 3500,
                    allow_originals: false,
                    observe: false,
                },
                None,
            )
            .unwrap()
            .candidates
            .into_iter()
            .map(|c| c.claim.document_id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }

    pub fn next(&mut self, night: Option<&str>) -> Value {
        let stage = if night.is_some() { "l2" } else { "l1" };
        let packet =
            review::prepare(&mut self.store, stage, 8, night, 60_000, None, false).unwrap();
        assert!(packet["status"] == "prepared" || packet["status"] == "idle");
        if packet["status"] == "prepared" {
            assert_eq!(packet["left"]["scope"], packet["right"]["scope"]);
        }
        packet
    }

    pub fn propose(&mut self, p: &Value, accept: bool) {
        let decision = if accept {
            let a = &p["left"]["originals"][0];
            let b = &p["right"]["originals"][0];
            json!({"decision":"link","kind":"related","basis":"explicit","reason":"evidence_supports","direction":"left_to_right",
                "left_reference":a["reference"],"left_quote":a["quote"],
                "right_reference":b["reference"],"right_quote":b["quote"]})
        } else {
            json!({"decision":"none","reason":"spurious_similarity"})
        };
        let result =
            review::propose_for_review(&mut self.store, id(p), token(p), decision).unwrap();
        assert_eq!(
            result["status"],
            if accept { "queued" } else { "dismissed" }
        );
    }

    pub fn approve(&mut self, p: &Value, expected: &str) {
        assert_eq!(p["phase"], "review");
        let result = review::adjudicate(
            &mut self.store,
            id(p),
            token(p),
            json!({
                "decision":"accept","reason":"evidence_supports","proposal_hash":p["proposal_hash"]
            }),
        )
        .unwrap();
        assert_eq!(result["status"], expected);
    }
}

pub fn id(p: &Value) -> i64 {
    p["job_id"].as_i64().unwrap()
}

fn token(p: &Value) -> &str {
    p["lease_token"].as_str().unwrap()
}

pub fn pair(p: &Value, a: i64, b: i64) -> bool {
    p["left"]["doc_id"] == a.min(b) && p["right"]["doc_id"] == a.max(b)
}
