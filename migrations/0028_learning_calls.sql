-- Only aggregate reservations survive a worker restart. Never store prompts or account details.
CREATE TABLE learning_daily_calls (
    day TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('intake','links','knowledge','review')),
    calls INTEGER NOT NULL CHECK(calls>=0),
    fallbacks INTEGER NOT NULL CHECK(fallbacks>=0 AND fallbacks<=calls),
    PRIMARY KEY(day,kind)
) WITHOUT ROWID;
