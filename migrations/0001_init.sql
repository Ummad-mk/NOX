-- NOX schema v1 (spec Section 2.7 DDL). Forward-only migrations.

-- schema_meta created by migrate() (schema_version, created_at)

CREATE TABLE events (                       -- AUTHORITATIVE. append-only. never UPDATE/DELETE.
  seq        INTEGER PRIMARY KEY AUTOINCREMENT,
  v          INTEGER NOT NULL,
  run_id     INTEGER NOT NULL,
  ts         TEXT    NOT NULL,
  kind       TEXT    NOT NULL,
  task_id    TEXT,
  attempt    INTEGER,
  candidate  INTEGER,
  payload    TEXT    NOT NULL               -- JSON
);
CREATE INDEX idx_events_run_seq  ON events(run_id, seq);
CREATE INDEX idx_events_task     ON events(run_id, task_id, seq);
CREATE INDEX idx_events_kind     ON events(kind, seq);

CREATE TABLE snapshots (
  run_id INTEGER NOT NULL, seq INTEGER NOT NULL, state_json TEXT NOT NULL,
  created_at TEXT NOT NULL, PRIMARY KEY (run_id, seq)
);

CREATE TABLE artifacts (                    -- index of content-addressed blobs
  hash TEXT PRIMARY KEY, size INTEGER NOT NULL, kind TEXT NOT NULL,
  created_at TEXT NOT NULL, last_used_at TEXT NOT NULL, pinned INTEGER NOT NULL DEFAULT 0
);

-- PROJECTIONS (derived from events; may be dropped and rebuilt by `nox rebuild-projections`)
CREATE TABLE runs (
  run_id INTEGER PRIMARY KEY, goal TEXT, status TEXT, created_at TEXT, finished_at TEXT,
  design_artifact TEXT, plan_artifact TEXT, integration_branch TEXT, config_hash TEXT
);
CREATE TABLE tasks (
  run_id INTEGER, task_id TEXT, parent_id TEXT, title TEXT, kind TEXT, status TEXT,
  card_artifact TEXT, group_id TEXT, level INTEGER, model_id TEXT, rung INTEGER DEFAULT 0,
  attempts_counted INTEGER DEFAULT 0, content_hash TEXT, updated_seq INTEGER,
  PRIMARY KEY (run_id, task_id)
);
CREATE TABLE task_edges (
  run_id INTEGER, task_id TEXT, other_id TEXT, kind TEXT CHECK (kind IN ('depends_on','conflicts_with')),
  PRIMARY KEY (run_id, task_id, other_id, kind)
);
CREATE TABLE attempts (
  run_id INTEGER, task_id TEXT, attempt INTEGER, candidate INTEGER, model_id TEXT, level INTEGER,
  status TEXT, failure_class TEXT, error_sig TEXT, base_commit TEXT, branch TEXT,
  prompt_artifact TEXT, output_artifact TEXT, diff_artifact TEXT,
  started_at TEXT, finished_at TEXT, tokens_in INTEGER, tokens_out INTEGER,
  PRIMARY KEY (run_id, task_id, attempt, candidate)
);
CREATE TABLE checks (
  run_id INTEGER, task_id TEXT, attempt INTEGER, candidate INTEGER, check_id TEXT, phase TEXT,
  status TEXT, duration_ms INTEGER, output_artifact TEXT,
  PRIMARY KEY (run_id, task_id, attempt, candidate, check_id, phase)
);
CREATE TABLE merge_queue (
  run_id INTEGER, task_id TEXT, attempt INTEGER, candidate INTEGER, branch TEXT,
  base_commit TEXT, status TEXT, enqueued_seq INTEGER, reason TEXT,
  PRIMARY KEY (run_id, task_id, attempt, candidate)
);
CREATE TABLE merges (                       -- history of integration head movements
  run_id INTEGER, idx INTEGER, task_id TEXT, old_head TEXT, new_head TEXT, branch TEXT,
  checkpoint INTEGER DEFAULT 0, PRIMARY KEY (run_id, idx)
);
CREATE TABLE models (
  model_id TEXT PRIMARY KEY, profile_json TEXT NOT NULL, calibrated_at TEXT
);
CREATE TABLE router_stats (
  model_id TEXT, task_kind TEXT, level INTEGER,
  attempts INTEGER DEFAULT 0, passes INTEGER DEFAULT 0,
  total_ms INTEGER DEFAULT 0, total_tokens INTEGER DEFAULT 0,
  PRIMARY KEY (model_id, task_kind, level)
);
CREATE TABLE lessons (
  id INTEGER PRIMARY KEY, signature TEXT NOT NULL, normalized_error TEXT NOT NULL,
  tags TEXT NOT NULL, symptom TEXT, tried TEXT, fix TEXT NOT NULL,
  success_count INTEGER DEFAULT 0, fail_count INTEGER DEFAULT 0, seen_count INTEGER DEFAULT 1,
  last_confirmed TEXT, env_json TEXT, created_at TEXT
);
CREATE INDEX idx_lessons_sig ON lessons(signature);
CREATE VIRTUAL TABLE lessons_fts USING fts5(
  normalized_error, tags, symptom, fix, content='lessons', content_rowid='id'
);   -- F2 VERIFIED (rusqlite bundled + FTS5). Keep in sync with triggers (INSERT/UPDATE/DELETE on lessons).
CREATE TABLE resource_samples (ts TEXT, free_ram_mb INTEGER, cpu_load_pct REAL, detail_json TEXT);

-- FTS5 external-content sync triggers
CREATE TRIGGER lessons_ai AFTER INSERT ON lessons BEGIN
  INSERT INTO lessons_fts(rowid, normalized_error, tags, symptom, fix)
  VALUES (new.id, new.normalized_error, new.tags, new.symptom, new.fix);
END;
CREATE TRIGGER lessons_ad AFTER DELETE ON lessons BEGIN
  INSERT INTO lessons_fts(lessons_fts, rowid, normalized_error, tags, symptom, fix)
  VALUES ('delete', old.id, old.normalized_error, old.tags, old.symptom, old.fix);
END;
CREATE TRIGGER lessons_au AFTER UPDATE ON lessons BEGIN
  INSERT INTO lessons_fts(lessons_fts, rowid, normalized_error, tags, symptom, fix)
  VALUES ('delete', old.id, old.normalized_error, old.tags, old.symptom, old.fix);
  INSERT INTO lessons_fts(rowid, normalized_error, tags, symptom, fix)
  VALUES (new.id, new.normalized_error, new.tags, new.symptom, new.fix);
END;


