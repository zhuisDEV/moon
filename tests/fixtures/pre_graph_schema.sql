-- Reconstruct schema 25 for migration and rollback fixtures.
DROP TABLE learning_daily_calls;
DELETE FROM schema_migrations WHERE version=28;
PRAGMA user_version=27;
-- End of schema 27 fixture.
ALTER TABLE relationship_discovery DROP COLUMN audit_cursor;
ALTER TABLE relationship_discovery DROP COLUMN audit_through;
ALTER TABLE relationship_discovery DROP COLUMN audit_at_ms;
ALTER TABLE relationship_discovery DROP COLUMN audit_checked;
ALTER TABLE relationship_discovery DROP COLUMN audit_nominated;
DELETE FROM schema_migrations WHERE version=27;
PRAGMA user_version=26;
-- End of schema 26 fixture.
DROP TRIGGER graph_superseded;
DROP INDEX graph_supersessions;
DROP TRIGGER graph_added;
DROP TRIGGER graph_changed;
DROP TRIGGER graph_source_generation;
DROP TRIGGER graph_forget_terms;
DROP TABLE relationship_pending;
DROP TABLE relationship_terms;
DROP INDEX graph_priority;
DROP INDEX graph_oldest;
DROP INDEX graph_night_priority;
DROP INDEX graph_all_priority;
ALTER TABLE relationship_jobs DROP COLUMN priority;
ALTER TABLE relationship_discovery DROP COLUMN l1_claims;
ALTER TABLE relationship_discovery_windows DROP COLUMN indexed_revision;
DELETE FROM schema_migrations WHERE version=26;
PRAGMA user_version=25;
