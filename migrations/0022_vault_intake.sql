-- Keep opaque agent-facing identifiers separate from shared sequential row IDs.
-- The existing memory heads, documents and citations own the actual content.
CREATE TABLE vault_write_revisions (
    document_id INTEGER PRIMARY KEY REFERENCES memory_items(document_id) ON DELETE RESTRICT,
    record_nonce TEXT NOT NULL,
    revision_nonce TEXT NOT NULL UNIQUE
);
CREATE INDEX vault_write_revision_history ON vault_write_revisions(record_nonce,document_id);
CREATE TABLE vault_write_receipts (
    evidence_id INTEGER PRIMARY KEY REFERENCES evidence_admissions(evidence_id) ON DELETE RESTRICT,
    request_hash TEXT NOT NULL,
    document_id INTEGER NOT NULL REFERENCES vault_write_revisions(document_id) ON DELETE RESTRICT,
    citation_nonce TEXT NOT NULL UNIQUE,
    citation_id INTEGER NOT NULL REFERENCES memory_citations(id) ON DELETE RESTRICT
);

-- A job belongs to the immutable evidence. Pre-upgrade turns may already have
-- been distilled and have no authoritative L1 receipt, so are never backfilled.
CREATE TABLE l1_intake_jobs (
    evidence_id INTEGER PRIMARY KEY REFERENCES evidence_sessions(id) ON DELETE RESTRICT,
    status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','leased','committed','reconciled')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts>=0),
    available_at_ms INTEGER NOT NULL,
    lease_token TEXT,
    result_hash TEXT,
    CHECK((status IN ('leased','committed'))=(lease_token IS NOT NULL)),
    CHECK((status='committed')=(result_hash IS NOT NULL))
);
CREATE INDEX l1_intake_available ON l1_intake_jobs(available_at_ms,evidence_id)
    WHERE status IN ('pending','leased');
CREATE TRIGGER l1_requires_admitted_user BEFORE INSERT ON l1_intake_jobs
WHEN NOT EXISTS (
    SELECT 1 FROM evidence_sessions e JOIN documents d ON d.id=e.document_id
    JOIN evidence_admissions b ON b.evidence_id=e.id
    JOIN privacy_admissions a ON a.admission_key=b.admission_key
    WHERE e.id=NEW.evidence_id AND d.active=1 AND e.redactions=0
      AND a.sender_kind='human' AND a.sender IS NOT NULL AND a.owners_json IS NOT NULL
      AND substr(d.body,1,6)='User:'||char(10) AND length(d.body)>6
)
BEGIN SELECT RAISE(ABORT,'L1 intake requires admitted user evidence'); END;

-- Persist exclusive handling before any model call. Its existence cannot be
-- inferred from an agent's later tool call, which may never finish.
CREATE TABLE vault_explicit_intake (
    evidence_id INTEGER PRIMARY KEY REFERENCES evidence_admissions(evidence_id) ON DELETE RESTRICT
);
