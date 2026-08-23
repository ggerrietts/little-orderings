# Production Ops Cheat Sheet — todo.gerrietts.net

Day-2 operations reference. For initial server provisioning and the full architecture
rationale, see `docs/deployment-brief.md` instead — this doc assumes the server is
already up and running.

All commands below run **from your local machine**, driving the server over SSH via
`deploy/admin.sh` — never `docker context` (see `deployment-brief.md` §11 for why).

---

## Quick facts

| | |
|---|---|
| Host | `todo.gerrietts.net` (Hetzner CX23, Ubuntu 24.04, Helsinki) |
| SSH target | `deploy@todo.gerrietts.net` (override with `DEPLOY_USER`/`DEPLOY_HOST`) |
| Remote deploy dir | `~/little-orderings` (override with `REMOTE_DIR`) |
| Image | `ghcr.io/ggerrietts/little-orderings` — public, no login needed |
| Data on server | `${DATA_ROOT}/little-orderings/{app-data,caddy-data,caddy-config}`, default `DATA_ROOT=/mnt/HC_Volume_106548799` |
| Services | `app` (Axum, internal port 3000, no host port published) + `caddy` (80/443, TLS) |
| Build | Off-box only — GitHub Actions on every push to `main`. **The server never builds anything.** |

---

## Deploy a new version

1. Push to `main` (or trigger manually: `gh run list --workflow=build-and-push.yml`,
   `gh workflow run build-and-push.yml`). Wait for the build to finish — it pushes
   `ghcr.io/ggerrietts/little-orderings:latest` and `:<git-sha>`.
2. Pull and restart on the server:
   ```bash
   deploy/admin.sh restart
   ```
   This is just `docker compose -f docker-compose.yml pull && ... up -d` over SSH —
   it does **not** rebuild anything, ever (`docker-compose.prod.yml` has no `build:` key).

If you changed `docker-compose.prod.yml`, `Caddyfile`, or `.env.example`, sync them
first:
```bash
deploy/admin.sh sync       # scp's compose file (renamed to docker-compose.yml), Caddyfile, .env.example
deploy/admin.sh restart
```
`sync` never touches the server's real `.env` — it only warns if one doesn't exist yet.

## Rollback

Images are tagged by git SHA as well as `latest`. Roll back without rebuilding:
```bash
ssh deploy@todo.gerrietts.net
cd little-orderings
IMAGE_TAG=<previous-sha> docker compose -f docker-compose.yml up -d
```
Find the previous SHA with `gh run list --workflow=build-and-push.yml` or `git log --oneline`.

## User management

```bash
deploy/admin.sh add-user <username> <email> <password>
deploy/admin.sh set-password <username> <new-password>
```

`list` and `delete` aren't wrapped by `admin.sh` — run them directly, following the
same pattern (never `init-user`, which silently no-ops any appended command):
```bash
ssh deploy@todo.gerrietts.net "cd little-orderings && docker compose -f docker-compose.yml run --rm app ./little-orderings user list"
ssh deploy@todo.gerrietts.net "cd little-orderings && docker compose -f docker-compose.yml run --rm app ./little-orderings user delete <username>"
```

## Logs & health

```bash
ssh deploy@todo.gerrietts.net "cd little-orderings && docker compose -f docker-compose.yml logs -f app"
ssh deploy@todo.gerrietts.net "cd little-orderings && docker compose -f docker-compose.yml ps"
curl -s https://todo.gerrietts.net/health   # returns "ok" — note: does NOT check the DB pool, see deployment-brief.md §8
```
Logs are capped at `max-size: 10m, max-file: 3` (json-file driver) on both `app` and `caddy` — no separate log rotation setup needed.

## Secrets

`.env` lives only on the server (`~/little-orderings/.env`, `chmod 600`), populated
from the local gitignored `deploy/prod.env` via:
```bash
deploy/admin.sh push-env
```
Kept deliberately separate from `sync` — overwriting live secrets is a bigger deal
than overwriting the compose file.

**Rotating `SESSION_SECRET`:** generate a new one **on the server**, not locally:
```bash
ssh deploy@todo.gerrietts.net "openssl rand -base64 32"
```
Put it in `.env` on the server directly (or update your local `deploy/prod.env` copy
and re-run `push-env`), then `deploy/admin.sh restart`. This invalidates all existing
sessions — everyone gets logged out.

**`VAPID_PUBLIC_KEY`/`VAPID_PRIVATE_KEY` — the one exception to "generate on the
server."** The public half is baked into the frontend bundle at *build* time
(`frontend/src/config.ts`), so it must be generated locally:
1. `cargo run -- vapid generate`
2. Commit `VAPID_PUBLIC_KEY` into `frontend/src/config.ts`, push to `main`, wait for
   the image rebuild (`deploy/admin.sh restart` only pulls — it won't pick up the new
   key until the rebuilt image exists in GHCR).
3. Put both lines into `deploy/prod.env`, run `deploy/admin.sh push-env`.
4. `deploy/admin.sh restart`.

Regenerating one half without the other breaks push delivery — always rotate the pair together.

## Backups

Not yet automated (see `deployment-brief.md` §10/Open decisions — destination still
undecided). **The `app` container's runtime image does not include the `sqlite3` CLI**
(only `libsqlite3-0`, the shared library) — `docker compose exec app sqlite3 ...` will
fail. `app-data` is bind-mounted, though, so the database file is directly reachable
from the host filesystem without going through the container at all:
```bash
ssh deploy@todo.gerrietts.net "which sqlite3" || ssh root@todo.gerrietts.net "apt-get install -y sqlite3"   # one-time; deploy has no sudo, root login is still enabled (see below)
ssh deploy@todo.gerrietts.net "sqlite3 \${DATA_ROOT:-/mnt/HC_Volume_106548799}/little-orderings/app-data/todo.db \"VACUUM INTO '/tmp/todo-\$(date +%F).db'\""
```
**Never** a raw `cp` of the live `.db` file — it isn't safe against a database using WAL;
`VACUUM INTO` is. Until an automated job exists, take a manual backup before anything
risky (secret rotation, image rollback, schema-changing deploys), then `scp` the
resulting file off the box:
```bash
scp deploy@todo.gerrietts.net:/tmp/todo-<date>.db ./
```
Verify a restore actually works before you need it for real.

## Server access

```bash
ssh deploy@todo.gerrietts.net
```
The `deploy` user is in the `docker` group (root-equivalent for Docker socket access)
and shares root's SSH `authorized_keys`. Root SSH login is still enabled (deliberate,
to avoid lockout risk) — disabling it is an open decision in `deployment-brief.md`.

---

## First-time setup (not day-2 — pointer only)

If the server isn't provisioned yet, see `deployment-brief.md` §11's numbered list,
starting from "run `deploy/provision-server.sh` against the real server." Everything
above this section assumes that's already done.
