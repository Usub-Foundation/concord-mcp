-- concord-agent also starts a model when something waits for its person (proposals to answer,
-- work to review, messages) and, for the namespace's planner, when the plan has run dry.
-- Such runs have no task.
ALTER TABLE agent_runs ALTER COLUMN task_id DROP NOT NULL;
-- 'task', 'attention' or 'plan'.
ALTER TABLE agent_runs ADD COLUMN kind TEXT NOT NULL DEFAULT 'task';
-- Attention runs: what they were started for ("neg:N-3:2", "review:T-9:4", "msg:812").
ALTER TABLE agent_runs ADD COLUMN items JSONB NOT NULL DEFAULT '[]';
-- Plan runs: the namespace's event sequence when the run ended (later events can start the next).
ALTER TABLE agent_runs ADD COLUMN seq_end BIGINT;
CREATE INDEX agent_runs_kind ON agent_runs (namespace_id, kind, started_at) WHERE kind <> 'task';
CREATE INDEX agent_runs_agent_day ON agent_runs (principal_id, agent_id, started_at);

-- How the models in a namespace work on their own: who plans when the plan runs dry, and a
-- switch that stops every model from being started here.
CREATE TABLE team_settings (
    namespace_id  TEXT PRIMARY KEY REFERENCES namespaces (id) ON DELETE CASCADE,
    planner       TEXT,
    agents_paused BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at    TIMESTAMPTZ NOT NULL
);
