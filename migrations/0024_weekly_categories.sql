-- Category revisions retain original locators, not copies of their wording.
CREATE TABLE weekly_categories (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL,
    nomination_hash TEXT,
    revision INTEGER NOT NULL CHECK(revision > 0),
    active INTEGER NOT NULL CHECK(active IN (0,1))
);
CREATE INDEX weekly_categories_scope ON weekly_categories(scope,active,id);
CREATE INDEX weekly_categories_nominate ON weekly_categories(scope,nomination_hash,id) WHERE active=1;

CREATE TABLE weekly_category_revisions (
    category_id TEXT NOT NULL REFERENCES weekly_categories(id),
    revision INTEGER NOT NULL,
    name TEXT,
    lookup TEXT,
    reason TEXT,
    action TEXT NOT NULL CHECK(action IN ('create','rename','merge','split')),
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY(category_id,revision),
    CHECK((name IS NULL)=(reason IS NULL) AND (name IS NULL)=(lookup IS NULL))
);
CREATE INDEX weekly_category_alias ON weekly_category_revisions(lookup,category_id);

-- A split inherits all the parent premises even though each child displays
-- only its own members. Merge and rename carry those dependencies forward.
CREATE TABLE weekly_category_members (
    category_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    endpoint_revision TEXT NOT NULL,
    originals_json TEXT NOT NULL,
    is_member INTEGER NOT NULL CHECK(is_member IN (0,1)),
    PRIMARY KEY(category_id,revision,document_id),
    FOREIGN KEY(category_id,revision) REFERENCES weekly_category_revisions(category_id,revision)
);
CREATE INDEX weekly_category_document ON weekly_category_members(document_id,category_id,revision);

CREATE TABLE weekly_category_origins (
    category_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    source_id TEXT NOT NULL REFERENCES sources(source_id),
    PRIMARY KEY(category_id,revision,source_id),
    FOREIGN KEY(category_id,revision) REFERENCES weekly_category_revisions(category_id,revision)
);
CREATE INDEX weekly_category_source ON weekly_category_origins(source_id,category_id,revision);

-- Successors always get fresh IDs. Consequently all paths move forward in
-- the history, including a split whose children are merged back together.
CREATE TABLE weekly_category_redirects (
    old_id TEXT NOT NULL REFERENCES weekly_categories(id),
    new_id TEXT NOT NULL REFERENCES weekly_categories(id),
    PRIMARY KEY(old_id,new_id),
    CHECK(old_id<>new_id)
);

CREATE TRIGGER weekly_category_clear_nomination AFTER UPDATE OF name ON weekly_category_revisions
WHEN NEW.name IS NULL
BEGIN
    UPDATE weekly_categories SET nomination_hash=NULL WHERE id=NEW.category_id AND revision=NEW.revision;
END;
CREATE TRIGGER weekly_category_forget_source BEFORE UPDATE OF status ON source_lifecycle
WHEN NEW.status='deleted' AND OLD.status<>'deleted'
BEGIN
    UPDATE weekly_category_revisions SET name=NULL,lookup=NULL,reason=NULL
    WHERE (category_id,revision) IN
        (SELECT category_id,revision FROM weekly_category_origins WHERE source_id=NEW.source_id);
END;
CREATE TRIGGER weekly_category_forget_document BEFORE DELETE ON documents
BEGIN
    UPDATE weekly_category_revisions SET name=NULL,lookup=NULL,reason=NULL
    WHERE (category_id,revision) IN
        (SELECT category_id,revision FROM weekly_category_members WHERE document_id=OLD.id);
END;
