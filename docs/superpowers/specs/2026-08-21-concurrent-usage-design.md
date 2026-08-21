# Concurrent Usage Improvements — Design

**Date:** 2026-08-21
**Scope:** Address three concrete problems that show up now that two people (the user and their wife) use the app at the same time: stale views that require a manual reload, silent lost-update conflicts when two people edit the same record, and push notifications that fire even when the recipient is already looking at the change live. All three turn out to share one root cause worth fixing along the way: ordering data currently lives on each row instead of belonging to the collection.
**Stack assumption:** Rust/Axum/SQLite backend, React 19/Vite CSR frontend, single-origin production deploy (see `docs/deployment-brief.md`). Builds on the existing `versionWatch.ts` polling pattern and the `project_watches`/push-notification debounce mechanism (`docs/superpowers/specs/2026-08-07-push-notifications-design.md`).

---

## 1. Goals

- The project page (tasks, milestones, members, project metadata) picks up the other user's changes without a manual reload.
- Two people editing the same record can't silently clobber each other — a stale write is rejected, not merged or overwritten.
- Someone who currently has a project's page open doesn't also get a push notification for the same change — they're already seeing it live.
- Fix the underlying data-modeling issue that makes drag-and-drop reordering interact badly with per-record locking: order is currently a property of each row, when it's really a property of the collection.

## Non-goals

- **Real-time push (WebSockets/SSE)** — refresh stays poll-based, consistent with this app's no-background-worker, single-binary design (same reasoning as the push-notifications spec's §10).
- **Merge or re-apply flows for rejected conflicting edits** — a conflict discards the stale draft and shows the current data; it does not attempt to replay the user's edit on top of the new state.
- **Cross-client response-ordering guarantees** — background refresh and mutation responses are applied independently; an out-of-order network response could in theory cause a brief visual flicker. Deferred: not solved here, revisited only if actually observed in practice.
- **Dashboard-level background refresh** — only the currently-open project's page refreshes; the Dashboard's project list is unaffected until navigated to.
- **Presence indicators in the UI** (e.g. "so-and-so is viewing this project") — the presence signal introduced here (§5) is used purely to gate push notifications, not surfaced anywhere in the UI.

---

## 2. Root cause: order belongs to the collection, not the row

Today, `tasks.sort_order` and `milestones.sort_order` are plain integers, reassigned across every sibling on each reorder: `reorder_task`/`reorder_milestone` load the whole sibling set (all tasks in a project, or — in grouped view — all tasks sharing a milestone), redistribute the same slot values across the new order, and write every touched row in one transaction.

This is fine on its own, but it collides with per-record optimistic locking (§4): a single drag can rewrite `sort_order` on many rows at once, which has nothing to do with any of those rows' *content*. If reordering bumped the same lock token used for content edits, a drag by one person could spuriously invalidate a concurrent content edit by the other person on a completely different field, on any task in the affected scope — not just the one being dragged.

**Fix: fractional (gapped) ranking**, the standard technique for this class of problem (used by Trello, Linear, Notion, and others):

- `sort_order` values are spaced out on creation (e.g. 1000, 2000, 3000, ...) instead of contiguous.
- A drag computes the moved row's new rank as the midpoint of its new neighbors (or ±1000 past either end) and writes **exactly one row**.
- If no integer fits between two neighbors (rank space exhausted in that scope), the same request falls back inline to renumbering that scope with fresh gapped values — reusing today's existing full-reassignment logic, just spaced out — then places the moved row. This is a rebalance-on-demand: no scheduled job, no maintenance script, self-contained in whichever request happens to need it. Expected to be rare in practice at this app's scale.
- The external API is unchanged: the frontend still sends a target position (index among visible siblings) via the existing `PATCH /api/tasks/:id/reorder` / `PATCH /api/milestones/:id/reorder` endpoints; only the backend's internal computation and storage semantics change.
- Applies identically to `tasks.rs` and `milestones.rs` (milestones lack the grouped/scoped dimension tasks have, but use the same reassignment pattern otherwise).

Because a normal reorder now touches only the moved row, and that row's update is a plain `UPDATE tasks SET sort_order = ?` with no `version` column in its `SET` clause (§4), reordering structurally cannot conflict with a concurrent content edit — on the moved row or any sibling. No special-casing or exemption logic is needed; it falls out of the single-row write.

## 3. Migration

One new migration (`007_concurrency.sql`):

```sql
ALTER TABLE tasks ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE milestones ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE projects ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE project_watches ADD COLUMN last_seen_at DATETIME;
```

Existing `sort_order` values remain valid under gapped ranking without a backfill — a one-time renumbering isn't required; new gapped values only need to be assigned going forward as rows are touched, and the rebalance-on-demand fallback (§2) handles any scope that turns out to need it sooner than expected (e.g. if existing values are already densely packed).

## 4. Optimistic locking

