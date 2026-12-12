-- Reuse the change notifications on weekly_seen. They run on every write
-- irrespective of the weekly schedule. Each consumer has its own cursor.
CREATE TABLE relationship_pending (
    document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    queued_ms INTEGER NOT NULL
);
CREATE INDEX relationship_pending_order ON relationship_pending(queued_ms,document_id);
INSERT INTO relationship_pending SELECT document_id,0 FROM relationship_candidates;
CREATE TRIGGER graph_added AFTER INSERT ON weekly_seen
BEGIN
    INSERT INTO relationship_pending VALUES(NEW.document_id,NEW.available_ms)
    ON CONFLICT(document_id) DO UPDATE SET queued_ms=excluded.queued_ms;
END;
CREATE TRIGGER graph_changed AFTER UPDATE OF available_ms ON weekly_seen
WHEN NEW.dirty=1
BEGIN
    INSERT INTO relationship_pending VALUES(NEW.document_id,NEW.available_ms)
    ON CONFLICT(document_id) DO UPDATE SET queued_ms=excluded.queued_ms;
END;
-- A claim can retain other support when one original changes generation.
CREATE TRIGGER graph_source_generation AFTER UPDATE OF generation ON source_lifecycle
WHEN OLD.generation<>NEW.generation
BEGIN
    INSERT INTO relationship_pending
    SELECT DISTINCT c.document_id,CAST(unixepoch('subsec')*1000 AS INTEGER)
    FROM source_revisions r JOIN source_claim_supports x ON x.revision_id=r.revision_id
    JOIN source_claims c ON c.claim_id=x.claim_id WHERE r.source_id=NEW.source_id
    ON CONFLICT(document_id) DO UPDATE SET queued_ms=excluded.queued_ms;
END;

-- Derived postings contain scoped hash prefixes, never copied wording. Posting
-- collisions can only nominate work. Every model packet reloads both originals.
CREATE TABLE relationship_terms (
    term INTEGER NOT NULL,
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    PRIMARY KEY(term,document_id)
) WITHOUT ROWID;
CREATE INDEX relationship_terms_record ON relationship_terms(document_id);
CREATE TRIGGER graph_forget_terms AFTER UPDATE OF body,scope,active ON documents
WHEN OLD.body<>NEW.body OR OLD.scope<>NEW.scope OR OLD.active<>NEW.active
BEGIN
    DELETE FROM relationship_terms WHERE document_id=NEW.id;
    DELETE FROM relationship_discovery_windows WHERE document_id=NEW.id;
END;

-- A corrected head is a new document. Retain the supersession history and
-- make its old peers discoverable without keeping obsolete term postings.
CREATE INDEX graph_supersessions ON memory_items(superseded_by) WHERE superseded_by IS NOT NULL;
CREATE TRIGGER graph_superseded AFTER UPDATE OF superseded_by ON memory_items
WHEN NEW.superseded_by IS NOT NULL AND OLD.superseded_by IS NOT NEW.superseded_by
BEGIN
    DELETE FROM relationship_terms WHERE document_id=NEW.document_id;
    DELETE FROM relationship_discovery_windows WHERE document_id=NEW.document_id;
    DELETE FROM relationship_pending WHERE document_id=NEW.document_id;
    INSERT INTO relationship_pending VALUES(NEW.superseded_by,CAST(unixepoch('subsec')*1000 AS INTEGER))
    ON CONFLICT(document_id) DO UPDATE SET queued_ms=excluded.queued_ms;
END;

ALTER TABLE relationship_discovery_windows ADD COLUMN indexed_revision TEXT;
ALTER TABLE relationship_discovery ADD COLUMN l1_claims INTEGER NOT NULL DEFAULT 0;
ALTER TABLE relationship_jobs ADD COLUMN priority INTEGER NOT NULL DEFAULT 0;
CREATE INDEX graph_priority ON relationship_jobs(priority DESC,ready_since_ms,id)
    WHERE state='l1';
CREATE INDEX graph_oldest ON relationship_jobs(ready_since_ms,id) WHERE state='l1';
CREATE INDEX graph_night_priority ON relationship_jobs(last_night,priority DESC,ready_since_ms,id)
    WHERE state IN ('l2','review');
CREATE INDEX graph_all_priority ON relationship_jobs(last_night,priority DESC,ready_since_ms,id)
    WHERE state IN ('l1','l2','review');
