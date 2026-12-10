-- A review queue contains pointers and fingerprints. Load the original words
-- inside a fresh read snapshot before dispatch, and again before commitment.
CREATE TABLE weekly_seen (
    document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    scope TEXT NOT NULL,
    dirty INTEGER NOT NULL DEFAULT 1 CHECK(dirty IN (0,1)),
    available_ms INTEGER NOT NULL,
    last_occurrence TEXT NOT NULL DEFAULT ''
);
CREATE INDEX weekly_dirty ON weekly_seen(dirty DESC,last_occurrence,available_ms,document_id);
CREATE INDEX weekly_scope_order ON weekly_seen(scope,dirty DESC,last_occurrence,available_ms,document_id);
INSERT INTO weekly_seen(document_id,scope,available_ms)
SELECT DISTINCT document_id,scope,0 FROM relationship_candidates;

CREATE TRIGGER weekly_add_record AFTER INSERT ON documents
WHEN NEW.source_kind IN ('memory','source_claim','topic_summary')
BEGIN
  INSERT INTO weekly_seen(document_id,scope,available_ms) VALUES(NEW.id,NEW.scope,CAST(unixepoch('subsec')*1000 AS INTEGER));
END;
CREATE TRIGGER weekly_changed_record AFTER UPDATE OF body,active,scope ON documents
WHEN NEW.source_kind IN ('memory','source_claim','topic_summary')
AND (NEW.body<>OLD.body OR NEW.active<>OLD.active OR NEW.scope<>OLD.scope)
BEGIN
  INSERT INTO weekly_seen(document_id,scope,available_ms) VALUES(NEW.id,NEW.scope,CAST(unixepoch('subsec')*1000 AS INTEGER))
  ON CONFLICT(document_id) DO UPDATE SET dirty=1,scope=excluded.scope,available_ms=excluded.available_ms;
END;
CREATE TRIGGER weekly_new_citation AFTER INSERT ON memory_citations
BEGIN
  UPDATE weekly_seen SET dirty=1,available_ms=CAST(unixepoch('subsec')*1000 AS INTEGER)
  WHERE document_id=NEW.memory_document_id;
END;
CREATE TRIGGER weekly_new_support AFTER INSERT ON source_claim_supports
BEGIN
  UPDATE weekly_seen SET dirty=1,available_ms=CAST(unixepoch('subsec')*1000 AS INTEGER)
  WHERE document_id=(SELECT document_id FROM source_claims WHERE claim_id=NEW.claim_id);
END;
CREATE TRIGGER weekly_new_edge AFTER INSERT ON vault_relationships
BEGIN
  UPDATE weekly_seen SET dirty=1,available_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE document_id IN (NEW.from_id,NEW.to_id);
END;
CREATE TRIGGER weekly_changed_edge AFTER UPDATE ON vault_relationships
BEGIN
  UPDATE weekly_seen SET dirty=1,available_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE document_id IN (NEW.from_id,NEW.to_id);
END;

CREATE TABLE weekly_occurrences (
    occurrence TEXT PRIMARY KEY, cutoff_ms INTEGER NOT NULL, batch_size INTEGER NOT NULL,
    max_batches INTEGER NOT NULL, max_calls INTEGER NOT NULL
);
CREATE TABLE weekly_batches (
    id INTEGER PRIMARY KEY, scope TEXT NOT NULL,
    documents_json TEXT NOT NULL, snapshot_hash TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('propose','review','applied','unchanged','rejected','stale','failed')),
    proposal_json TEXT, proposal_hash TEXT, changed_count INTEGER NOT NULL DEFAULT 0,
    CHECK((state='review')=(proposal_json IS NOT NULL))
);
CREATE INDEX weekly_batch_queue ON weekly_batches(state,id);
CREATE TABLE weekly_slots (
    occurrence TEXT NOT NULL REFERENCES weekly_occurrences(occurrence),
    batch_id INTEGER NOT NULL REFERENCES weekly_batches(id),
    PRIMARY KEY(occurrence,batch_id)
);
CREATE TABLE weekly_attempts (
    token TEXT PRIMARY KEY, batch_id INTEGER NOT NULL REFERENCES weekly_batches(id),
    occurrence TEXT NOT NULL REFERENCES weekly_occurrences(occurrence),
    phase TEXT NOT NULL CHECK(phase IN ('propose','review')),
    status TEXT NOT NULL CHECK(status IN ('leased','processed','expired','failed')),
    lease_until_ms INTEGER NOT NULL, input_hash TEXT, outcome TEXT
);
CREATE UNIQUE INDEX weekly_active_lease ON weekly_attempts(batch_id) WHERE status='leased';
CREATE INDEX weekly_expiry ON weekly_attempts(lease_until_ms) WHERE status='leased';
CREATE INDEX weekly_attempt_days ON weekly_attempts(occurrence);
CREATE INDEX weekly_attempt_job ON weekly_attempts(batch_id,phase);
CREATE INDEX weekly_batch_scope ON weekly_batches(scope) WHERE state IN ('propose','review');
CREATE TABLE weekly_batch_sources (
    batch_id INTEGER NOT NULL REFERENCES weekly_batches(id),
    source_id TEXT NOT NULL REFERENCES sources(source_id) ON DELETE CASCADE,
    PRIMARY KEY(batch_id,source_id)
);
CREATE INDEX weekly_batch_source_reverse ON weekly_batch_sources(source_id,batch_id);
CREATE TABLE weekly_batch_documents (
    batch_id INTEGER NOT NULL REFERENCES weekly_batches(id),
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    PRIMARY KEY(batch_id,document_id)
);
CREATE INDEX weekly_batch_document_reverse ON weekly_batch_documents(document_id,batch_id);

-- Size receipts contain only identities. A complete offer in the same
-- occurrence takes precedence over its omission from a different batch.
CREATE TABLE weekly_topic_sizes (
    document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    occurrence TEXT NOT NULL,
    offered INTEGER NOT NULL CHECK(offered IN (0,1))
);
CREATE INDEX weekly_topic_size_deferred ON weekly_topic_sizes(document_id) WHERE offered=0;
CREATE TABLE weekly_category_sizes (
    category_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    occurrence TEXT NOT NULL,
    offered INTEGER NOT NULL CHECK(offered IN (0,1)),
    PRIMARY KEY(category_id,revision),
    FOREIGN KEY(category_id,revision) REFERENCES weekly_category_revisions(category_id,revision)
        ON DELETE CASCADE
);
CREATE INDEX weekly_category_size_deferred ON weekly_category_sizes(category_id,revision) WHERE offered=0;
CREATE TRIGGER weekly_purge_erased_record BEFORE DELETE ON documents
BEGIN
  UPDATE weekly_attempts SET status='expired' WHERE status='leased' AND batch_id IN
    (SELECT batch_id FROM weekly_batch_documents WHERE document_id=OLD.id);
  UPDATE weekly_batches SET state='stale',proposal_json=NULL WHERE state IN ('propose','review')
  AND id IN (SELECT batch_id FROM weekly_batch_documents WHERE document_id=OLD.id);
END;
