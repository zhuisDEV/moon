-- Earlier review receipts did not retain an exact mapping to their effects.
-- NULL explicitly preserves that uncertainty for revisions already on disk.
ALTER TABLE weekly_category_revisions ADD COLUMN review_batch_id INTEGER REFERENCES weekly_batches(id);
ALTER TABLE weekly_topic_revisions ADD COLUMN review_batch_id INTEGER REFERENCES weekly_batches(id);
CREATE INDEX weekly_category_review_batch ON weekly_category_revisions(review_batch_id) WHERE review_batch_id IS NOT NULL;
CREATE INDEX weekly_topic_review_batch ON weekly_topic_revisions(review_batch_id) WHERE review_batch_id IS NOT NULL;
-- Retain only a count when an effect is purged, so an export can suppress a
-- multi-effect receipt without retaining the erased revision's identity.
ALTER TABLE weekly_batches ADD COLUMN audit_effect_count INTEGER CHECK(audit_effect_count>0);
