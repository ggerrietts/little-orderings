use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use sqlx::QueryBuilder;
use std::collections::HashMap;

use crate::{
    auth::AuthUser,
    error::AppError,
    models::{
        Assignee, AssignRequest, CreateTaskRequest, Patch, ReorderTaskRequest, Task,
        TaskWithAssignees, UpdateTaskRequest,
    },
    AppState,
};

// ── Helpers ───────────────────────────────────────────────────────────────────

use crate::routes::helpers::{project_id_for_milestone, project_id_for_task};

async fn get_full_task(
    pool: &sqlx::SqlitePool,
    task_id: i64,
) -> Result<TaskWithAssignees, AppError> {
    let task: Task = sqlx::query_as(
        "SELECT id, project_id, milestone_id, title, description, status, priority,
                due_date, sort_order, version, created_by, created_at, updated_at
         FROM tasks WHERE id = ?",
    )
    .bind(task_id)
    .fetch_optional(pool)
    .await?
    .ok_or(AppError::NotFound)?;

    let assignees: Vec<Assignee> = sqlx::query_as(
        "SELECT ta.user_id, u.username
         FROM task_assignments ta JOIN users u ON u.id = ta.user_id
         WHERE ta.task_id = ?",
    )
    .bind(task_id)
    .fetch_all(pool)
    .await?;

    Ok(TaskWithAssignees { task, assignees })
}

// ── Handlers ──────────────────────────────────────────────────────────────────

pub async fn list_tasks(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_member(&state.pool, project_id, user.id).await?;

    let tasks: Vec<Task> = sqlx::query_as(
        "SELECT id, project_id, milestone_id, title, description, status, priority,
                due_date, sort_order, version, created_by, created_at, updated_at
         FROM tasks WHERE project_id = ? ORDER BY sort_order, id",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;

    // Early return required: IN () with an empty list is invalid SQL, so the
    // batch assignee fetch below must not be reached when there are no tasks.
    if tasks.is_empty() {
        return Ok(Json(Vec::<TaskWithAssignees>::new()));
    }

    // Batch-fetch all assignees for these tasks in one query to avoid N+1.
    let task_ids: Vec<i64> = tasks.iter().map(|t| t.id).collect();
    let placeholders = task_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT ta.task_id, ta.user_id, u.username
         FROM task_assignments ta JOIN users u ON u.id = ta.user_id
         WHERE ta.task_id IN ({})",
        placeholders
    );
    let mut q = sqlx::query_as::<_, (i64, i64, String)>(&sql);
    for id in &task_ids {
        q = q.bind(*id);
    }
    let raw: Vec<(i64, i64, String)> = q.fetch_all(&state.pool).await?;

    let mut assignee_map: HashMap<i64, Vec<Assignee>> = HashMap::new();
    for (task_id, user_id, username) in raw {
        assignee_map
            .entry(task_id)
            .or_default()
            .push(Assignee { user_id, username });
    }

    let result: Vec<TaskWithAssignees> = tasks
        .into_iter()
        .map(|task| {
            let assignees = assignee_map.remove(&task.id).unwrap_or_default();
            TaskWithAssignees { task, assignees }
        })
        .collect();

    Ok(Json(result))
}