- `version` on `projects`, `milestones`, `tasks`, starting at 1, incremented only by content-edit updates (never by reorder — see §2).
- Content-edit `PATCH` handlers change from an unconditional `UPDATE ... WHERE id = ?` to `UPDATE ... SET ..., version = version + 1 WHERE id = ? AND version = ?`, binding the version the client last saw. Zero rows affected means someone else's write landed first.
- Zero-rows-affected maps to a new `AppError::Conflict` variant → **409**, alongside the existing `Unauthorized`/`Forbidden`/`NotFound`/`BadRequest`/`Internal` variants in `src/error.rs`. The frontend's `ApiError` already carries `status`, so this needs no frontend error-handling changes to detect.
- `ProjectContext`'s mutation functions (`updateTask`, `updateMilestone`, `updateProject`) attach the version transparently, read from whatever the function currently holds in local state for that record — call sites (`TaskDetailModal`, `InlineEdit` usages, etc.) never construct or think about a version value themselves.
- **On a 409:** the stale draft is discarded, not preserved or replayed. `ProjectContext` catches the conflict, triggers a refetch of the current project state, and surfaces a lightweight, dismissible notice (e.g. "This was changed elsewhere — showing the latest version"). Because edit fields use uncontrolled inputs (§6), the field showing the rejected edit needs to be keyed by the record's `version` (or `id`+`version`) so the refetch's version bump forces React to remount it with the corrected `defaultValue` — otherwise the rejected edit would keep showing indefinitely in an unmounted-but-still-rendered input.
- Reorder endpoints never read or write `version` (§2) — reordering is never a source of a 409, and is never blocked by one.

## 5. Background refresh

- Scope: only the currently-open project's page — tasks, milestones, members, project metadata. The Dashboard's project list is untouched until it's navigated to.
- Mechanism mirrors the existing `versionWatch.ts` pattern: an interval timer of **45 seconds** while the tab is visible, an immediate refetch on `visibilitychange` regain, plus a refetch fired right after any of the user's own mutations resolves (so drift introduced by a concurrent reorder or edit self-heals quickly, not just on the next timer tick). 45s is short enough for the two-person case this app serves without adding meaningful load to the single-instance SQLite-backed server.
- Refreshed data fully replaces local state (`setTasks`/`setMilestones`/etc. with the fetched array) rather than merging field-by-field — this is what corrects any rank or version drift left over from someone else's concurrent action.
- **Presence heartbeat, piggybacked on the same requests:** background refresh's polling hits bump `project_watches.last_seen_at` (added in §3) for the requesting user, for that project — no new endpoint. `notify_watchers_inner` (`src/notifications.rs`) checks this before its existing debounce logic: if a watcher's `last_seen_at` is within the last **90 seconds** (2× the refresh interval, tolerating one slow or missed poll without prematurely sending a push), skip them entirely (no push sent, debounce state untouched) — they're clearly still on the page and will see the change via their own next refresh. Otherwise, today's actor-exclusion-plus-debounce behavior is unchanged. This is a deliberate separation from the existing "`GET /api/projects/:id` clears `notified_at`" behavior (still page-open-triggered only, unchanged) — presence and "have they acknowledged the pending push" are two different questions answered by two different columns.
- Deferred, not solved here: two independent async responses (a mutation's own response, and any refetch) racing and resolving out of order could in theory cause a brief visual revert until the next refresh corrects it again. Worth a lightweight sequence-number guard if it's ever actually observed; not built now.

## 6. Clobbering in-progress edits

No new mechanism is needed here — verified against the actual editing components rather than assumed:

- `InlineEdit.tsx` keeps its own `draft` state, seeded from the `value` prop only when editing starts, never re-synced while `editing` is true.
- `TaskDetailModal.tsx`'s title/description/due-date fields use `defaultValue` (uncontrolled), which React only applies at mount — a background refresh changing the underlying task object doesn't touch what's currently typed.
- The status/priority/milestone selects in the same modal are controlled but commit immediately on change, so there's no draft state in them to clobber.

This becomes a documented constraint for any new edit UI going forward (prefer uncontrolled inputs / internal draft state for anything with a save-on-blur or save-on-commit interaction), not new code to write. One useful side effect: because `task.version` is read fresh from context on every render rather than captured when editing starts, a background refresh landing mid-edit quietly keeps the eventual `PATCH`'s version token current — sitting on a field for a while doesn't cause a spurious conflict just because an unrelated field changed elsewhere in the meantime.

## 7. Testing

- **Backend:** unit tests for the rank-midpoint computation and the rebalance-trigger condition (pure functions, no DB); a test for the version-mismatch → 409 path on at least one entity type, exercising the pattern shared across projects/milestones/tasks.
- **Frontend:** component tests asserting an in-progress `InlineEdit`/modal field survives a simulated background refresh untouched, and that a 409 response discards the stale draft via refetch rather than reapplying it (verifying the version-keyed remount from §4).
- **Manual:** two-browser-session verification of the motivating scenario (drag a task in one session while editing its title in the other) and confirming no push notification arrives on a device that currently has the project open in the foreground.

## 8. Ops

No new services, no background jobs, no new deploy-tooling deltas — fits the existing single-binary/single-container model unchanged, consistent with the rest of this app's features.
