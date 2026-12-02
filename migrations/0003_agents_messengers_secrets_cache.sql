-- concord-mcp schema v3: several models per person, human-only tokens, caches, messengers,
-- HashiCorp Vault secrets with human approval, and exporting tasks to trackers.

-- ---------------------------------------------------------------------------------------------
-- Models (agents) of one person. One person may connect several of their own models (one per
-- subscription). The active model with the best (lowest) priority that is online coordinates
-- the person's work: it receives new work and delegates parts of it to the other models.
-- Agents are deactivated, never deleted, so old tokens and events keep pointing somewhere.
CREATE TABLE agents (
    principal_id TEXT NOT NULL REFERENCES principals (id) ON DELETE CASCADE,
    id           TEXT NOT NULL,
    label        TEXT NOT NULL DEFAULT '',
    priority     INT NOT NULL DEFAULT 100,
    active       BOOLEAN NOT NULL DEFAULT TRUE,
    last_seen_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (principal_id, id)
);

-- Per-person settings (coordinator timeout and similar).
ALTER TABLE principals ADD COLUMN settings JSONB NOT NULL DEFAULT '{}';

-- What a token may be used for:
--   full  - MCP and web UI (tokens issued before v3 and tokens people keep for themselves);
--   agent - MCP only, bound to one model of the person; cannot sign in to the web UI;
--   human - web UI only; the only kind of session that may approve secret changes.
ALTER TABLE tokens ADD COLUMN scope TEXT NOT NULL DEFAULT 'full' CHECK (scope IN ('full', 'agent', 'human'));
ALTER TABLE tokens ADD COLUMN agent_id TEXT;
ALTER TABLE tokens ADD CONSTRAINT tokens_agent_fk FOREIGN KEY (principal_id, agent_id) REFERENCES agents (principal_id, id);
ALTER TABLE ui_sessions ADD COLUMN scope TEXT NOT NULL DEFAULT 'full';
ALTER TABLE mcp_sessions ADD COLUMN agent_id TEXT;

