-- One cursor per vault. No extra copy of a claim or its private originals.
ALTER TABLE relationship_discovery ADD COLUMN audit_cursor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE relationship_discovery ADD COLUMN audit_through INTEGER NOT NULL DEFAULT 0;
ALTER TABLE relationship_discovery ADD COLUMN audit_at_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE relationship_discovery ADD COLUMN audit_checked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE relationship_discovery ADD COLUMN audit_nominated INTEGER NOT NULL DEFAULT 0;
