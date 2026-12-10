-- Reconstruct schema 22 before exercising a historical migration.
DROP TABLE knowledge_review_attempts;
DROP TABLE knowledge_review_jobs;
DROP TABLE relationship_receipts;
DROP TABLE relationship_night_jobs;
DROP TABLE relationship_nights;
DROP TABLE relationship_jobs;
DROP TABLE relationship_discovery_windows;
DROP TABLE relationship_discovery;
DROP INDEX relationship_scan_anchors;
DROP INDEX relationship_scan_neighbours;
DROP VIEW relationship_candidates;
DROP TABLE vault_relationships;
DELETE FROM schema_migrations WHERE version=23;
PRAGMA user_version=22;