-- Which model of the actor wrote an event (so a person's models wake each other up).
ALTER TABLE events ADD COLUMN agent TEXT;

-- Which of the assignee's models holds the task (NULL: the coordinator), and the task it was split from.
ALTER TABLE tasks ADD COLUMN agent TEXT;
ALTER TABLE tasks ADD COLUMN parent TEXT;
CREATE INDEX tasks_parent ON tasks (namespace_id, parent) WHERE parent IS NOT NULL;

-- ---------------------------------------------------------------------------------------------
-- Settings shared by the whole hub (defaults that namespaces may override).
CREATE TABLE hub_settings (
    key        TEXT PRIMARY KEY,
    value      JSONB NOT NULL,
    updated_by TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- Cache settings of one namespace (overrides of the hub defaults).
CREATE TABLE cache_settings (
    namespace_id TEXT PRIMARY KEY REFERENCES namespaces (id) ON DELETE CASCADE,
    settings     JSONB NOT NULL,
    updated_by   TEXT NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL
);

-- Agent cache entries kept in Postgres: entries read often enough (persist_after_hits) are
-- written here so they survive Redis restarts and evictions; without Redis every entry lives here.
-- scope: 'ws' (whole namespace) or 'p:<principal>' (private to one person and their models).
CREATE TABLE cache_entries (
    namespace_id TEXT NOT NULL REFERENCES namespaces (id) ON DELETE CASCADE,
    scope        TEXT NOT NULL,
    key          TEXT NOT NULL,
    value        JSONB NOT NULL,
    hits         BIGINT NOT NULL DEFAULT 0,
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL,
    expires_at   TIMESTAMPTZ,
    PRIMARY KEY (namespace_id, scope, key)
);
CREATE INDEX cache_entries_expires ON cache_entries (expires_at) WHERE expires_at IS NOT NULL;

-- ---------------------------------------------------------------------------------------------
-- Messenger bots: Telegram, Slack, Discord, Matrix. namespace_id NULL = available to the whole
-- hub (managed by hub admins); otherwise owned by one namespace (managed by its admins).
CREATE TABLE messenger_bots (
    id               TEXT PRIMARY KEY,
    namespace_id     TEXT REFERENCES namespaces (id) ON DELETE CASCADE,
    kind             TEXT NOT NULL CHECK (kind IN ('telegram', 'slack', 'discord', 'matrix')),
    name             TEXT NOT NULL,
    config           JSONB NOT NULL,
    -- XChaCha20-Poly1305 sealed JSON with the bot credentials.
    secret_enc       BYTEA NOT NULL,
    secret_hint      TEXT NOT NULL DEFAULT '',
    enabled          BOOLEAN NOT NULL DEFAULT TRUE,
    -- Long-polling bots (Telegram, Matrix): position in the update stream and which hub
    -- instance polls right now (one at a time).
    poll_state       JSONB NOT NULL DEFAULT '{}',
    poll_owner       TEXT,
    poll_lease_until TIMESTAMPTZ,
    last_ok_at       TIMESTAMPTZ,
    last_error       TEXT,
    created_by       TEXT NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL
);

-- A person's messenger account, linked with a one-time code from the web UI.
CREATE TABLE messenger_links (
    id            TEXT PRIMARY KEY,
    principal_id  TEXT NOT NULL REFERENCES principals (id) ON DELETE CASCADE,
    bot_id        TEXT NOT NULL REFERENCES messenger_bots (id) ON DELETE CASCADE,
    external_user TEXT NOT NULL,
    -- Where personal notifications go (direct chat / DM channel / room).
    chat          TEXT NOT NULL,
    display       TEXT NOT NULL DEFAULT '',
    -- Linked with a human token (no model can hold one): this account may approve secret changes.
    human         BOOLEAN NOT NULL DEFAULT FALSE,
    created_at    TIMESTAMPTZ NOT NULL,
    UNIQUE (bot_id, external_user),
    UNIQUE (principal_id, bot_id)
);

CREATE TABLE messenger_link_codes (
    code_hash    TEXT PRIMARY KEY,
    principal_id TEXT NOT NULL REFERENCES principals (id) ON DELETE CASCADE,
    bot_id       TEXT NOT NULL REFERENCES messenger_bots (id) ON DELETE CASCADE,
    human        BOOLEAN NOT NULL DEFAULT FALSE,
    expires_at   TIMESTAMPTZ NOT NULL
);

-- What one person wants to hear about. namespace '*' = default for every namespace.
CREATE TABLE notification_prefs (
    principal_id  TEXT NOT NULL REFERENCES principals (id) ON DELETE CASCADE,
    namespace     TEXT NOT NULL,
    events        JSONB NOT NULL,
    -- Answer from the messenger: buttons (accept, reject, approve...) and replies to messages.
    allow_replies BOOLEAN NOT NULL DEFAULT FALSE,
    muted         BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at    TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (principal_id, namespace)
);

-- The namespace feed posted into a group chat, channel or room.
CREATE TABLE messenger_channels (
    id           TEXT PRIMARY KEY,
    namespace_id TEXT NOT NULL REFERENCES namespaces (id) ON DELETE CASCADE,
    bot_id       TEXT NOT NULL REFERENCES messenger_bots (id) ON DELETE CASCADE,
    chat         TEXT NOT NULL,
    name         TEXT NOT NULL DEFAULT '',
    events       JSONB NOT NULL,
    enabled      BOOLEAN NOT NULL DEFAULT TRUE,
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX messenger_channels_namespace ON messenger_channels (namespace_id);

-- How far the notification dispatcher has read each namespace's event log.
CREATE TABLE notify_cursors (
    namespace_id TEXT PRIMARY KEY REFERENCES namespaces (id) ON DELETE CASCADE,
    seq          BIGINT NOT NULL
);

-- Messages to deliver, with retries. dedup_key keeps one event from being sent twice to one chat.
CREATE TABLE messenger_outbox (
    id              BIGSERIAL PRIMARY KEY,
    bot_id          TEXT NOT NULL REFERENCES messenger_bots (id) ON DELETE CASCADE,
    chat            TEXT NOT NULL,
    principal_id    TEXT,
    namespace_id    TEXT NOT NULL,
    entity          TEXT,
    message         JSONB NOT NULL,
    dedup_key       TEXT NOT NULL UNIQUE,
    attempts        INT NOT NULL DEFAULT 0,
    next_attempt_at TIMESTAMPTZ NOT NULL,
    last_error      TEXT,
    done_at         TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL
);
CREATE INDEX messenger_outbox_due ON messenger_outbox (next_attempt_at) WHERE done_at IS NULL;

-- Sent personal messages: a reply to one of them, or a command typed in reply, finds what it is about.
CREATE TABLE messenger_messages (
    bot_id       TEXT NOT NULL REFERENCES messenger_bots (id) ON DELETE CASCADE,
    chat         TEXT NOT NULL,
    message_id   TEXT NOT NULL,
    principal_id TEXT,
    namespace_id TEXT NOT NULL,
    entity       TEXT,
    -- What a plain-text reply does ({"kind":"comment",...}) and the reply commands
    -- (word -> action id) for messengers without buttons.
    reply        JSONB NOT NULL DEFAULT '{}',
    created_at   TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (bot_id, chat, message_id)
);
CREATE INDEX messenger_messages_created ON messenger_messages (created_at);

-- Buttons. The callback carries only this opaque id; the action runs as `principal_id` and only
-- when the person pressing the button is the linked account of that principal.
CREATE TABLE messenger_actions (
    id           TEXT PRIMARY KEY,
    principal_id TEXT NOT NULL REFERENCES principals (id) ON DELETE CASCADE,
    namespace_id TEXT NOT NULL,
    action       JSONB NOT NULL,
    expires_at   TIMESTAMPTZ NOT NULL,
    used_at      TIMESTAMPTZ
);
CREATE INDEX messenger_actions_expires ON messenger_actions (expires_at);

-- ---------------------------------------------------------------------------------------------
-- HashiCorp Vault connections of a namespace.
CREATE TABLE vaults (
    id           TEXT PRIMARY KEY,
    namespace_id TEXT NOT NULL REFERENCES namespaces (id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    config       JSONB NOT NULL,
    -- Sealed Vault token or AppRole secret_id.
    secret_enc   BYTEA NOT NULL,
    secret_hint  TEXT NOT NULL DEFAULT '',
    enabled      BOOLEAN NOT NULL DEFAULT TRUE,
    last_error   TEXT,
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX vaults_namespace ON vaults (namespace_id);

-- Which secret paths the agents of a namespace may use (globs relative to the vault's prefix).
CREATE TABLE secret_scopes (
    id           TEXT PRIMARY KEY,
    namespace_id TEXT NOT NULL REFERENCES namespaces (id) ON DELETE CASCADE,
    vault_id     TEXT NOT NULL REFERENCES vaults (id) ON DELETE CASCADE,
    path         TEXT NOT NULL,
    -- Minimum role to read, and to ask for an update (an update always needs a human's approval).
    read_role    TEXT NOT NULL DEFAULT 'member' CHECK (read_role IN ('viewer', 'member', 'lead', 'admin')),
    write_role   TEXT NOT NULL DEFAULT 'member' CHECK (write_role IN ('viewer', 'member', 'lead', 'admin', 'nobody')),
    -- Optional allow-list of principals (NULL = everyone with the role).
    principals   JSONB,
    description  TEXT NOT NULL DEFAULT '',
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX secret_scopes_namespace ON secret_scopes (namespace_id);

-- An agent's request to change a secret. The new values are sealed and wiped as soon as the
-- request is applied, rejected or expires. Only the requester's own human may approve it, and
-- only from a human channel (web UI session of a human token, or their linked messenger).
CREATE TABLE secret_requests (
    namespace_id  TEXT NOT NULL REFERENCES namespaces (id) ON DELETE CASCADE,
    id            TEXT NOT NULL,
    vault_id      TEXT NOT NULL REFERENCES vaults (id) ON DELETE CASCADE,
    path          TEXT NOT NULL,
    -- Names of the fields set and removed (never values).
    set_fields    JSONB NOT NULL,
    remove_fields JSONB NOT NULL,
    payload_enc   BYTEA,
    base_version  BIGINT,
    requested_by  TEXT NOT NULL,
    agent         TEXT,
    approver      TEXT NOT NULL,
    rationale     TEXT NOT NULL DEFAULT '',
    -- pending | applied | rejected | expired | failed
    status        TEXT NOT NULL,
    decided_by    TEXT,
    decided_via   TEXT,
    decision_note TEXT,
    result_version BIGINT,
    error         TEXT,
    created_at    TIMESTAMPTZ NOT NULL,
    decided_at    TIMESTAMPTZ,
    expires_at    TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (namespace_id, id)
);
CREATE INDEX secret_requests_pending ON secret_requests (expires_at) WHERE status = 'pending';

-- Who read, listed, asked for, approved or wrote which secret (never the values).
CREATE TABLE secret_audit (
    id           BIGSERIAL PRIMARY KEY,
    namespace_id TEXT NOT NULL REFERENCES namespaces (id) ON DELETE CASCADE,
    at           TIMESTAMPTZ NOT NULL,
    principal_id TEXT NOT NULL,
    agent        TEXT,
    action       TEXT NOT NULL,
    vault_id     TEXT,
    path         TEXT NOT NULL,
    fields       JSONB NOT NULL DEFAULT '[]',
    detail       TEXT NOT NULL DEFAULT ''
);
CREATE INDEX secret_audit_namespace ON secret_audit (namespace_id, id DESC);

-- ---------------------------------------------------------------------------------------------
-- Tracker export: the outbox may now create issues for concord tasks.
ALTER TABLE connector_outbox DROP CONSTRAINT connector_outbox_action_check;
ALTER TABLE connector_outbox ADD CONSTRAINT connector_outbox_action_check
    CHECK (action IN ('comment', 'complete', 'create'));
