-- Reconstruct the schema-24 weekly ledger as an optional upgrade fixture.
DROP INDEX weekly_category_review_batch;
DROP INDEX weekly_topic_review_batch;
ALTER TABLE weekly_category_revisions DROP COLUMN review_batch_id;
ALTER TABLE weekly_topic_revisions DROP COLUMN review_batch_id;
ALTER TABLE weekly_batches DROP COLUMN audit_effect_count;
DELETE FROM schema_migrations WHERE version=25;
PRAGMA user_version=24;
