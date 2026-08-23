use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use sqlx::QueryBuilder;

use crate::{
    auth::AuthUser,
    error::AppError,
    models::{
        AddMemberRequest, CreateProjectRequest, MilestoneSummary, Patch, Project, ProjectDetail,
        ProjectListItem, ProjectMember, ProjectStatus, UpdateMemberRoleRequest, UpdateProjectRequest,
    },
    AppState,
};

pub async fn list_projects(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
) -> Result<impl IntoResponse, AppError> {
    let projects: Vec<ProjectListItem> = sqlx::query_as(
        "SELECT p.id, p.name, p.description, p.status, p.target_date,
                p.created_at, p.updated_at,
                (SELECT COUNT(*) FROM project_members WHERE project_id = p.id) as member_count,
                (SELECT COUNT(*) FROM tasks t
                 WHERE t.project_id = p.id
                   AND t.status NOT IN ('done', 'cancelled')) as open_task_count
         FROM projects p
         JOIN project_members pm ON pm.project_id = p.id
         WHERE pm.user_id = ?
         ORDER BY p.created_at DESC",
    )
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(projects))
}

pub async fn create_project(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Json(payload): Json<CreateProjectRequest>,
) -> Result<impl IntoResponse, AppError> {
    let mut tx = state.pool.begin().await?;

    let result = sqlx::query(
        "INSERT INTO projects (name, description, target_date) VALUES (?, ?, ?)",
    )
    .bind(&payload.name)
    .bind(&payload.description)
    .bind(&payload.target_date)
    .execute(&mut *tx)
    .await?;

    let project_id = result.last_insert_rowid();

    sqlx::query(
        "INSERT INTO project_members (project_id, user_id, role) VALUES (?, ?, 'owner')",
    )
    .bind(project_id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    let project: Project = sqlx::query_as(
        "SELECT id, name, description, status, version, target_date, created_at, updated_at
         FROM projects WHERE id = ?",
    )
    .bind(project_id)
    .fetch_one(&state.pool)
    .await?;

    Ok((StatusCode::CREATED, Json(project)))
}

pub async fn get_project(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_member(&state.pool, project_id, user.id).await?;

    let project: Project = sqlx::query_as(
        "SELECT id, name, description, status, version, target_date, created_at, updated_at
         FROM projects WHERE id = ?",
    )
    .bind(project_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::NotFound)?;

    let milestones: Vec<MilestoneSummary> = sqlx::query_as(
        "SELECT m.id, m.name, m.description, m.status, m.target_date, m.due_date, m.sort_order, m.version,
                (SELECT COUNT(*) FROM tasks WHERE milestone_id = m.id) as task_count
         FROM milestones m
         WHERE m.project_id = ?
         ORDER BY m.sort_order, m.id",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;

    let watch: Option<(String,)> =
        sqlx::query_as("SELECT tier FROM project_watches WHERE project_id = ? AND user_id = ?")
            .bind(project_id)
            .bind(user.id)
            .fetch_optional(&state.pool)
            .await?;

    // Opening this project acknowledges any pending notification for it —
    // re-arms the watch so the next matching change notifies again (spec §4).
    sqlx::query(
        "UPDATE project_watches SET notified_at = NULL
         WHERE project_id = ? AND user_id = ? AND notified_at IS NOT NULL",
    )
    .bind(project_id)
    .bind(user.id)
    .execute(&state.pool)
    .await?;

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

    Ok(Json(ProjectDetail {
        project,
        milestones,
        my_watch_tier: watch.map(|(t,)| t),
    }))
}

fn status_change_requires_owner(status: &Option<ProjectStatus>) -> bool {
    status.is_some()
}

pub async fn update_project(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    Json(payload): Json<UpdateProjectRequest>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_writer(&state.pool, project_id, user.id).await?;
    if status_change_requires_owner(&payload.status) {
        crate::auth::require_owner(&state.pool, project_id, user.id).await?;
    }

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

    let project: Project = sqlx::query_as(
        "SELECT id, name, description, status, version, target_date, created_at, updated_at
         FROM projects WHERE id = ?",
    )
    .bind(project_id)
    .fetch_one(&state.pool)
    .await?;

    crate::notifications::notify_watchers(&state.pool, project_id, crate::models::Tier::All, user.id).await;

    Ok(Json(project))
}

pub async fn list_members(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_member(&state.pool, project_id, user.id).await?;

    let members: Vec<ProjectMember> = sqlx::query_as(
        "SELECT pm.user_id, u.username, u.email, pm.role
         FROM project_members pm
         JOIN users u ON u.id = pm.user_id
         WHERE pm.project_id = ?
         ORDER BY CASE pm.role WHEN 'owner' THEN 0 WHEN 'member' THEN 1 ELSE 2 END, u.username",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(members))
}

pub async fn add_member(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    Json(payload): Json<AddMemberRequest>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_owner(&state.pool, project_id, user.id).await?;

    let role = payload.role.as_deref().unwrap_or("member");

    sqlx::query(
        "INSERT INTO project_members (project_id, user_id, role) VALUES (?, ?, ?)",
    )
    .bind(project_id)
    .bind(payload.user_id)
    .bind(role)
    .execute(&state.pool)
    .await
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("UNIQUE constraint failed") {
            AppError::BadRequest("User is already a member".to_string())
        } else if msg.contains("FOREIGN KEY constraint failed") {
            AppError::NotFound
        } else {
            AppError::from(e)
        }
    })?;

    crate::notifications::notify_watchers(&state.pool, project_id, crate::models::Tier::All, user.id).await;

    Ok(StatusCode::CREATED)
}

pub async fn remove_member(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path((project_id, member_user_id)): Path<(i64, i64)>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_owner(&state.pool, project_id, user.id).await?;

    // Atomically delete the member unless they are the last owner, avoiding a
    // TOCTOU race between the "is last owner?" check and the DELETE.
    let result = sqlx::query(
        "DELETE FROM project_members
         WHERE project_id = ? AND user_id = ?
           AND (role != 'owner'
                OR (SELECT COUNT(*) FROM project_members
                    WHERE project_id = ? AND role = 'owner') > 1)",
    )
    .bind(project_id)
    .bind(member_user_id)
    .bind(project_id)
    .execute(&state.pool)
    .await?;

    if result.rows_affected() == 0 {
        // Either the member doesn't exist or they're the last owner.
        let exists: Option<(i64,)> = sqlx::query_as(
            "SELECT 1 FROM project_members WHERE project_id = ? AND user_id = ?",
        )
        .bind(project_id)
        .bind(member_user_id)
        .fetch_optional(&state.pool)
        .await?;
        return Err(if exists.is_some() {
            AppError::Forbidden // last owner — cannot remove
        } else {
            AppError::NotFound
        });
    }

    crate::notifications::notify_watchers(&state.pool, project_id, crate::models::Tier::All, user.id).await;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn update_member_role(
    AuthUser(user): AuthUser,
    State(state): State<AppState>,
    Path((project_id, member_user_id)): Path<(i64, i64)>,
    Json(payload): Json<UpdateMemberRoleRequest>,
) -> Result<impl IntoResponse, AppError> {
    crate::auth::require_owner(&state.pool, project_id, user.id).await?;

    // Atomically update the role unless doing so would demote the last
    // owner, avoiding a TOCTOU race between an "is last owner?" check and
    // the UPDATE — mirrors remove_member's guard style exactly.
    let result = sqlx::query(
        "UPDATE project_members
         SET role = ?
         WHERE project_id = ? AND user_id = ?
           AND (role != 'owner' OR ? = 'owner'
                OR (SELECT COUNT(*) FROM project_members
                    WHERE project_id = ? AND role = 'owner') > 1)",
    )
    .bind(&payload.role)
    .bind(project_id)
    .bind(member_user_id)
    .bind(&payload.role)
    .bind(project_id)
    .execute(&state.pool)
    .await?;

    if result.rows_affected() == 0 {
        // Either the member doesn't exist or they're the last owner.
        let exists: Option<(i64,)> = sqlx::query_as(
            "SELECT 1 FROM project_members WHERE project_id = ? AND user_id = ?",
        )
        .bind(project_id)
        .bind(member_user_id)
        .fetch_optional(&state.pool)
        .await?;
        return Err(if exists.is_some() {
            AppError::Forbidden // last owner — cannot demote
        } else {
            AppError::NotFound
        });
    }

    crate::notifications::notify_watchers(&state.pool, project_id, crate::models::Tier::All, user.id).await;

    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_change_requires_owner_true_when_status_present() {
        assert!(status_change_requires_owner(&Some(ProjectStatus::Archived)));
    }

    #[test]
    fn status_change_requires_owner_false_when_status_absent() {
        assert!(!status_change_requires_owner(&None::<ProjectStatus>));
    }

    async fn seed_project_with_milestone(pool: &sqlx::SqlitePool) -> i64 {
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
        sqlx::query("INSERT INTO milestones (id, project_id, name, sort_order) VALUES (1, 1, 'M1', 1000)")
            .execute(pool)
            .await
            .unwrap();
        1
    }

    /// `MilestoneSummary` carries a `version` column; a milestone query that
    /// omits it fails at runtime with `ColumnNotFound` (sqlx::FromRow resolves
    /// by name), turning every project-with-milestones fetch into a 500.
    #[tokio::test]
    async fn get_project_succeeds_when_project_has_a_milestone() {
        let pool = crate::db::test_pool().await;
        let project_id = seed_project_with_milestone(&pool).await;
        let state = crate::AppState { pool: pool.clone() };
        let user = crate::models::User {
            id: 1,
            username: "alice".to_string(),
            email: "alice@example.com".to_string(),
            password_hash: "hash".to_string(),
            created_at: None,
        };

        let result = get_project(
            crate::auth::AuthUser(user),
            axum::extract::State(state),
            axum::extract::Path(project_id),
        )
        .await;

        assert!(
            result.is_ok(),
            "get_project should succeed for a project with a milestone, got {:?}",
            result.err()
        );
    }
}
