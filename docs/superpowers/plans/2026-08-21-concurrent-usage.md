# Concurrent Usage Improvements Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let two people use the app at once without stale views, silent lost-update conflicts, or redundant push notifications — built on a fractional-ranking fix to drag-and-drop reordering that makes the rest of this possible.

**Architecture:** Backend: a new `version` column on `projects`/`milestones`/`tasks` enforced via `UPDATE ... WHERE id = ? AND version = ?` (409 on mismatch); `sort_order` switches from contiguous to gapped integers so a normal reorder writes exactly one row and never touches `version`; a `last_seen_at` column on `project_watches`, bumped by polling reads, gates push notifications. Frontend: `ProjectContext` gains a `refreshAll()` used both for periodic/visibility/post-mutation background refresh and for recovering from a 409; existing uncontrolled-input edit components are left untouched but keyed by `version` so a conflict-triggered refetch can force a clean remount.

**Tech Stack:** Rust/Axum/SQLite (sqlx), React 19/Vite/TypeScript, Vitest + React Testing Library.

## Global Constraints

- Background refresh polls every **45 seconds** while the tab is visible (per spec §5).
- Push-notification presence suppression uses a **90 second** (2× the refresh interval) `last_seen_at` recency window (per spec §5).
- Fractional ranks use gaps of **1000** (`RANK_GAP`), starting at 1000 for the first row in a scope (per spec §2).
- A conflict (`409`) always discards the stale client-side draft and refetches — never attempts to merge or replay the rejected edit (per spec §4).
- No new services, no background jobs, no WebSockets — everything here is request/response plus client-side polling (per spec Non-goals).

---

### Task 1: Migration — `version` and `last_seen_at` columns

**Files:**
- Create: `migrations/007_concurrency.sql`

**Interfaces:**
- Produces: `projects.version`, `milestones.version`, `tasks.version` (each `INTEGER NOT NULL DEFAULT 1`); `project_watches.last_seen_at` (`DATETIME`, nullable).

- [ ] **Step 1: Write the migration**

```sql
-- migrations/007_concurrency.sql
-- Optimistic-locking version counters for content edits, and a presence
-- heartbeat column used to suppress push notifications for watchers who
-- are actively viewing a project (see docs/superpowers/specs/2026-08-21-concurrent-usage-design.md).

ALTER TABLE projects ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE milestones ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE tasks ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE project_watches ADD COLUMN last_seen_at DATETIME;
```

- [ ] **Step 2: Run the app once to apply the migration**

Run: `DATABASE_URL=sqlite://./dev.db cargo run -- serve &` then `Ctrl+C` it once you see it start listening (migrations run at startup, in `src/db.rs::init`).
Expected: no migration errors in the log; `sqlite3 dev.db ".schema projects"` shows the new `version` column.

If you don't have a scratch `dev.db` you're willing to touch, instead just run `cargo build` to confirm the SQL parses (`sqlx::migrate!` validates migration file syntax at pool-connect time, not at build time) — the real verification happens in Task 6's test, which runs this migration against a fresh in-memory database.

- [ ] **Step 3: Commit**

```bash
git add migrations/007_concurrency.sql
git commit -m "feat: add optimistic-lock version columns and watch presence column"
```

---

### Task 2: Fractional ranking module

**Files:**
- Create: `src/ranking.rs`
- Modify: `src/main.rs:1-6` (add `mod ranking;` alongside the existing `mod` declarations)

**Interfaces:**
- Produces: `pub const ranking::RANK_GAP: i64 = 1000;` and `pub fn ranking::midpoint_rank(before: Option<i64>, after: Option<i64>) -> Option<i64>`. `None` means "no integer rank fits between these neighbors — the caller must rebalance." Consumed by Tasks 5 and 6.

- [ ] **Step 1: Write the failing tests**

```rust
// src/ranking.rs
pub const RANK_GAP: i64 = 1000;

/// Computes a rank strictly between `before` and `after` (whichever are
/// present), or `None` if no integer fits — the caller must then rebalance
/// the whole scope with fresh, gapped ranks (see `docs/superpowers/specs/2026-08-21-concurrent-usage-design.md` §2).
pub fn midpoint_rank(before: Option<i64>, after: Option<i64>) -> Option<i64> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_scope_starts_at_the_gap() {
        assert_eq!(midpoint_rank(None, None), Some(RANK_GAP));
    }

    #[test]
    fn moving_to_the_front_halves_the_first_rank() {
        assert_eq!(midpoint_rank(None, Some(1000)), Some(500));
    }

    #[test]
    fn moving_to_the_back_adds_a_full_gap() {
        assert_eq!(midpoint_rank(Some(1000), None), Some(2000));
    }

    #[test]
    fn moving_between_two_ranks_takes_the_midpoint() {
        assert_eq!(midpoint_rank(Some(1000), Some(2000)), Some(1500));
    }

    #[test]
    fn adjacent_ranks_have_no_room_and_return_none() {
        assert_eq!(midpoint_rank(Some(1000), Some(1001)), None);
    }

    #[test]
    fn no_room_below_rank_one_returns_none() {
        assert_eq!(midpoint_rank(None, Some(1)), None);
    }

    #[test]
    fn tight_gap_below_rank_two_still_finds_room() {
        assert_eq!(midpoint_rank(None, Some(2)), Some(1));
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test ranking:: -- --nocapture`
Expected: FAIL — `not yet implemented` panic from `todo!()`.

- [ ] **Step 3: Implement `midpoint_rank`**

```rust
pub fn midpoint_rank(before: Option<i64>, after: Option<i64>) -> Option<i64> {
    match (before, after) {
        (None, None) => Some(RANK_GAP),
        (None, Some(a)) => {
            let candidate = a / 2;
            if candidate > 0 && candidate < a { Some(candidate) } else { None }
        }
        (Some(b), None) => Some(b + RANK_GAP),
        (Some(b), Some(a)) => {
            let candidate = b + (a - b) / 2;
            if candidate > b && candidate < a { Some(candidate) } else { None }
        }
    }
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test ranking:: -- --nocapture`
Expected: PASS, all 7 tests.

- [ ] **Step 5: Register the module**

In `src/main.rs`, find the existing `mod` block:

```rust
mod auth;
mod db;
mod error;
mod models;
mod notifications;
mod routes;
```

Change it to:

```rust
mod auth;
mod db;
mod error;
mod models;
mod notifications;
mod ranking;
mod routes;
```

- [ ] **Step 6: Confirm the whole project still builds**

Run: `cargo build`
Expected: builds cleanly (the module isn't consumed by any route yet — that's Tasks 5 and 6).

- [ ] **Step 7: Commit**

```bash
git add src/ranking.rs src/main.rs
git commit -m "feat: add fractional-ranking module for gapped sort_order values"
```

---

### Task 3: `version` field on model structs, `Conflict` error, regenerate frontend types

**Files:**
- Modify: `src/error.rs`
- Modify: `src/models.rs`

**Interfaces:**
- Produces: `AppError::Conflict(String)` → HTTP 409. `Project`, `MilestoneSummary`, `Task` gain `pub version: i64`. `UpdateProjectRequest`, `UpdateMilestoneRequest`, `UpdateTaskRequest` gain `pub version: i64` (required — the caller must always supply the version it last saw). Consumed by Tasks 4-6.
- Regenerates: `frontend/src/types/Project.ts`, `ProjectDetail.ts`, `MilestoneSummary.ts`, `Task.ts`, `TaskWithAssignees.ts` (all gain `version: number`).

- [ ] **Step 1: Add the `Conflict` variant to `AppError`**

In `src/error.rs`, change:

```rust
#[derive(Debug)]
pub enum AppError {
    Unauthorized,
    Forbidden,
    NotFound,
    BadRequest(String),
    Internal(String),
}
```

to:

```rust
#[derive(Debug)]
pub enum AppError {
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict(String),
    BadRequest(String),
    Internal(String),
}
```

Then in the `IntoResponse` impl, add a match arm right after `NotFound`:

```rust
AppError::NotFound => (StatusCode::NOT_FOUND, "Not found".to_string()),
AppError::Conflict(msg) => (StatusCode::CONFLICT, msg),
```

And in the `Display` impl, add:

```rust
AppError::NotFound => write!(f, "Not found"),
AppError::Conflict(msg) => write!(f, "{}", msg),
```

- [ ] **Step 2: Add `version` to the response structs**

In `src/models.rs`, add `version` to `Project` (right after `status`):

```rust
pub struct Project {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub version: i64,
    pub target_date: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}
```

Add `version` to `MilestoneSummary` (right after `sort_order`):

```rust
pub struct MilestoneSummary {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub target_date: Option<String>,
    pub due_date: Option<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub sort_order: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub version: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub task_count: i64,
}
```

Add `version` to `Task` (right after `sort_order`):

