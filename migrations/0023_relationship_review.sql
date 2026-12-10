-- Each generation gets a separate review. Keep evidence, free text and endpoint
-- wording in the canonical store. A pending proposal uses typed judgements and
-- byte coordinates into an exact, fingerprinted pair of source packets.
CREATE TABLE relationship_jobs (
    id INTEGER PRIMARY KEY,
    left_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    right_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    snapshot_hash TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('l1','l2','review','linked','dismissed','stale')),
    ready_since_ms INTEGER NOT NULL,
    available_at_ms INTEGER NOT NULL DEFAULT 0,
    l1_attempts INTEGER NOT NULL DEFAULT 0 CHECK(l1_attempts BETWEEN 0 AND 3),
    lease_token TEXT,
    lease_night TEXT,
    after_night TEXT,
    last_night TEXT,
    proposal_json TEXT,
    proposal_hash TEXT,
    CHECK(left_id < right_id),
    CHECK((proposal_json IS NULL)=(proposal_hash IS NULL)),
    CHECK(state<>'review' OR proposal_hash IS NOT NULL),
    UNIQUE(left_id,right_id,snapshot_hash)
);
CREATE INDEX relationship_jobs_ready ON relationship_jobs(state,available_at_ms,ready_since_ms,id);
CREATE INDEX relationship_jobs_nightly_order ON relationship_jobs(last_night,ready_since_ms,id)
    WHERE state IN ('l2','review');
CREATE INDEX relationship_jobs_all_order ON relationship_jobs(last_night,ready_since_ms,id)
    WHERE state IN ('l1','l2','review');
CREATE INDEX relationship_scan_anchors ON documents(id)
    WHERE active=1 AND source_kind IN ('memory','source_claim','topic_summary');
CREATE INDEX relationship_scan_neighbours ON documents(scope,id)
    WHERE active=1 AND source_kind IN ('memory','source_claim','topic_summary');
CREATE TABLE relationship_discovery (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1), last_id INTEGER NOT NULL,
    last_seen_id INTEGER NOT NULL, completed_at_ms INTEGER NOT NULL
);
INSERT INTO relationship_discovery VALUES(1,0,0,0);
CREATE TABLE relationship_discovery_windows (
    document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    before_id INTEGER NOT NULL
);
CREATE TABLE relationship_nights (
    occurrence TEXT PRIMARY KEY, pair_limit INTEGER NOT NULL CHECK(pair_limit BETWEEN 1 AND 128)
);
CREATE TABLE relationship_night_jobs (
    occurrence TEXT NOT NULL REFERENCES relationship_nights(occurrence),
    job_id INTEGER NOT NULL REFERENCES relationship_jobs(id) ON DELETE CASCADE,
    proposer_calls INTEGER NOT NULL DEFAULT 0 CHECK(proposer_calls BETWEEN 0 AND 2),
    reviewer_calls INTEGER NOT NULL DEFAULT 0 CHECK(reviewer_calls BETWEEN 0 AND 2),
    PRIMARY KEY(occurrence,job_id)
);
CREATE TABLE relationship_receipts (
    job_id INTEGER NOT NULL REFERENCES relationship_jobs(id) ON DELETE CASCADE,
    lease_token TEXT NOT NULL,
    command TEXT NOT NULL,
    input_hash TEXT NOT NULL,
    outcome TEXT NOT NULL,
    reason TEXT,
    at_ms INTEGER NOT NULL,
    PRIMARY KEY(job_id,lease_token)
);
