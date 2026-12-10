-- Only a new, deliberately enrolled proposal may go to the detached reviewer.
-- Older operator-only jobs retain their original review authority.
CREATE TABLE knowledge_review_jobs (
 job_id TEXT PRIMARY KEY,
 source_job TEXT UNIQUE REFERENCES source_learning_jobs(job_id) ON DELETE CASCADE,
 topic_job TEXT UNIQUE REFERENCES topic_jobs(job_id) ON DELETE CASCADE,
 created_at_ms INTEGER NOT NULL,
 CHECK ((source_job IS NOT NULL) != (topic_job IS NOT NULL)),
 CHECK (job_id=coalesce(source_job,topic_job))
);
CREATE TABLE knowledge_review_attempts (
 job_id TEXT NOT NULL REFERENCES knowledge_review_jobs(job_id) ON DELETE CASCADE,
 occurrence TEXT NOT NULL,
 lease_token TEXT NOT NULL UNIQUE,
 lease_until_ms INTEGER NOT NULL,
 packet_hash TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('leased','accepted','held','ineligible')),
 PRIMARY KEY(job_id,occurrence)
);
CREATE INDEX knowledge_review_night ON knowledge_review_attempts(occurrence);