```rust
pub struct Task {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub project_id: i64,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub milestone_id: Option<i64>,
    pub title: String,
    pub description: Option<String>,
    pub status: String,
    pub priority: String,
    pub due_date: Option<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub sort_order: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub version: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_by: i64,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}
```

- [ ] **Step 3: Add `version` to the request structs**

```rust
#[derive(Debug, Deserialize)]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    #[serde(default)]
    pub description: Patch<String>,
    #[serde(default)]
    pub target_date: Patch<String>,
    pub status: Option<ProjectStatus>,
    pub version: i64,
}
```

```rust
#[derive(Debug, Deserialize)]
pub struct UpdateMilestoneRequest {
    pub name: Option<String>,
    #[serde(default)]
    pub description: Patch<String>,
    pub status: Option<MilestoneStatus>,
    #[serde(default)]
    pub target_date: Patch<String>,
    #[serde(default)]
    pub due_date: Patch<String>,
    pub version: i64,
}
```

```rust
#[derive(Debug, Deserialize)]
pub struct UpdateTaskRequest {
    pub title: Option<String>,
    #[serde(default)]
    pub description: Patch<String>,
    pub status: Option<TaskStatus>,
    pub priority: Option<TaskPriority>,
    #[serde(default)]
    pub due_date: Patch<String>,
    #[serde(default)]
    pub milestone_id: Patch<i64>,
    pub version: i64,
}
```

- [ ] **Step 4: Confirm it builds (routes won't compile yet — that's expected)**

Run: `cargo build 2>&1 | head -50`
Expected: compile errors in `src/routes/projects.rs`, `milestones.rs`, `tasks.rs` — every `SELECT ...` fetching these structs is now missing a `version` column, and every place constructing `UpdateProjectRequest`/etc. is missing the field. This is expected; Tasks 4-6 fix each route file. Confirm the errors are exactly in those three files and nowhere else.

- [ ] **Step 5: Regenerate the frontend types**

Run: `cargo test export_types`
Expected: PASS. Then check what changed:

Run: `git diff --stat frontend/src/types/`
Expected: `Project.ts`, `ProjectDetail.ts`, `MilestoneSummary.ts`, `Task.ts`, `TaskWithAssignees.ts` each show a small diff adding `version: number`.

- [ ] **Step 6: Commit**

```bash
git add src/error.rs src/models.rs frontend/src/types/
git commit -m "feat: add version field to project/milestone/task models and a 409 Conflict error"
```

Note: the project will not `cargo build` cleanly again until Task 4-6 land — that's fine, each of those tasks is the very next thing to do and fixes one file's worth of the errors from Step 4.

---

### Task 4: `projects.rs` — version-checked updates, presence heartbeat

**Files:**
- Modify: `src/routes/projects.rs`

