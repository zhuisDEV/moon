-- Weekly revisions use the existing topic jobs, dependencies and history.
CREATE TABLE weekly_topic_revisions (
    revision_id TEXT PRIMARY KEY REFERENCES topic_revisions(revision_id),
    reason TEXT NOT NULL
);
CREATE TRIGGER weekly_topic_reason_redaction AFTER UPDATE OF redacted ON topic_revisions
WHEN NEW.redacted=1
BEGIN
    DELETE FROM weekly_topic_revisions WHERE revision_id=NEW.revision_id;
END;
