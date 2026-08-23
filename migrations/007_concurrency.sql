-- Optimistic-locking version counters for content edits, and a presence
-- heartbeat column used to suppress push notifications for watchers who
-- are actively viewing a project (see docs/superpowers/specs/2026-08-21-concurrent-usage-design.md).

ALTER TABLE projects ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE milestones ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE tasks ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE project_watches ADD COLUMN last_seen_at DATETIME;