pub async fn create_task(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    Json(payload): Json<CreateTaskRequest>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_writer(&state.pool, project_id, user.id).await?;

    // If a milestone was specified, it must belong to this project.
    if let Some(milestone_id) = payload.milestone_id {
        let milestone_project_id =
            project_id_for_milestone(&state.pool, milestone_id).await?;
        if milestone_project_id != project_id {
            return Err(AppError::BadRequest(
                "Milestone does not belong to this project".to_string(),
            ));
        }
    }

    let priority = payload.priority.as_ref().map(|p| p.as_str()).unwrap_or("normal");

    let mut tx = state.pool.begin().await?;

    let (next_order,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(MAX(sort_order), 0) + 1000 FROM tasks WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_one(&mut *tx)
    .await?;

    let result = sqlx::query(
        "INSERT INTO tasks (project_id, milestone_id, title, description, priority, due_date, sort_order, created_by)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(project_id)
    .bind(payload.milestone_id)
    .bind(&payload.title)
    .bind(&payload.description)
    .bind(priority)
    .bind(&payload.due_date)
    .bind(next_order)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;

    let task_id = result.last_insert_rowid();
    tx.commit().await?;

    crate::notifications::notify_watchers(
        &state.pool,
        project_id,
        crate::models::Tier::TaskMilestones,
        user.id,
    )
    .await;

    let task = get_full_task(&state.pool, task_id).await?;
    Ok((StatusCode::CREATED, Json(task)))
}

pub async fn update_task(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(task_id): Path<i64>,
    Json(payload): Json<UpdateTaskRequest>,
) -> Result<impl IntoResponse, AppError> {
    let project_id = project_id_for_task(&state.pool, task_id).await?;
    crate::auth::require_writer(&state.pool, project_id, user.id).await?;

    if let Patch::Value(milestone_id) = &payload.milestone_id {
        let milestone_project_id =
            project_id_for_milestone(&state.pool, *milestone_id).await?;
        if milestone_project_id != project_id {
            return Err(AppError::BadRequest(
                "Milestone does not belong to this project".to_string(),
            ));
        }
    }

    let (old_status,): (String,) = sqlx::query_as("SELECT status FROM tasks WHERE id = ?")
        .bind(task_id)
        .fetch_one(&state.pool)
        .await?;

    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "UPDATE tasks SET updated_at = CURRENT_TIMESTAMP, version = version + 1",
    );
    if let Some(ref v) = payload.title {
        qb.push(", title = ").push_bind(v);
    }
    match &payload.description {
        Patch::Value(v) => { qb.push(", description = ").push_bind(v); }
        Patch::Null => { qb.push(", description = NULL"); }
        Patch::Missing => {}
    }
    if let Some(ref v) = payload.status {
        qb.push(", status = ").push_bind(v.as_str());
    }
    if let Some(ref v) = payload.priority {
        qb.push(", priority = ").push_bind(v.as_str());
    }
    match &payload.due_date {
        Patch::Value(v) => { qb.push(", due_date = ").push_bind(v); }
        Patch::Null => { qb.push(", due_date = NULL"); }
        Patch::Missing => {}
    }
    match &payload.milestone_id {
        Patch::Value(v) => { qb.push(", milestone_id = ").push_bind(v); }
        Patch::Null => { qb.push(", milestone_id = NULL"); }
        Patch::Missing => {}
    }
    qb.push(" WHERE id = ").push_bind(task_id);
    qb.push(" AND version = ").push_bind(payload.version);
    let result = qb.build().execute(&state.pool).await?;
    if result.rows_affected() == 0 {
        return Err(AppError::Conflict("This task was changed by someone else".to_string()));
    }

    let became_done = old_status != "done"
        && matches!(payload.status, Some(crate::models::TaskStatus::Done));
    let event_tier = if became_done {
        crate::models::Tier::TaskMilestones
    } else {
        crate::models::Tier::All
    };
    crate::notifications::notify_watchers(&state.pool, project_id, event_tier, user.id).await;

    Ok(Json(get_full_task(&state.pool, task_id).await?))
}

pub async fn delete_task(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(task_id): Path<i64>,
) -> Result<impl IntoResponse, AppError> {
    let project_id = project_id_for_task(&state.pool, task_id).await?;
    crate::auth::require_writer(&state.pool, project_id, user.id).await?;

    sqlx::query("DELETE FROM tasks WHERE id = ?")
        .bind(task_id)
        .execute(&state.pool)
        .await?;

    crate::notifications::notify_watchers(&state.pool, project_id, crate::models::Tier::All, user.id).await;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn assign_user(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(task_id): Path<i64>,
    Json(payload): Json<AssignRequest>,
) -> Result<impl IntoResponse, AppError> {
    let project_id = project_id_for_task(&state.pool, task_id).await?;
    crate::auth::require_writer(&state.pool, project_id, user.id).await?;

    // The assignee must also be a project member.
    crate::auth::require_member(&state.pool, project_id, payload.user_id)
        .await
        .map_err(|_| AppError::BadRequest("User is not a project member".to_string()))?;

    sqlx::query("INSERT INTO task_assignments (task_id, user_id) VALUES (?, ?)")
        .bind(task_id)
        .bind(payload.user_id)
        .execute(&state.pool)
        .await
        .map_err(|e| {
            if e.to_string().contains("UNIQUE constraint failed") {
                AppError::BadRequest("User already assigned".to_string())
            } else {
                AppError::from(e)
            }
        })?;

    crate::notifications::notify_watchers(&state.pool, project_id, crate::models::Tier::All, user.id).await;

    Ok((StatusCode::CREATED, Json(get_full_task(&state.pool, task_id).await?)))
}

pub async fn unassign_user(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path((task_id, target_user_id)): Path<(i64, i64)>,
) -> Result<impl IntoResponse, AppError> {
    let project_id = project_id_for_task(&state.pool, task_id).await?;
    crate::auth::require_writer(&state.pool, project_id, user.id).await?;

    // Intentionally idempotent: unassigning a user who was never assigned
    // returns 204 rather than 404, matching REST convention for DELETE.
    sqlx::query("DELETE FROM task_assignments WHERE task_id = ? AND user_id = ?")
        .bind(task_id)
        .bind(target_user_id)
        .execute(&state.pool)
        .await?;

    crate::notifications::notify_watchers(&state.pool, project_id, crate::models::Tier::All, user.id).await;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn reorder_task(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(task_id): Path<i64>,
    Json(payload): Json<ReorderTaskRequest>,
) -> Result<impl IntoResponse, AppError> {
    let project_id = project_id_for_task(&state.pool, task_id).await?;
    crate::auth::require_writer(&state.pool, project_id, user.id).await?;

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
            // Rare: no rank space left for the moved task within its scope.
            // Renumbering only the scope would abandon every out-of-scope
            // task's relative order — a correctness regression from the
            // pre-fractional-rank behavior, which always kept everything
            // outside the reorder's scope completely undisturbed. Instead,
            // rebalance the WHOLE PROJECT: take its current global order,
            // replace the scope's occupants of their existing slots with the
            // new scope order (every non-scope task keeps its exact relative
            // position), then assign fresh gapped ranks to everyone.
            //
            // In flat mode `ordered_ids` already IS the whole project, so
            // this reduces to renumbering `ordered_ids` in order, exactly as
            // before.
            let global: Vec<(i64, i64)> = sqlx::query_as(
                "SELECT id, sort_order FROM tasks WHERE project_id = ? ORDER BY sort_order, id",
            )
            .bind(project_id)
            .fetch_all(&mut *tx)
            .await?;

            let scope_ids: std::collections::HashSet<i64> = ordered_ids.iter().cloned().collect();
            let mut new_scope_order = ordered_ids.iter();
            let full_order: Vec<i64> = global
                .iter()
                .map(|(id, _)| *id)
                .map(|id| {
                    if scope_ids.contains(&id) {
                        *new_scope_order
                            .next()
                            .expect("scope slot count in global order matches ordered_ids length")
                    } else {
                        id
                    }
                })
                .collect();

            for (i, id) in full_order.iter().enumerate() {
                let rank = (i as i64 + 1) * crate::ranking::RANK_GAP;
                sqlx::query("UPDATE tasks SET sort_order = ? WHERE id = ?")
                    .bind(rank)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            full_order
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
}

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

    async fn seed_scoped_rebalance_scenario(pool: &sqlx::SqlitePool) -> (i64, i64) {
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
        sqlx::query("INSERT INTO milestones (id, project_id, name, sort_order) VALUES (1, 1, 'M', 1000)")
            .execute(pool)
            .await
            .unwrap();
        // A (id 10) and B (id 11) share milestone 1, with adjacent ranks
        // (no room between them — forces the rebalance fallback on any
        // reorder between them). O (id 12) has no milestone and sits
        // after both in the current global order.
        sqlx::query("INSERT INTO tasks (id, project_id, milestone_id, title, created_by, sort_order) VALUES (10, 1, 1, 'A', 1, 1)")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tasks (id, project_id, milestone_id, title, created_by, sort_order) VALUES (11, 1, 1, 'B', 1, 2)")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tasks (id, project_id, milestone_id, title, created_by, sort_order) VALUES (12, 1, NULL, 'O', 1, 3)")
            .execute(pool)
            .await
            .unwrap();
        (1, 11) // (project_id, moved task id = B)
    }

    #[tokio::test]
    async fn scoped_rebalance_preserves_out_of_scope_task_relative_order() {
        let pool = crate::db::test_pool().await;
        let (project_id, task_id) = seed_scoped_rebalance_scenario(&pool).await;
        let state = crate::AppState { pool: pool.clone() };
        let user = crate::models::User {
            id: 1,
            username: "alice".to_string(),
            email: "alice@example.com".to_string(),
            password_hash: "hash".to_string(),
            created_at: None,
        };

        // Move B (id 11) to the front of its milestone's scope. A and B are
        // adjacent ranks (1, 2) with no room between them, so this forces
        // the rebalance fallback.
        let result = reorder_task(
            crate::auth::AuthUser(user),
            axum::extract::State(state),
            axum::extract::Path(task_id),
            axum::Json(ReorderTaskRequest { sort_order: 0, scoped: true }),
        )
        .await;
        assert!(result.is_ok(), "reorder should succeed, got {:?}", result.err());

        let final_order: Vec<(i64,)> =
            sqlx::query_as("SELECT id FROM tasks WHERE project_id = ? ORDER BY sort_order, id")
                .bind(project_id)
                .fetch_all(&pool)
                .await
                .unwrap();
        let ids: Vec<i64> = final_order.into_iter().map(|(id,)| id).collect();

        // B moved to the front of its scope (now before A), and O — which
        // was NOT part of the reorder — must still come after BOTH A and B,
        // exactly as it did before this reorder (it was last in the
        // project's global order, and must remain last).
        assert_eq!(
            ids,
            vec![11, 10, 12],
            "out-of-scope task O (id 12) must stay last, not jump to the front \
             just because the rebalanced scope's fresh ranks happen to be \
             larger than O's old rank"
        );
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
