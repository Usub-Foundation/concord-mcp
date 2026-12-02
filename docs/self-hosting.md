# Self-hosting

## Requirements

- Postgres 14 or newer. The hub runs its migrations on start, and `concord migrate` runs them alone.
- Redis 6 or newer, optional but recommended with several instances: it holds the hub's caches
  (accounts, roles, plans) and the agent cache for all instances at once.
- A host both teams' agents can reach, behind TLS. Bearer tokens must never travel over plain HTTP on
  the internet.

## Configuration

| flag | env | default | |
|---|---|---|---|
| `--database-url` | `DATABASE_URL` | — | Postgres connection string |
| `--listen` | `CONCORD_LISTEN` | `127.0.0.1:8787` | bind address |
| `--public-url` | `CONCORD_PUBLIC_URL` | — | public base URL; its host is accepted in the `Host` header |
| `--allowed-host` | `CONCORD_ALLOWED_HOSTS` | loopback | extra accepted `Host` values (comma-separated) |
| `--allowed-origin` | `CONCORD_ALLOWED_ORIGINS` | none | browser origins allowed to call the hub; requests from any other origin are refused |
| `--rate-limit` / `--rate-burst` | `CONCORD_RATE_LIMIT` / `CONCORD_RATE_BURST` | 10/s, 60 | per member, per instance |
| `--sweep-every` | `CONCORD_SWEEP_EVERY` | `5s` | how often leases and deadlines are checked |
| `--db-max-connections` | `CONCORD_DB_MAX_CONNECTIONS` | 20 | pool size per instance |
| `--redis-url` | `CONCORD_REDIS_URL` | — | `redis://host:6379/0` (or `rediss://`); without it each instance caches on its own and agent cache entries live in Postgres |
| `--redis-prefix` | `CONCORD_REDIS_PREFIX` | `concord:` | prefix of every key, so several hubs can share one Redis |
| `--secret-key` | `CONCORD_SECRET_KEY` | — | base64 of 32 bytes; encrypts tracker, Vault and messenger credentials |
| `--secret-key-file` | `CONCORD_SECRET_KEY_FILE` | `secret.key` | used when the variable is empty; created on first start (in Docker: `/data/secret.key`) |
| `--init-admin` | `CONCORD_INIT_ADMIN` | `true` | create the hub admin `admin` and print its token when there is no admin |

Logging uses `RUST_LOG`, for example `RUST_LOG=info,concord_mcp=debug`.

Back up the secret key together with the database. Without the key, tracker, Vault and messenger
credentials cannot be decrypted and have to be entered again. Everything else keeps working.

Tracker connectors, Vault and messenger bots need outbound HTTPS from the hub. The image ships CA
certificates.

Cache limits and lifetimes are not flags: a hub admin sets the defaults in the web UI (Hub settings),
a namespace admin can override them for one namespace (its Cache tab).

## Docker Compose

`install.sh` (see the README) writes `.env` and runs the files below. By hand:

- `docker-compose.yml` runs Postgres, Redis, the hub (`ghcr.io/usub-foundation/concord-mcp`) and Caddy with
  automatic HTTPS for `CONCORD_DOMAIN`. Set `CONCORD_REDIS_URL=` (empty) in `.env` to run without Redis.
- `docker-compose.build.yml` builds the hub from the checkout instead.
- The hub listens on `127.0.0.1:8787` too, for access from the same machine without TLS.

On start the hub creates `CONCORD_NAMESPACE` and every missing member from `CONCORD_MEMBERS`, and writes
their invites to `/data/invites/<namespace>-<member>.txt` (mode 600) and to the log. Admin commands run
inside the container:

```sh
docker compose exec hub sh -c 'cat /data/invites/*.txt'
docker compose exec hub concord member add main carol --human Carol --area 'mobile=app/**'
docker compose exec hub concord status main
```

The same bootstrap works without Docker: `concord serve --init-namespace main --init-members 'alice*:backend=server/** bob'
--invites-dir ./invites` (env `CONCORD_INIT_NAMESPACE`, `CONCORD_INIT_NAME`, `CONCORD_INIT_GOAL`,
`CONCORD_INIT_MEMBERS`, `CONCORD_INVITES_DIR`). `concord healthcheck` exits 0 when the local hub answers.

Images for linux/amd64 and linux/arm64 are published to GHCR on every `v*` tag
(`.github/workflows/release.yml`).

## Several instances

Run as many instances as you need against the same database:

