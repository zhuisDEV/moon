-- Only pointers, hashes and byte coordinates survive the model call. Original
-- wording is reloaded under current access rules whenever either side is read.
CREATE TABLE vault_relationships (
    from_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    to_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    from_revision TEXT NOT NULL,
    to_revision TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('supports','related','contradicts','qualifies')),
    basis TEXT NOT NULL CHECK(basis IN ('explicit','inferred')),
    disposition TEXT NOT NULL CHECK(disposition IN ('supported','unresolved')),
    from_reference TEXT NOT NULL,
    from_start INTEGER NOT NULL CHECK(from_start>=0),
    from_end INTEGER NOT NULL CHECK(from_end>from_start),
    to_reference TEXT NOT NULL,
    to_start INTEGER NOT NULL CHECK(to_start>=0),
    to_end INTEGER NOT NULL CHECK(to_end>to_start),
    CHECK(from_id<>to_id),
    CHECK(kind<>'contradicts' OR disposition='unresolved')
);
CREATE UNIQUE INDEX vault_relationship_pair
ON vault_relationships(min(from_id,to_id),max(from_id,to_id));
CREATE INDEX vault_relationship_from ON vault_relationships(from_id);
CREATE INDEX vault_relationship_to ON vault_relationships(to_id);

-- Cheap candidate identities for the bounded background scan. Admission and
-- complete dependency closure are rechecked before modelling, commit and read.
CREATE VIEW relationship_candidates AS
SELECT p.document_id,d.scope FROM memory_publications p JOIN documents d ON d.id=p.document_id WHERE d.active=1
UNION ALL
SELECT h.document_id,h.scope FROM memory_heads h JOIN documents d ON d.id=h.document_id
JOIN speaker_memory_scopes s ON s.scope=h.scope WHERE d.active=1
UNION ALL
SELECT c.document_id,c.scope FROM source_claims c JOIN documents d ON d.id=c.document_id
WHERE d.active=1 AND c.kind<>'generated_statement'
AND NOT EXISTS (SELECT 1 FROM memory_audiences a WHERE a.scope=c.scope)
UNION ALL
SELECT r.document_id,t.scope FROM topic_revisions r JOIN topics t ON t.topic_id=r.topic_id
JOIN documents d ON d.id=r.document_id WHERE d.active=1 AND r.redacted=0
AND NOT EXISTS (SELECT 1 FROM memory_audiences a WHERE a.scope=t.scope);