**Interfaces:**
- Consumes: `AppError::Conflict` (Task 3), `UpdateProjectRequest.version` (Task 3).
- Produces: `PATCH /api/projects/:id` returns `409` on a stale `version`; `GET /api/projects/:id` also bumps `project_watches.last_seen_at` for the caller (consumed by Task 7's presence check).

- [ ] **Step 1: Add `version` to every `Project`-fetching query**

In `create_project`, `get_project`, and `update_project`, every `SELECT id, name, description, status, target_date, created_at, updated_at FROM projects WHERE id = ?` becomes:

```rust
"SELECT id, name, description, status, version, target_date, created_at, updated_at
 FROM projects WHERE id = ?"
```

(Three occurrences — `create_project`'s post-insert fetch, `get_project`'s fetch, `update_project`'s post-update fetch.)

- [ ] **Step 2: Add the version check to `update_project`**

Change:

```rust
let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
    "UPDATE projects SET updated_at = CURRENT_TIMESTAMP",
);
if let Some(ref v) = payload.name {
    qb.push(", name = ").push_bind(v);
}
match &payload.description {
    Patch::Value(v) => { qb.push(", description = ").push_bind(v); }
    Patch::Null => { qb.push(", description = NULL"); }
    Patch::Missing => {}
}
match &payload.target_date {
    Patch::Value(v) => { qb.push(", target_date = ").push_bind(v); }
    Patch::Null => { qb.push(", target_date = NULL"); }
    Patch::Missing => {}
}
if let Some(ref v) = payload.status {
    qb.push(", status = ").push_bind(v.as_str());
}
qb.push(" WHERE id = ").push_bind(project_id);
qb.build().execute(&state.pool).await?;
```

to:

```rust
let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
    "UPDATE projects SET updated_at = CURRENT_TIMESTAMP, version = version + 1",
);
if let Some(ref v) = payload.name {
    qb.push(", name = ").push_bind(v);
}
match &payload.description {
    Patch::Value(v) => { qb.push(", description = ").push_bind(v); }
    Patch::Null => { qb.push(", description = NULL"); }
    Patch::Missing => {}
}
match &payload.target_date {
    Patch::Value(v) => { qb.push(", target_date = ").push_bind(v); }
    Patch::Null => { qb.push(", target_date = NULL"); }
    Patch::Missing => {}
}
if let Some(ref v) = payload.status {
    qb.push(", status = ").push_bind(v.as_str());
}
qb.push(" WHERE id = ").push_bind(project_id);
qb.push(" AND version = ").push_bind(payload.version);
let result = qb.build().execute(&state.pool).await?;
if result.rows_affected() == 0 {
    return Err(AppError::Conflict("This project was changed by someone else".to_string()));
}
```

- [ ] **Step 3: Add the presence heartbeat to `get_project`**

Right after the existing notified_at-clearing query in `get_project`:

```rust
sqlx::query(
    "UPDATE project_watches SET notified_at = NULL
     WHERE project_id = ? AND user_id = ? AND notified_at IS NOT NULL",
)
.bind(project_id)
.bind(user.id)
.execute(&state.pool)
.await?;
```

add:

```rust
// Presence heartbeat: piggybacks on every open/refresh of this page so
// notify_watchers can skip pushing to someone who's clearly still looking
// (see docs/superpowers/specs/2026-08-21-concurrent-usage-design.md §5).
// Unconditional and separate from the notified_at clear above — a no-op,
// not an error, for a user with no project_watches row at all.
sqlx::query(
    "UPDATE project_watches SET last_seen_at = CURRENT_TIMESTAMP
     WHERE project_id = ? AND user_id = ?",
)
.bind(project_id)
.bind(user.id)
.execute(&state.pool)
.await?;
```

- [ ] **Step 4: Build**

Run: `cargo build 2>&1 | grep -A3 "routes/projects.rs"`
Expected: no errors reported against `projects.rs` specifically (errors in `milestones.rs`/`tasks.rs` are expected until Tasks 5-6 land).

- [ ] **Step 5: Commit**

```bash
git add src/routes/projects.rs
git commit -m "feat: version-lock project updates, add watch presence heartbeat to GET /api/projects/:id"
```

---

### Task 5: `milestones.rs` — version-checked updates, fractional reorder

**Files:**
- Modify: `src/routes/milestones.rs`

**Interfaces:**
- Consumes: `ranking::midpoint_rank`, `ranking::RANK_GAP` (Task 2), `AppError::Conflict`, `UpdateMilestoneRequest.version` (Task 3).
- Produces: `PATCH /api/milestones/:id` returns `409` on stale `version`; `PATCH /api/milestones/:id/reorder` writes exactly one row in the common case.

- [ ] **Step 1: Add `version` to the milestone-fetching queries**

In `fetch_milestone` and `list_milestones`, change:

```sql
SELECT m.id, m.name, m.description, m.status, m.target_date, m.due_date, m.sort_order,
       (SELECT COUNT(*) FROM tasks WHERE milestone_id = m.id) as task_count
```

to:

```sql
SELECT m.id, m.name, m.description, m.status, m.target_date, m.due_date, m.sort_order, m.version,
       (SELECT COUNT(*) FROM tasks WHERE milestone_id = m.id) as task_count
```

(Both occurrences — `fetch_milestone`'s single-row query and `list_milestones`'s list query.)

- [ ] **Step 2: Gap the initial `sort_order` in `create_milestone`**

Change:

```rust
let (next_order,): (i64,) = sqlx::query_as(
    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM milestones WHERE project_id = ?",
)
```

to:

```rust
let (next_order,): (i64,) = sqlx::query_as(
    "SELECT COALESCE(MAX(sort_order), 0) + 1000 FROM milestones WHERE project_id = ?",
)
```

- [ ] **Step 3: Add the version check to `update_milestone`**

Change:

```rust
let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
    "UPDATE milestones SET updated_at = CURRENT_TIMESTAMP",
);
```

to:

```rust
let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
    "UPDATE milestones SET updated_at = CURRENT_TIMESTAMP, version = version + 1",
);
```

And change the tail of the same function from:

```rust
qb.push(" WHERE id = ").push_bind(milestone_id);
qb.build().execute(&state.pool).await?;
```

to:

```rust
qb.push(" WHERE id = ").push_bind(milestone_id);
qb.push(" AND version = ").push_bind(payload.version);
let result = qb.build().execute(&state.pool).await?;
if result.rows_affected() == 0 {
    return Err(AppError::Conflict("This milestone was changed by someone else".to_string()));
}
```

- [ ] **Step 4: Rewrite `reorder_milestone` to use fractional ranks**

Add `use std::collections::HashMap;` to the top imports (alongside the existing `use sqlx::QueryBuilder;`).

Replace the body of `reorder_milestone` from the `let mut tx = ...` line through `tx.commit().await?;` — i.e. replace:

```rust
    let mut tx = state.pool.begin().await?;

    // Fetch all milestone IDs in this project (except the one being moved), in current order.
    let mut ids: Vec<i64> = sqlx::query_as(
        "SELECT id FROM milestones WHERE project_id = ? AND id != ? ORDER BY sort_order, id",
    )
    .bind(project_id)
    .bind(milestone_id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|(id,)| id)
    .collect();

    // Splice in the moved milestone at the requested position.
    let pos = (payload.sort_order.max(0) as usize).min(ids.len());
    ids.insert(pos, milestone_id);

    // Renumber all milestones in the project contiguously.
    for (i, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE milestones SET sort_order = ? WHERE id = ?")
            .bind(i as i64)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;
```

with:

```rust
    let mut tx = state.pool.begin().await?;

    // Every milestone in the project, in current order, INCLUDING the one
    // being moved — its current sort_order is one of the neighbor values
    // we read below before deciding where to place it.
    let siblings: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT id, sort_order FROM milestones WHERE project_id = ? ORDER BY sort_order, id",
    )
    .bind(project_id)
    .fetch_all(&mut *tx)
    .await?;

    let old_rank: HashMap<i64, i64> = siblings.iter().cloned().collect();
    let mut ordered_ids: Vec<i64> = siblings
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| *id != milestone_id)
        .collect();

    let pos = (payload.sort_order.max(0) as usize).min(ordered_ids.len());
    ordered_ids.insert(pos, milestone_id);

    // Neighbor ranks around the newly-inserted position, read from the OLD
    // (pre-write) values — safe, since the common case below writes only
    // the moved row.
    let before_rank = if pos > 0 { Some(old_rank[&ordered_ids[pos - 1]]) } else { None };
    let after_rank = if pos + 1 < ordered_ids.len() { Some(old_rank[&ordered_ids[pos + 1]]) } else { None };

    match crate::ranking::midpoint_rank(before_rank, after_rank) {
        Some(rank) => {
            // Common case: exactly one row written. Never touches `version` —
            // reordering can never conflict with a concurrent content edit.
            sqlx::query("UPDATE milestones SET sort_order = ? WHERE id = ?")
                .bind(rank)
                .bind(milestone_id)
                .execute(&mut *tx)
                .await?;
        }
        None => {
            // Rare: no rank space left between these neighbors. Renumber the
            // whole project's milestones with fresh, gapped ranks.
            for (i, id) in ordered_ids.iter().enumerate() {
                let rank = (i as i64 + 1) * crate::ranking::RANK_GAP;
                sqlx::query("UPDATE milestones SET sort_order = ? WHERE id = ?")
                    .bind(rank)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }

    tx.commit().await?;
```

The function's tail (the `Ok(Json(milestones))` return with the full refreshed list) is unchanged — just add `m.version` to its `SELECT` too, same as Step 1:

```rust
    let milestones: Vec<MilestoneSummary> = sqlx::query_as(
        "SELECT m.id, m.name, m.description, m.status, m.target_date, m.due_date, m.sort_order, m.version,
                (SELECT COUNT(*) FROM tasks WHERE milestone_id = m.id) as task_count
         FROM milestones m WHERE m.project_id = ? ORDER BY m.sort_order, m.id",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
```

- [ ] **Step 5: Build**

Run: `cargo build 2>&1 | grep -A3 "routes/milestones.rs"`
Expected: no errors reported against `milestones.rs` (errors in `tasks.rs` still expected until Task 6).

- [ ] **Step 6: Manual sanity check of the ranking behavior**

Run: `cargo test ranking::` (from Task 2 — still green, confirms the shared logic this task now calls hasn't regressed).
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src/routes/milestones.rs
git commit -m "feat: version-lock milestone updates, switch milestone reorder to fractional ranks"
```

---

### Task 6: `tasks.rs` — version-checked updates, fractional reorder, conflict test

**Files:**
- Modify: `src/routes/tasks.rs`
- Modify: `src/db.rs` (add a `#[cfg(test)]` in-memory pool helper)

**Interfaces:**
- Consumes: `ranking::midpoint_rank`, `ranking::RANK_GAP` (Task 2), `AppError::Conflict`, `UpdateTaskRequest.version` (Task 3).
- Produces: `PATCH /api/tasks/:id` returns `409` on stale `version`; `PATCH /api/tasks/:id/reorder` writes exactly one row in the common case; `crate::db::test_pool() -> SqlitePool` (test-only), reusable by any future DB-backed test.

- [ ] **Step 1: Add the in-memory test pool helper**

At the bottom of `src/db.rs`, add:

```rust
#[cfg(test)]
pub async fn test_pool() -> SqlitePool {
    let pool = SqlitePool::connect("sqlite::memory:")
        .await
        .expect("failed to open in-memory sqlite pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations");
    pool
}
```

- [ ] **Step 2: Add `version` to the task-fetching queries**

In `get_full_task` and `list_tasks`, change:

```sql
SELECT id, project_id, milestone_id, title, description, status, priority,
       due_date, sort_order, created_by, created_at, updated_at
FROM tasks WHERE id = ?
```

(and the equivalent `WHERE project_id = ?` version in `list_tasks`) to:

```sql
SELECT id, project_id, milestone_id, title, description, status, priority,
       due_date, sort_order, version, created_by, created_at, updated_at
FROM tasks WHERE id = ?
```

- [ ] **Step 3: Gap the initial `sort_order` in `create_task`**

Change:

```rust
let (next_order,): (i64,) = sqlx::query_as(
    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM tasks WHERE project_id = ?",
)
```

to:

```rust
let (next_order,): (i64,) = sqlx::query_as(
    "SELECT COALESCE(MAX(sort_order), 0) + 1000 FROM tasks WHERE project_id = ?",
)
```

- [ ] **Step 4: Write the failing conflict test**

At the bottom of `src/routes/tasks.rs`, add:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Patch;

    async fn seed_task(pool: &sqlx::SqlitePool) -> i64 {
        sqlx::query(
            "INSERT INTO users (id, username, email, password_hash) VALUES (1, 'alice', 'alice@example.com', 'hash')",
        )
        .execute(pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO projects (id, name) VALUES (1, 'Test Project')")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO project_members (project_id, user_id, role) VALUES (1, 1, 'owner')")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tasks (id, project_id, title, created_by) VALUES (1, 1, 'Task', 1)")
            .execute(pool)
            .await
            .unwrap();
        1
    }

    fn update_with_version(version: i64) -> UpdateTaskRequest {
        UpdateTaskRequest {
            title: Some("Renamed".to_string()),
            description: Patch::Missing,
            status: None,
            priority: None,
            due_date: Patch::Missing,
            milestone_id: Patch::Missing,
            version,
        }
    }

    #[tokio::test]
    async fn stale_version_is_rejected_with_conflict() {
        let pool = crate::db::test_pool().await;
        let task_id = seed_task(&pool).await;
        let state = crate::AppState { pool: pool.clone() };
        let user = crate::models::User {
            id: 1,
            username: "alice".to_string(),
            email: "alice@example.com".to_string(),
            password_hash: "hash".to_string(),
            created_at: None,
        };

        let first = update_task(
            crate::auth::AuthUser(user.clone()),
            axum::extract::State(state.clone()),
            axum::extract::Path(task_id),
            axum::Json(update_with_version(1)),
        )
        .await;
        assert!(first.is_ok(), "first update at the correct version should succeed");

        // The task is now at version 2 — resubmitting version 1 must conflict.
        let second = update_task(
            crate::auth::AuthUser(user),
            axum::extract::State(state),
            axum::extract::Path(task_id),
            axum::Json(update_with_version(1)),
        )
        .await;
        assert!(
            matches!(second, Err(crate::error::AppError::Conflict(_))),
            "resubmitting a stale version must be rejected with Conflict, got {:?}",
            second.err()
        );
    }
}
```

- [ ] **Step 5: Run the test to verify it fails**

Run: `cargo test stale_version_is_rejected_with_conflict -- --nocapture`
Expected: FAIL — `update_task` doesn't check `version` yet, so the second call also succeeds and the `matches!` assertion fails.

- [ ] **Step 6: Add the version check to `update_task`**

Change:

```rust
let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
    "UPDATE tasks SET updated_at = CURRENT_TIMESTAMP",
);
```

to:

```rust
let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
    "UPDATE tasks SET updated_at = CURRENT_TIMESTAMP, version = version + 1",
);
```

And change the tail of the same function from:

```rust
qb.push(" WHERE id = ").push_bind(task_id);
qb.build().execute(&state.pool).await?;
```

to:

```rust
qb.push(" WHERE id = ").push_bind(task_id);
qb.push(" AND version = ").push_bind(payload.version);
let result = qb.build().execute(&state.pool).await?;
if result.rows_affected() == 0 {
    return Err(AppError::Conflict("This task was changed by someone else".to_string()));
}
```

- [ ] **Step 7: Run the test to verify it passes**

Run: `cargo test stale_version_is_rejected_with_conflict -- --nocapture`
Expected: PASS.

- [ ] **Step 8: Rewrite `reorder_task` to use fractional ranks**

Replace the body of `reorder_task` from `let mut tx = state.pool.begin().await?;` through the `tx.commit().await?;` line — i.e. replace:

```rust
    let mut tx = state.pool.begin().await?;

    // The sibling set this reorder operates on, ordered by current
    // sort_order, INCLUDING the moved task's own row (its current
    // sort_order is one of the "slots" we redistribute below).
    //
    // Flat mode (scoped=false) scopes to the whole project. Scoped mode
    // (scoped=true) scopes to every task sharing this task's own current
    // milestone_id (including NULL, for the "No milestone" section) —
    // trusted because grouped-mode drags only ever happen within one
    // milestone section's own drag-and-drop zone; a task can't be dropped
    // into a different section's zone, since milestone reassignment only
    // happens through the detail modal, never through this endpoint.
    let siblings: Vec<(i64, i64)> = if payload.scoped {
        let (milestone_id,): (Option<i64>,) =
            sqlx::query_as("SELECT milestone_id FROM tasks WHERE id = ?")
                .bind(task_id)
                .fetch_one(&mut *tx)
                .await?;
        match milestone_id {
            Some(mid) => {
                sqlx::query_as(
                    "SELECT id, sort_order FROM tasks
                     WHERE project_id = ? AND milestone_id = ? ORDER BY sort_order, id",
                )
                .bind(project_id)
                .bind(mid)
                .fetch_all(&mut *tx)
                .await?
            }
            None => {
                sqlx::query_as(
                    "SELECT id, sort_order FROM tasks
                     WHERE project_id = ? AND milestone_id IS NULL ORDER BY sort_order, id",
                )
                .bind(project_id)
                .fetch_all(&mut *tx)
                .await?
            }
        }
    } else {
        sqlx::query_as(
            "SELECT id, sort_order FROM tasks WHERE project_id = ? ORDER BY sort_order, id",
        )
        .bind(project_id)
        .fetch_all(&mut *tx)
        .await?
    };

    let slots: Vec<i64> = siblings.iter().map(|(_, so)| *so).collect();
    let mut ids: Vec<i64> = siblings
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| *id != task_id)
        .collect();

    let pos = (payload.sort_order.max(0) as usize).min(ids.len());
    ids.insert(pos, task_id);

    // Reassign the SAME set of slot values to the new order — not a fresh
    // 0..N. This is what keeps every task outside this scope completely
    // undisturbed, both in stored value and in order relative to anything
    // else in the project.
    for (slot, id) in slots.iter().zip(ids.iter()) {
        sqlx::query("UPDATE tasks SET sort_order = ? WHERE id = ?")
            .bind(slot)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;

    // Return every task whose sort_order may have changed, not just the
    // moved one, so the frontend can update them all in local state
    // without a refetch (matches how reorder_milestone already returns
    // every milestone in the project after a move).
    let mut affected: Vec<TaskWithAssignees> = Vec::with_capacity(ids.len());
    for id in &ids {
        affected.push(get_full_task(&state.pool, *id).await?);
    }
    Ok(Json(affected))
```

with:

```rust
    let mut tx = state.pool.begin().await?;

    // The sibling set this reorder operates on, ordered by current
    // sort_order, INCLUDING the moved task's own row — its current rank is
    // one of the neighbor values read below before deciding its new one.
    //
    // Flat mode (scoped=false) scopes to the whole project. Scoped mode
    // (scoped=true) scopes to every task sharing this task's own current
    // milestone_id (including NULL, for the "No milestone" section) —
    // trusted because grouped-mode drags only ever happen within one
    // milestone section's own drag-and-drop zone; a task can't be dropped
    // into a different section's zone, since milestone reassignment only
    // happens through the detail modal, never through this endpoint.
    let siblings: Vec<(i64, i64)> = if payload.scoped {
        let (milestone_id,): (Option<i64>,) =
            sqlx::query_as("SELECT milestone_id FROM tasks WHERE id = ?")
                .bind(task_id)
                .fetch_one(&mut *tx)
                .await?;
        match milestone_id {
            Some(mid) => {
                sqlx::query_as(
                    "SELECT id, sort_order FROM tasks
                     WHERE project_id = ? AND milestone_id = ? ORDER BY sort_order, id",
                )
                .bind(project_id)
                .bind(mid)
                .fetch_all(&mut *tx)
                .await?
            }
            None => {
                sqlx::query_as(
                    "SELECT id, sort_order FROM tasks
                     WHERE project_id = ? AND milestone_id IS NULL ORDER BY sort_order, id",
                )
                .bind(project_id)
                .fetch_all(&mut *tx)
                .await?
            }
        }
    } else {
        sqlx::query_as(
            "SELECT id, sort_order FROM tasks WHERE project_id = ? ORDER BY sort_order, id",
        )
        .bind(project_id)
        .fetch_all(&mut *tx)
        .await?
    };

    let old_rank: HashMap<i64, i64> = siblings.iter().cloned().collect();
    let mut ordered_ids: Vec<i64> = siblings
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| *id != task_id)
        .collect();

    let pos = (payload.sort_order.max(0) as usize).min(ordered_ids.len());
    ordered_ids.insert(pos, task_id);

    // Neighbor ranks around the newly-inserted position, read from the OLD
    // (pre-write) values — safe, since the common case below writes only
    // the moved row.
    let before_rank = if pos > 0 { Some(old_rank[&ordered_ids[pos - 1]]) } else { None };
    let after_rank = if pos + 1 < ordered_ids.len() { Some(old_rank[&ordered_ids[pos + 1]]) } else { None };

    let affected_ids: Vec<i64> = match crate::ranking::midpoint_rank(before_rank, after_rank) {
        Some(rank) => {
            // Common case: exactly one row written. Never touches `version` —
            // reordering can never conflict with a concurrent content edit.
            sqlx::query("UPDATE tasks SET sort_order = ? WHERE id = ?")
                .bind(rank)
                .bind(task_id)
                .execute(&mut *tx)
                .await?;
            vec![task_id]
        }
        None => {
            // Rare: no rank space left between these neighbors. Renumber the
            // whole scope with fresh, gapped ranks in this same transaction.
            for (i, id) in ordered_ids.iter().enumerate() {
                let rank = (i as i64 + 1) * crate::ranking::RANK_GAP;
                sqlx::query("UPDATE tasks SET sort_order = ? WHERE id = ?")
                    .bind(rank)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            ordered_ids.clone()
        }
    };

    tx.commit().await?;

    // Return every task actually touched — usually just the one moved,
    // occasionally the whole rebalanced scope — so the frontend can update
    // local state without a full refetch.
    let mut affected: Vec<TaskWithAssignees> = Vec::with_capacity(affected_ids.len());
    for id in &affected_ids {
        affected.push(get_full_task(&state.pool, *id).await?);
    }
    Ok(Json(affected))
```

- [ ] **Step 9: Build and run the full test suite**

Run: `cargo build && cargo test`
Expected: builds cleanly with no errors in any file now; all tests pass, including `ranking::` (Task 2), `notifications::` (pre-existing), `export_types` (Task 3), and the new `stale_version_is_rejected_with_conflict`.

- [ ] **Step 10: Commit**

```bash
git add src/db.rs src/routes/tasks.rs
git commit -m "feat: version-lock task updates, switch task reorder to fractional ranks"
```

---

### Task 7: `notifications.rs` — presence-aware push suppression

**Files:**
- Modify: `src/notifications.rs`

**Interfaces:**
- Consumes: `project_watches.last_seen_at` (Task 1), bumped by `get_project` (Task 4).
- Produces: `notify_watchers` silently skips any watcher whose `last_seen_at` is within the last 90 seconds — no behavior change for anyone else.

- [ ] **Step 1: Update the watcher query**

In `notify_watchers_inner`, change:

```rust
let watchers: Vec<Watcher> = match sqlx::query_as(
    "SELECT user_id, tier FROM project_watches WHERE project_id = ? AND notified_at IS NULL",
)
.bind(project_id)
.fetch_all(pool)
.await
{
```

to:

```rust
let watchers: Vec<Watcher> = match sqlx::query_as(
    "SELECT user_id, tier FROM project_watches
     WHERE project_id = ?
       AND notified_at IS NULL
       AND (last_seen_at IS NULL OR last_seen_at < datetime('now', '-90 seconds'))",
)
.bind(project_id)
.fetch_all(pool)
.await
{
```

Also update the doc comment just above `notify_watchers` to mention the new behavior — change:

```rust
/// Notifies every eligible watcher of `project_id` (other than `actor_id`,
/// the user who made the change) that the project changed.
```

to:

```rust
/// Notifies every eligible watcher of `project_id` (other than `actor_id`,
/// the user who made the change, and other than anyone whose
/// `project_watches.last_seen_at` shows they're still actively viewing the
/// project — see docs/superpowers/specs/2026-08-21-concurrent-usage-design.md §5)
/// that the project changed.
```

- [ ] **Step 2: Run the existing notifications tests**

Run: `cargo test notifications:: -- --nocapture`
Expected: PASS — `tier_covers` tests are pure-logic and unaffected by this SQL-only change.

- [ ] **Step 3: Build**

Run: `cargo build`
Expected: builds cleanly.

- [ ] **Step 4: Commit**

```bash
git add src/notifications.rs
git commit -m "feat: skip push notifications for watchers who are actively viewing the project"
```

---

### Task 8: Frontend — attach `version` automatically, handle 409 conflicts

**Files:**
- Modify: `frontend/src/api/client.ts`
- Modify: `frontend/src/contexts/ProjectContext.tsx`
- Modify: `frontend/src/contexts/ProjectContext.test.tsx`

**Interfaces:**
- Produces: `ProjectContextType` gains `conflictMessage: string | null` and `dismissConflict: () => void`. `refreshAll(): Promise<void>` (internal, exported implicitly via context re-renders — not part of the public context type, but referenced by Task 9). `updateProject`/`updateMilestone`/`updateTask` no longer require the caller to pass `version` — it's attached from current context state.
- Consumes: `ApiError` (already exported from `client.ts`), `Project.version`/`MilestoneSummary.version`/`TaskWithAssignees.version` (Task 3, already regenerated).

- [ ] **Step 1: Add `version` to the frontend input types**

In `frontend/src/api/client.ts`, change:

```ts
export type UpdateProjectInput = {
  name?: string;
  description?: string | null;
  target_date?: string | null;
  status?: 'active' | 'archived';
};
```

to:

```ts
export type UpdateProjectInput = {
  name?: string;
  description?: string | null;
  target_date?: string | null;
  status?: 'active' | 'archived';
  version: number;
};
```

Change:

```ts
export type UpdateMilestoneInput = {
  name?: string;
  description?: string | null;
  status?: 'open' | 'in_progress' | 'done' | 'cancelled';
  target_date?: string | null;
  due_date?: string | null;
};
```

to:

```ts
export type UpdateMilestoneInput = {
  name?: string;
  description?: string | null;
  status?: 'open' | 'in_progress' | 'done' | 'cancelled';
  target_date?: string | null;
  due_date?: string | null;
  version: number;
};
```

Change:

```ts
export type UpdateTaskInput = {
  title?: string;
  description?: string | null;
  status?: 'todo' | 'in_progress' | 'blocked' | 'done' | 'cancelled';
  priority?: 'low' | 'normal' | 'high' | 'urgent';
  due_date?: string | null;
  milestone_id?: number | null;
};
```

to:

```ts
export type UpdateTaskInput = {
  title?: string;
  description?: string | null;
  status?: 'todo' | 'in_progress' | 'blocked' | 'done' | 'cancelled';
  priority?: 'low' | 'normal' | 'high' | 'urgent';
  due_date?: string | null;
  milestone_id?: number | null;
  version: number;
};
```

- [ ] **Step 2: Update the existing `ProjectContext.test.tsx` fixtures and assertion**

The `milestone`, `task`, and `project` fixtures need a `version` field now that the types require one. Change:

```ts
const milestone: MilestoneSummary = {
  id: 10, name: 'M1', description: null, status: 'open',
  target_date: null, due_date: null, sort_order: 0, task_count: 1,
}
const task: TaskWithAssignees = {
  id: 100, milestone_id: 10, title: 'Do thing', description: null,
  status: 'todo', priority: 'normal', due_date: null, sort_order: 0,
  created_by: 1, created_at: null, updated_at: null, assignees: [],
}
const project: ProjectDetail = {
  id: 1, name: 'Proj', description: null, status: 'active',
  target_date: null, created_at: null, updated_at: null, milestones: [milestone],
}
```

to:

```ts
const milestone: MilestoneSummary = {
  id: 10, name: 'M1', description: null, status: 'open',
  target_date: null, due_date: null, sort_order: 0, version: 1, task_count: 1,
}
const task: TaskWithAssignees = {
  id: 100, milestone_id: 10, title: 'Do thing', description: null,
  status: 'todo', priority: 'normal', due_date: null, sort_order: 0, version: 1,
  created_by: 1, created_at: null, updated_at: null, assignees: [],
}
const project: ProjectDetail = {
  id: 1, name: 'Proj', description: null, status: 'active', version: 1,
  target_date: null, created_at: null, updated_at: null, milestones: [milestone],
}
```

And in the `update_project calls projects.update and merges the result...` test, change the mocked response and the final assertion. Change:

```ts
  mockProjects.update.mockResolvedValue({
    id: 1, name: 'Proj', description: null, status: 'archived',
    target_date: null, created_at: null, updated_at: null,
  })
```

to:

```ts
  mockProjects.update.mockResolvedValue({
    id: 1, name: 'Proj', description: null, status: 'archived', version: 2,
    target_date: null, created_at: null, updated_at: null,
  })
```

and change:

```ts
  expect(mockProjects.update).toHaveBeenCalledWith(1, { status: 'archived' })
```

to:

```ts
  expect(mockProjects.update).toHaveBeenCalledWith(1, { status: 'archived', version: 1 })
```

- [ ] **Step 3: Write the failing test for conflict handling**

Add a new test to `ProjectContext.test.tsx`:

```ts
test('a 409 on updateTask discards the draft, refetches, and surfaces a message', async () => {
  mockProjects.get.mockResolvedValue(project)
  mockProjects.listMembers.mockResolvedValue(members)
  mockTasks.list.mockResolvedValueOnce([task])

  const { ApiError } = await import('../api/client')
  mockTasks.update.mockRejectedValueOnce(new ApiError(409, 'This task was changed by someone else'))

  const refreshedTask: TaskWithAssignees = { ...task, title: 'Changed elsewhere', version: 2 }
  mockProjects.get.mockResolvedValueOnce(project)
  mockTasks.list.mockResolvedValueOnce([refreshedTask])

  let updateTaskFn: ((id: number, input: Omit<client.UpdateTaskInput, 'version'>) => Promise<void>) | undefined
  let conflictMessage: string | null = null

  function Grabber() {
    const ctx = useProject()
    updateTaskFn = ctx.updateTask
    conflictMessage = ctx.conflictMessage
    if (ctx.loading) return <div>loading</div>
    return <div data-testid="title">{ctx.tasks.find(t => t.id === 100)?.title}</div>
  }

  render(<ProjectProvider projectId={1}><Grabber /></ProjectProvider>)
  await waitFor(() => screen.getByTestId('title'))

  await act(async () => {
    await updateTaskFn!(100, { title: 'My stale edit' })
  })

  await waitFor(() => expect(screen.getByTestId('title')).toHaveTextContent('Changed elsewhere'))
  expect(conflictMessage).toBe('This task was changed by someone else')
})
```

- [ ] **Step 4: Run the tests to verify they fail**

Run: `cd frontend && npx vitest run src/contexts/ProjectContext.test.tsx`
Expected: FAIL — `ctx.conflictMessage` doesn't exist yet, `updateTask` doesn't attach `version`, and the existing "merges the result" test's assertion no longer matches the un-updated implementation.

- [ ] **Step 5: Extract `refreshAll` and wire up conflict handling**

In `frontend/src/contexts/ProjectContext.tsx`, change the imports:

```ts
import { createContext, useContext, useEffect, useState } from 'react'
import { projects as projectsApi, milestones as milestonesApi, tasks as tasksApi } from '../api/client'
import type { CreateMilestoneInput, UpdateMilestoneInput, CreateTaskInput, UpdateTaskInput, UpdateProjectInput } from '../api/client'
import type { ProjectDetail, MilestoneSummary, TaskWithAssignees, ProjectMember } from '../types'
```

to:

```ts
import { createContext, useCallback, useContext, useEffect, useState } from 'react'
import { projects as projectsApi, milestones as milestonesApi, tasks as tasksApi, ApiError } from '../api/client'
import type { CreateMilestoneInput, UpdateMilestoneInput, CreateTaskInput, UpdateTaskInput, UpdateProjectInput } from '../api/client'
import type { ProjectDetail, MilestoneSummary, TaskWithAssignees, ProjectMember } from '../types'
```

Add `conflictMessage` and `dismissConflict` to the `ProjectContextType` interface, right after `loading`:

```ts
  loading: boolean
  conflictMessage: string | null
  dismissConflict: () => void
```

Replace the initial-load effect:

```ts
  useEffect(() => {
    Promise.all([
      projectsApi.get(projectId),
      projectsApi.listMembers(projectId),
      tasksApi.list(projectId),
    ]).then(([proj, mems, taskList]) => {
      setProject(proj)
      setMembers(mems)
      setMilestones(proj.milestones)
      setTasks(taskList)
    }).finally(() => setLoading(false))
  }, [projectId])
```

with:

```ts
  const [conflictMessage, setConflictMessage] = useState<string | null>(null)

  const refreshAll = useCallback(async () => {
    const [proj, mems, taskList] = await Promise.all([
      projectsApi.get(projectId),
      projectsApi.listMembers(projectId),
      tasksApi.list(projectId),
    ])
    setProject(proj)
    setMembers(mems)
    setMilestones(proj.milestones)
    setTasks(taskList)
  }, [projectId])

  useEffect(() => {
    refreshAll().finally(() => setLoading(false))
  }, [refreshAll])

  function dismissConflict() {
    setConflictMessage(null)
  }
```

Replace `updateProject`:

```ts
  async function updateProject(input: UpdateProjectInput) {
    const updated = await projectsApi.update(projectId, input)
    setProject(prev => (prev ? { ...prev, ...updated } : prev))
  }
```

with:

```ts
  async function updateProject(input: Omit<UpdateProjectInput, 'version'>) {
    if (!project) return
    try {
      const updated = await projectsApi.update(projectId, { ...input, version: project.version })
      setProject(prev => (prev ? { ...prev, ...updated } : prev))
    } catch (err) {
      if (err instanceof ApiError && err.status === 409) {
        setConflictMessage(err.message)
        await refreshAll()
        return
      }
      throw err
    }
  }
```

Replace `updateMilestone`:

```ts
  async function updateMilestone(id: number, input: UpdateMilestoneInput) {
    const updated = await milestonesApi.update(id, input)
    setMilestones(prev => prev.map(m => m.id === id ? updated : m))
  }
```

with:

```ts
  async function updateMilestone(id: number, input: Omit<UpdateMilestoneInput, 'version'>) {
    const current = milestones.find(m => m.id === id)
    if (!current) return
    try {
      const updated = await milestonesApi.update(id, { ...input, version: current.version })
      setMilestones(prev => prev.map(m => m.id === id ? updated : m))
    } catch (err) {
      if (err instanceof ApiError && err.status === 409) {
        setConflictMessage(err.message)
        await refreshAll()
        return
      }
      throw err
    }
  }
```

Replace `updateTask`:

```ts
  async function updateTask(id: number, input: UpdateTaskInput) {
    const updated = await tasksApi.update(id, input)
    setTasks(prev => prev.map(t => t.id === id ? updated : t))
  }
```

with:

```ts
  async function updateTask(id: number, input: Omit<UpdateTaskInput, 'version'>) {
    const current = tasks.find(t => t.id === id)
    if (!current) return
    try {
      const updated = await tasksApi.update(id, { ...input, version: current.version })
      setTasks(prev => prev.map(t => t.id === id ? updated : t))
    } catch (err) {
      if (err instanceof ApiError && err.status === 409) {
        setConflictMessage(err.message)
        await refreshAll()
        return
      }
      throw err
    }
  }
```

Update the three call signatures in `ProjectContextType` to match (`Omit<..., 'version'>` instead of the raw input types):

```ts
  updateProject: (input: Omit<UpdateProjectInput, 'version'>) => Promise<void>
```
```ts
  updateMilestone: (id: number, input: Omit<UpdateMilestoneInput, 'version'>) => Promise<void>
```
```ts
  updateTask: (id: number, input: Omit<UpdateTaskInput, 'version'>) => Promise<void>
```

Finally, add `conflictMessage` and `dismissConflict` to the context value object passed to `ProjectContext.Provider`:

```ts
    <ProjectContext.Provider value={{
      project, projectId, milestones, tasks, members, loading,
      conflictMessage, dismissConflict,
      selectedTaskId, setSelectedTaskId,
      updateProject,
      addMilestone, updateMilestone, deleteMilestone, reorderMilestone,
      addTask, updateTask, deleteTask, reorderTask,
      assignUser, unassignUser,
      addMember, removeMember, updateMemberRole,
    }}>
```

- [ ] **Step 6: Run the tests to verify they pass**

Run: `cd frontend && npx vitest run src/contexts/ProjectContext.test.tsx`
Expected: PASS — all 4 tests (the 3 pre-existing plus the new conflict test).

- [ ] **Step 7: Type-check the whole frontend**

Run: `cd frontend && npx tsc --noEmit`
Expected: no errors. This will surface any other call site still passing an `UpdateTaskInput`/etc. literal that's missing fields it never needed before — there shouldn't be any, since `version` is now attached internally and the public function signatures use `Omit<..., 'version'>`.

- [ ] **Step 8: Commit**

```bash
git add frontend/src/api/client.ts frontend/src/contexts/ProjectContext.tsx frontend/src/contexts/ProjectContext.test.tsx
git commit -m "feat: attach optimistic-lock version automatically, discard stale edits on 409"
```

---

### Task 9: Frontend — background refresh (interval, visibility, post-mutation)

**Files:**
- Modify: `frontend/src/contexts/ProjectContext.tsx`
- Modify: `frontend/src/contexts/ProjectContext.test.tsx`

**Interfaces:**
- Consumes: `refreshAll` (Task 8, already defined in the same file).
- Produces: no new public interface — purely internal polling behavior added to `ProjectProvider`.

- [ ] **Step 1: Write the failing test for interval-based refresh**

Add to `ProjectContext.test.tsx`, at the top of the file (fake timers need to be installed and torn down around each test that uses them):

```ts
import { vi } from 'vitest'
```

(already imported — no change needed there.) Add the test:

```ts
test('background refresh polls every 45 seconds while the tab is visible', async () => {
  mockProjects.get.mockResolvedValue(project)
  mockProjects.listMembers.mockResolvedValue(members)
  mockTasks.list.mockResolvedValue([task])

  // Real timers for the initial render — RTL's `waitFor` polls internally
  // using real timers, so fake timers must not be active yet here or it
  // can hang waiting for a render that never gets a chance to flush.
  render(<ProjectProvider projectId={1}><TestConsumer /></ProjectProvider>)
  await waitFor(() => expect(screen.getByTestId('project-name')).toHaveTextContent('Proj'))

  // Only now switch to fake timers, purely to test the interval firing.
  vi.useFakeTimers()
  const callsBefore = mockTasks.list.mock.calls.length
  await act(async () => {
    vi.advanceTimersByTime(45_000)
    await Promise.resolve()
  })
  expect(mockTasks.list.mock.calls.length).toBe(callsBefore + 1)

  vi.useRealTimers()
})
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd frontend && npx vitest run src/contexts/ProjectContext.test.tsx -t "background refresh polls"`
Expected: FAIL — no interval exists yet, so `mockTasks.list` is only called once (the initial load).

- [ ] **Step 3: Add the background refresh effect**

In `frontend/src/contexts/ProjectContext.tsx`, change the imports again:

```ts
import { createContext, useCallback, useContext, useEffect, useState } from 'react'
```

to:

```ts
import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react'
```

Add a constant near the top of the file, above `ProjectContext`:

```ts
const REFRESH_INTERVAL_MS = 45 * 1000
```

Add a new effect right after the initial-load effect from Task 8:

```ts
  useEffect(() => {
    let intervalId: ReturnType<typeof setInterval> | null = null

    function start() {
      if (intervalId !== null) return
      intervalId = setInterval(() => { refreshAll().catch(() => {}) }, REFRESH_INTERVAL_MS)
    }
    function stop() {
      if (intervalId === null) return
      clearInterval(intervalId)
      intervalId = null
    }
    function handleVisibilityChange() {
      if (document.hidden) {
        stop()
      } else {
        refreshAll().catch(() => {})
        start()
      }
    }

    if (!document.hidden) start()
    document.addEventListener('visibilitychange', handleVisibilityChange)

    return () => {
      stop()
      document.removeEventListener('visibilitychange', handleVisibilityChange)
    }
  }, [refreshAll])
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cd frontend && npx vitest run src/contexts/ProjectContext.test.tsx -t "background refresh polls"`
Expected: PASS.

- [ ] **Step 5: Wire the post-mutation refetch into every mutating function**

Each mutating function in `ProjectContext.tsx` gets one added line — a fire-and-forget `refreshAll()` call right after its existing local-state update, inside the success path (not inside a `catch`, and not added to `updateProject`/`updateMilestone`/`updateTask`, which already call `refreshAll()` on their conflict path from Task 8 and should only add it to their *success* path too).

For `updateProject`, `updateMilestone`, and `updateTask` (from Task 8), add `void refreshAll().catch(() => {})` right after the corresponding `set...` call, before the `catch` block. Example for `updateTask`:

```ts
  async function updateTask(id: number, input: Omit<UpdateTaskInput, 'version'>) {
    const current = tasks.find(t => t.id === id)
    if (!current) return
    try {
      const updated = await tasksApi.update(id, { ...input, version: current.version })
      setTasks(prev => prev.map(t => t.id === id ? updated : t))
      void refreshAll().catch(() => {})
    } catch (err) {
      if (err instanceof ApiError && err.status === 409) {
        setConflictMessage(err.message)
        await refreshAll()
        return
      }
      throw err
    }
  }
```

(apply the same one-line addition to `updateProject` and `updateMilestone`.)

For every other mutating function, add the same line right after its `set...` call:

```ts
  async function addMilestone(input: CreateMilestoneInput) {
    const m = await milestonesApi.create(projectId, input)
    setMilestones(prev => [...prev, m])
    void refreshAll().catch(() => {})
  }

  async function deleteMilestone(id: number) {
    await milestonesApi.delete(id)
    setMilestones(prev => prev.filter(m => m.id !== id))
    setTasks(prev => prev.map(t => t.milestone_id === id ? { ...t, milestone_id: null } : t))
    void refreshAll().catch(() => {})
  }

  async function reorderMilestone(id: number, sortOrder: number) {
    const updated = await milestonesApi.reorder(id, sortOrder)
    setMilestones(updated.slice().sort((a, b) => a.sort_order - b.sort_order))
    void refreshAll().catch(() => {})
  }

  async function addTask(input: CreateTaskInput) {
    const t = await tasksApi.create(projectId, input)
    setTasks(prev => [...prev, t])
    void refreshAll().catch(() => {})
  }

  async function deleteTask(id: number) {
    await tasksApi.delete(id)
    setTasks(prev => prev.filter(t => t.id !== id))
    void refreshAll().catch(() => {})
  }

  async function reorderTask(id: number, sortOrder: number, scoped: boolean) {
    const affected = await tasksApi.reorder(id, sortOrder, scoped)
    const affectedIds = new Set(affected.map(t => t.id))
    setTasks(prev => [
      ...prev.filter(t => !affectedIds.has(t.id)),
      ...affected,
    ].sort((a, b) => a.sort_order - b.sort_order))
    void refreshAll().catch(() => {})
  }

  async function assignUser(taskId: number, userId: number) {
    const updated = await tasksApi.assign(taskId, userId)
    setTasks(prev => prev.map(t => t.id === taskId ? updated : t))
    void refreshAll().catch(() => {})
  }

  async function unassignUser(taskId: number, userId: number) {
    await tasksApi.unassign(taskId, userId)
    setTasks(prev => prev.map(t =>
      t.id === taskId
        ? { ...t, assignees: t.assignees.filter(a => a.user_id !== userId) }
        : t
    ))
    void refreshAll().catch(() => {})
  }

  async function addMember(member: ProjectMember) {
    await projectsApi.addMember(projectId, member.user_id, member.role)
    setMembers(prev => [...prev, member])
    void refreshAll().catch(() => {})
  }

  async function removeMember(userId: number) {
    await projectsApi.removeMember(projectId, userId)
    setMembers(prev => prev.filter(m => m.user_id !== userId))
    void refreshAll().catch(() => {})
  }

  async function updateMemberRole(userId: number, role: string) {
    await projectsApi.updateMemberRole(projectId, userId, role)
    setMembers(prev => prev.map(m => m.user_id === userId ? { ...m, role } : m))
    void refreshAll().catch(() => {})
  }
```

- [ ] **Step 6: Run the full ProjectContext test suite**

Run: `cd frontend && npx vitest run src/contexts/ProjectContext.test.tsx`
Expected: PASS — the pre-existing `addTask appends to the correct milestone bucket` test may now see an extra `mockTasks.list` call from the post-mutation `refreshAll()`; since that test only asserts on `ctx.tasks` content (not call counts), it should still pass unmodified. If it doesn't, adjust its mock setup so `mockProjects.get`/`mockTasks.list` resolve consistently across repeated calls (`mockResolvedValue` rather than `mockResolvedValueOnce`, which the existing test already uses).

- [ ] **Step 7: Type-check**

Run: `cd frontend && npx tsc --noEmit`
Expected: no errors.

- [ ] **Step 8: Commit**

```bash
git add frontend/src/contexts/ProjectContext.tsx frontend/src/contexts/ProjectContext.test.tsx
git commit -m "feat: poll for project changes every 45s, refresh on tab focus and after own mutations"
```

---

### Task 10: Frontend — conflict banner on the project page

**Files:**
- Modify: `frontend/src/pages/Project.tsx`
- Modify: `frontend/src/pages/Project.test.tsx`

**Interfaces:**
- Consumes: `conflictMessage`, `dismissConflict` from `useProject()` (Task 8).

- [ ] **Step 1: Add `update` to the mocked `projects` client and a `version` field to the fixtures**

`Project.test.tsx` mocks the whole `api/client` module and renders the real `Project` page (with a real `ProjectProvider`) on top of it — this test drives the conflict banner the same way, through a real `ArchiveControl` click, rather than mocking `ProjectContext` directly.

Change the `vi.mock('../api/client', ...)` factory's `projects` entry from:

```ts
    projects: { get: vi.fn(), listMembers: vi.fn() },
```

to:

```ts
    projects: { get: vi.fn(), listMembers: vi.fn(), update: vi.fn() },
```

Change `fakeProject` to include `version` (required by the regenerated `ProjectDetail` type):

```ts
const fakeProject: ProjectDetail = {
  id: 1, name: 'Alpha', description: null, status: 'active', version: 1,
  target_date: null, created_at: null, updated_at: null, milestones: [],
  my_watch_tier: null,
}
```

- [ ] **Step 2: Write the failing test**

```ts
test('a 409 while archiving shows a dismissible conflict banner', async () => {
  const user = userEvent.setup()
  mockProjects.listMembers.mockResolvedValue([
    { user_id: 1, username: 'testuser', email: 'test@example.com', role: 'owner' },
  ])
  mockProjects.update.mockRejectedValueOnce(
    new client.ApiError(409, 'This project was changed by someone else')
  )

  renderProject()
  await waitFor(() => screen.getByText('Alpha'))

  await user.click(screen.getByRole('button', { name: /archive/i }))
  await waitFor(() => expect(screen.getByText('This project was changed by someone else')).toBeInTheDocument())

  await user.click(screen.getByRole('button', { name: /dismiss/i }))
  expect(screen.queryByText('This project was changed by someone else')).not.toBeInTheDocument()
})
```

- [ ] **Step 3: Run the test to verify it fails**

Run: `cd frontend && npx vitest run src/pages/Project.test.tsx`
Expected: FAIL — no conflict banner is rendered yet.

- [ ] **Step 4: Add the banner**

In `frontend/src/pages/Project.tsx`, destructure the new context fields:

```ts
  const { project, projectId, loading, selectedTaskId } = useProject()
```

to:

```ts
  const { project, projectId, loading, selectedTaskId, conflictMessage, dismissConflict } = useProject()
```

Add the banner markup right after the closing `</div>` of the header block (i.e. right before the `<div className="px-8 py-4">` that wraps the view tabs' content), so it sits between the header and the main content:

```tsx
      {conflictMessage != null && (
        <div className="px-8 py-3 bg-accent-subtle border-b border-border flex items-center justify-between">
          <div className="max-w-6xl mx-auto w-full flex items-center justify-between">
            <span className="text-sm text-accent-muted">{conflictMessage}</span>
            <button
              onClick={dismissConflict}
              className="text-sm text-muted hover:text-text"
              aria-label="Dismiss"
            >
              ×
            </button>
          </div>
        </div>
      )}
```

- [ ] **Step 5: Run the test to verify it passes**

Run: `cd frontend && npx vitest run src/pages/Project.test.tsx`
Expected: PASS.

- [ ] **Step 6: Type-check**

Run: `cd frontend && npx tsc --noEmit`
Expected: no errors.

- [ ] **Step 7: Commit**

```bash
git add frontend/src/pages/Project.tsx frontend/src/pages/Project.test.tsx
git commit -m "feat: show a dismissible banner when a background refetch follows a 409 conflict"
```

---

### Task 11: Frontend — version-keyed remount for edited fields, regression tests

**Files:**
- Modify: `frontend/src/components/TaskDetailModal.tsx`
- Modify: `frontend/src/components/TaskDetailModal.test.tsx`
- Modify: `frontend/src/components/InlineEdit.test.tsx`

**Interfaces:**
- Consumes: `task.version` (Task 3).
- Produces: no new interface — `TaskDetailModal`'s uncontrolled fields remount (picking up corrected server data) whenever `task.version` changes, instead of silently keeping whatever was last typed.

- [ ] **Step 1: Add `version` to this file's fixtures**

`TaskDetailModal.test.tsx` builds its context value with a local `makeCtx()` helper wrapping fixed `milestone`/`task` objects — both need a `version` field now that the regenerated types require one. Change:

```ts
const milestone: MilestoneSummary = {
  id: 10, name: 'M1', description: null, status: 'open',
  target_date: null, due_date: null, sort_order: 0, task_count: 1,
}
const task: TaskWithAssignees = {
  id: 100, project_id: 1, milestone_id: 10, title: 'Build login', description: 'Some details',
  status: 'todo', priority: 'normal', due_date: null,
  sort_order: 0, created_by: 1, created_at: null, updated_at: null, assignees: [],
}
```

to:

```ts
const milestone: MilestoneSummary = {
  id: 10, name: 'M1', description: null, status: 'open',
  target_date: null, due_date: null, sort_order: 0, version: 1, task_count: 1,
}
const task: TaskWithAssignees = {
  id: 100, project_id: 1, milestone_id: 10, title: 'Build login', description: 'Some details',
  status: 'todo', priority: 'normal', due_date: null,
  sort_order: 0, version: 1, created_by: 1, created_at: null, updated_at: null, assignees: [],
}
```

- [ ] **Step 2: Write the failing test proving the current gap**

Add to `TaskDetailModal.test.tsx`, following the file's existing `render` + `makeCtx()` convention and using RTL's `rerender` (returned from `render()`) to simulate a version-bumped refetch landing while the title field has an unsaved draft in it:

```ts
test('a version bump remounts the title field with the corrected value', async () => {
  const user = userEvent.setup()
  const { rerender } = render(
    <ProjectContext.Provider value={makeCtx()}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  const title = screen.getByLabelText('Title') as HTMLInputElement
  await user.clear(title)
  await user.type(title, 'My unsaved draft')
  expect(title).toHaveValue('My unsaved draft')

  const changedTask: TaskWithAssignees = { ...task, title: 'Changed elsewhere', version: 2 }
  rerender(
    <ProjectContext.Provider value={makeCtx({ tasks: [changedTask] })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  expect(screen.getByLabelText('Title')).toHaveValue('Changed elsewhere')
})
```

- [ ] **Step 3: Run the test to verify it fails**

Run: `cd frontend && npx vitest run src/components/TaskDetailModal.test.tsx -t "version bump remounts"`
Expected: FAIL — the title `<input defaultValue={task.title} .../>` has no `key`, so React reuses the same DOM node and keeps the typed draft on rerender.

- [ ] **Step 4: Add the version-keyed remount**

In `frontend/src/components/TaskDetailModal.tsx`, the title input currently reads:

```tsx
          <input
            type="text"
            aria-label="Title"
            defaultValue={task.title}
            onBlur={e => {
              if (e.target.value.trim() && e.target.value.trim() !== task.title) {
                updateTask(task.id, { title: e.target.value.trim() })
              }
            }}
            className="w-full bg-transparent text-text text-lg font-semibold border-b border-border focus:outline-none focus:border-accent pb-1"
          />
```

Add a `key` prop derived from the task's id and version:

```tsx
          <input
            key={`title-${task.id}-${task.version}`}
            type="text"
            aria-label="Title"
            defaultValue={task.title}
            onBlur={e => {
              if (e.target.value.trim() && e.target.value.trim() !== task.title) {
                updateTask(task.id, { title: e.target.value.trim() })
              }
            }}
            className="w-full bg-transparent text-text text-lg font-semibold border-b border-border focus:outline-none focus:border-accent pb-1"
          />
```

Apply the same pattern to the description `<textarea>` and the due-date `<input type="date">`, the other two uncontrolled fields in this component:

```tsx
          <textarea
            key={`description-${task.id}-${task.version}`}
            aria-label="Description"
            defaultValue={task.description ?? ''}
            onBlur={e => updateTask(task.id, {
              description: e.target.value || null,
            })}
            rows={3}
            placeholder="Add a description…"
            className="w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border border-border focus:outline-none focus:border-accent resize-none placeholder:text-muted"
          />
```

```tsx
            <input
              key={`due-date-${task.id}-${task.version}`}
              type="date"
              aria-label="Due date"
              defaultValue={task.due_date ?? ''}
              onChange={e => updateTask(task.id, {
                due_date: e.target.value || null,
              })}
              className="w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border border-border focus:outline-none focus:border-accent"
            />
```

- [ ] **Step 5: Run the test to verify it passes**

Run: `cd frontend && npx vitest run src/components/TaskDetailModal.test.tsx -t "version bump remounts"`
Expected: PASS.

- [ ] **Step 6: Write the regression test proving normal background refresh does NOT clobber an in-progress edit**

Add to `TaskDetailModal.test.tsx`:

```ts
test('a background refresh with no version change does not touch an in-progress draft', async () => {
  const user = userEvent.setup()
  const { rerender } = render(
    <ProjectContext.Provider value={makeCtx()}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  const title = screen.getByLabelText('Title') as HTMLInputElement
  await user.clear(title)
  await user.type(title, 'My unsaved draft')

  // Same task id, same version — simulates an unrelated background refresh
  // (e.g. someone else edited the description, not the title).
  const refreshedTask: TaskWithAssignees = { ...task, description: 'Updated elsewhere' }
  rerender(
    <ProjectContext.Provider value={makeCtx({ tasks: [refreshedTask] })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  expect(screen.getByLabelText('Title')).toHaveValue('My unsaved draft')
})
```

- [ ] **Step 7: Run it to confirm it already passes**

Run: `cd frontend && npx vitest run src/components/TaskDetailModal.test.tsx -t "does not touch an in-progress draft"`
Expected: PASS immediately — this is a regression test for behavior that already exists (the `key`s added in Step 4 depend only on `task.id` and `task.version`, both unchanged here), not new functionality. If it fails, double check the `key` values from Step 4 aren't accidentally including something that changes on unrelated refreshes (e.g. `updated_at`).

- [ ] **Step 8: Add the equivalent regression test to `InlineEdit.test.tsx`**

Add to `InlineEdit.test.tsx`, following its existing convention exactly (plain `render`/`userEvent`, no context provider needed since `InlineEdit` takes `value`/`onSave` as direct props):

```ts
test('an in-progress edit is not affected by the value prop changing underneath it', async () => {
  const user = userEvent.setup()
  const { rerender } = render(<InlineEdit value="hello" onSave={vi.fn()} />)
  await user.click(screen.getByText('hello'))
  await user.clear(screen.getByRole('textbox'))
  await user.type(screen.getByRole('textbox'), 'draft')

  rerender(<InlineEdit value="changed elsewhere" onSave={vi.fn()} />)

  expect(screen.getByRole('textbox')).toHaveValue('draft')
})
```

This should already pass without any implementation change (per `InlineEdit.tsx`'s existing `draft` state design, which only seeds from `value` in `startEdit()` and never re-syncs while `editing` is true) — it's here purely as a regression test locking in behavior the rest of this plan depends on.

- [ ] **Step 9: Run the full frontend test suite**

Run: `cd frontend && npx vitest run`
Expected: PASS across all files.

- [ ] **Step 10: Type-check one final time**

Run: `cd frontend && npx tsc --noEmit`
Expected: no errors.

- [ ] **Step 11: Commit**

```bash
git add frontend/src/components/TaskDetailModal.tsx frontend/src/components/TaskDetailModal.test.tsx frontend/src/components/InlineEdit.test.tsx
git commit -m "feat: remount edited task fields on version change, add edit-safety regression tests"
```

---

## Manual verification (after all tasks land)

Not automatable — run once, by hand, per spec §7:

1. Open the same project in two browser sessions (e.g. one normal window, one private/incognito), logged in as two different project members.
2. In session A, open a task's detail modal and start editing its title but don't blur yet.
3. In session B, drag that same task to a different position in the list.
4. Confirm session A's in-progress title edit is untouched, and that within ~45s (or on switching back to that tab) session A's view reflects the new position.
5. In session A, finish and blur the title edit. Confirm it saves successfully (no spurious 409 from the reorder in step 3).
6. With both sessions on the same task, edit the same field in both at nearly the same time. Confirm the second save gets a visible "changed elsewhere" message and the field shows the first save's value afterward, not a merge of both.
7. If push notifications are set up on a real device: with that device's session in the foreground on the project's page, make a qualifying change from the other session. Confirm no push notification arrives. Background the app (or navigate away) for over 90 seconds, make another qualifying change, and confirm a push does arrive.
