-- The database as version 0.2.0 of the app created it. Do not change it: people have such files.
CREATE TABLE targets (
    id           INTEGER PRIMARY KEY,
    role         TEXT NOT NULL,
    name         TEXT NOT NULL,
    address      TEXT NOT NULL,
    via_ttl      INTEGER,
    answers_ping INTEGER NOT NULL,
    position     INTEGER NOT NULL,
    active       INTEGER NOT NULL
);
INSERT INTO targets VALUES (1, 'dns', 'DNS', '0.0.0.0', NULL, 1, 0, 0);

-- Times are Unix milliseconds (UTC). rtt_us is NULL when the packet was lost.
CREATE TABLE samples (
    ts     INTEGER NOT NULL,
    target INTEGER NOT NULL,
    rtt_us INTEGER,
    cause  INTEGER,
    large  INTEGER NOT NULL,
    PRIMARY KEY (ts, target)
) WITHOUT ROWID;

-- minute counts from the Unix epoch. sent and lost include the long packets.
CREATE TABLE minutes (
    minute     INTEGER NOT NULL,
    target     INTEGER NOT NULL,
    sent       INTEGER NOT NULL,
    lost       INTEGER NOT NULL,
    large_sent INTEGER NOT NULL,
    large_lost INTEGER NOT NULL,
    min_us     INTEGER,
    avg_us     INTEGER,
    p50_us     INTEGER,
    p95_us     INTEGER,
    max_us     INTEGER,
    jitter_us  INTEGER,
    PRIMARY KEY (minute, target)
) WITHOUT ROWID;

CREATE TABLE gaps (
    id     INTEGER PRIMARY KEY,
    start  INTEGER NOT NULL,
    end    INTEGER NOT NULL,
    reason TEXT NOT NULL
);
CREATE INDEX gaps_by_end ON gaps (end);

CREATE TABLE incidents (
    id         INTEGER PRIMARY KEY,
    start      INTEGER NOT NULL,
    end        INTEGER,
    kind       TEXT NOT NULL,
    segments   TEXT NOT NULL,
    level      TEXT NOT NULL,
    confidence REAL NOT NULL,
    loss_pct   REAL NOT NULL,
    added_ms   REAL NOT NULL,
    hint       TEXT
);
CREATE INDEX incidents_by_start ON incidents (start);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
PRAGMA user_version = 1;
