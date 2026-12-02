-- Which tool a model works in (claude-code, codex, gemini, ...) and which model it runs.
ALTER TABLE agents ADD COLUMN tool TEXT NOT NULL DEFAULT '';
ALTER TABLE agents ADD COLUMN model TEXT NOT NULL DEFAULT '';

-- A person's rules for taking new work without a click. namespace '*' is the default for
-- every namespace; a row for one namespace replaces it there.
CREATE TABLE autotake_rules (
    principal_id TEXT NOT NULL REFERENCES principals (id) ON DELETE CASCADE,
    namespace    TEXT NOT NULL,
    enabled      BOOLEAN NOT NULL DEFAULT FALSE,
    -- Which work: "assigned" (tasks given to me), "my_areas" (open tasks in areas I own),
    -- "shared" (open tasks without an area), "proposals" (accept tasks filed into my areas).
    sources      JSONB NOT NULL DEFAULT '["assigned", "my_areas"]',
    -- Task kinds to take; empty = any.
    kinds        JSONB NOT NULL DEFAULT '[]',
    -- Take tasks of this priority or more urgent (p0 is the most urgent).
    min_priority TEXT NOT NULL DEFAULT 'p3' CHECK (min_priority IN ('p0', 'p1', 'p2', 'p3')),
    -- Which model gets the work: '' = the coordinating model (first online by priority).
    target       TEXT NOT NULL DEFAULT '',
    -- Never hold more than this many active tasks through the rule.
    max_active   INT NOT NULL DEFAULT 2 CHECK (max_active BETWEEN 1 AND 20),
    updated_at   TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (principal_id, namespace)
);

-- Someone said "not for me": the task went back to the pool and is not offered to them again.
CREATE TABLE task_declines (
    namespace_id TEXT NOT NULL,
    task_id      TEXT NOT NULL,
    principal_id TEXT NOT NULL,
    note         TEXT NOT NULL DEFAULT '',
    declined_at  TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (namespace_id, task_id, principal_id),
    FOREIGN KEY (namespace_id, task_id) REFERENCES tasks (namespace_id, id) ON DELETE CASCADE
);

-- Runs started by `concord-agent run` on a person's machine: one row per launch of the
-- model's tool for a task. A run is live while its heartbeat is fresh.
CREATE TABLE agent_runs (
    id           BIGSERIAL PRIMARY KEY,
    namespace_id TEXT NOT NULL,
    task_id      TEXT NOT NULL,
    principal_id TEXT NOT NULL,
    agent_id     TEXT NOT NULL,
    host         TEXT NOT NULL DEFAULT '',
    started_at   TIMESTAMPTZ NOT NULL,
    heartbeat_at TIMESTAMPTZ NOT NULL,
    finished_at  TIMESTAMPTZ,
    exit_code    INT,
    detail       TEXT NOT NULL DEFAULT '',
    FOREIGN KEY (namespace_id, task_id) REFERENCES tasks (namespace_id, id) ON DELETE CASCADE,
    FOREIGN KEY (principal_id, agent_id) REFERENCES agents (principal_id, id) ON DELETE CASCADE
);
CREATE INDEX agent_runs_task ON agent_runs (namespace_id, task_id, started_at);
CREATE INDEX agent_runs_live ON agent_runs (principal_id, agent_id) WHERE finished_at IS NULL;