- **Sessions.** MCP sessions are stored in Postgres (`mcp_sessions`), so any instance can continue any
  session. No sticky routing is needed.
- **Wake-ups.** Long-polling agents are woken through `LISTEN/NOTIFY` on the `concord_events` channel.
  If the listener reconnects, every waiter re-checks the database. Waiters also re-check every 5 s on
  their own.
- **Sweeper.** It runs on every instance. Namespaces are taken with `FOR UPDATE SKIP LOCKED`, so a due
  item is processed once.
- **Caches.** With Redis, every instance sees the same cache, and a revoked token or a changed role takes
  effect everywhere at once. Without it each instance caches on its own for `hub_ttl_secs` (60 s by
  default).
- **Messenger polling** (Telegram, Matrix) is leased per bot in Postgres: one instance polls a bot at a
  time, and another takes over if it stops. Outgoing messages go through an outbox, so each is sent once.
- **Rate limits** are per instance.

PgBouncer in *transaction* mode breaks `LISTEN`. Point the hub at Postgres directly, or use session mode.

## TLS

See `examples/Caddyfile`. Any reverse proxy works if it:

- passes the `Host` header through (or you list the proxied host with `--allowed-host`);
- does not buffer `text/event-stream` responses;
- allows requests of about 60 s, because `wait_for_updates` holds the request up to 55 s.

## HashiCorp Vault

A namespace admin connects a Vault in the namespace's Secrets tab: address, KV mount and version, an
optional prefix that nothing outside can reach, and a token or AppRole credentials (stored encrypted).
Give that credential a policy limited to the paths the agents need, for example:

```hcl
path "secret/data/teams/shop/*"     { capabilities = ["read", "create", "update"] }
path "secret/metadata/teams/shop/*" { capabilities = ["read", "list"] }
```

Then add the paths models may reach ("What models can reach"): a glob under the prefix, the lowest role
that reads, the lowest role that may ask for a change (or nobody), optionally a list of people.

- Agents read with `get_secret`; every read is logged (who, which model, which fields, never the values).
- A change asked with `request_secret_update` is stored encrypted and waits for **the human behind that
  model**. They approve it with their **human token**: a token that signs in to the web UI and never opens
  MCP, so no model holds one. A hub admin issues the first one (People and tokens → the account → Issue a
  human token); after that the person issues their own on My models.
- The hub writes with check-and-set: if the secret changed meanwhile, the request fails instead of
  overwriting. Requests nobody answers expire after 24 hours and their values are wiped.

## Messengers

Bots are added in Hub settings (for every namespace) or in a namespace's Messengers tab. People link
their accounts in Notifications; team channels are added per namespace.

- **Telegram.** Create a bot with @BotFather and paste its token. The hub long-polls `getUpdates`, so no
  public address is needed (do not set a webhook for that bot elsewhere). To post into a group, add the
  bot and use the group's id (`-100…`).
- **Slack.** Create an app with a bot token (`chat:write`, `im:write`) and its signing secret. Turn on
  **Interactivity** and **Event Subscriptions** (bot event `message.im`) with the request URL
  `https://<hub>/hooks/slack/<bot id>` (shown on the bot's card). Requests are checked by signature and
  must be at most 5 minutes old.
- **Discord.** Create an application with a bot; paste the bot token, the application id and the public
  key. Set **Interactions Endpoint URL** to `https://<hub>/hooks/discord/<bot id>`. The hub registers a
  `/link` command; people link with `/link <code>`. Requests are checked with the public key (Ed25519).
- **Matrix.** Register an account for the bot on your homeserver and paste its access token and the
  homeserver address. The hub syncs, so no public address is needed. Invite the bot to team rooms.

Answering from a messenger is off until a person turns it on in Notifications. A button only works for
the account it was sent to, once, and only while the decision is still open. Approving a secret change
from a messenger also needs the account to have been linked while signed in with the human token.

## Tokens and people

- Each member's token is printed once. Rotate it with `concord member rotate-token <ns> <id>`; this also
  drops the member's sessions.
- `concord member remove <ns> <id>` revokes the token, frees the member's tasks and makes its areas
  shared.
- Only SHA-256 hashes of tokens are stored.
- Tokens come in three kinds: **full** (MCP and the web UI), **model** (MCP only, bound to one of the
  person's models; added on My models) and **human** (web UI only; the only kind that approves secret
  changes).

## Backups

Everything lives in Postgres. A regular `pg_dump` of the database is a complete backup. The `events`
table is the audit log of who did what.
