//! Department and item keys. Both are read per request; nothing is cached between requests.

use crate::crypto::{DataKey, place};
use crate::error::{AppError, Result};
use crate::state::AppState;
use sqlx::PgConnection;
use uuid::Uuid;

pub async fn department(conn: &mut PgConnection, state: &AppState, id: Uuid) -> Result<DataKey> {
    let wrapped: Vec<u8> = sqlx::query_scalar("SELECT wrapped_dek FROM departments WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(AppError::not_found)?;
    state.master.unwrap_department(id, &wrapped)
}

pub fn wrap_item(department: &DataKey, item: Uuid, key: &DataKey) -> Result<Vec<u8>> {
    department.wrap(place("items", "wrapped_key", &item.to_string(), Some(item)), key)
}

/// Fails with item_disposed when the key has been destroyed.
pub async fn item(conn: &mut PgConnection, state: &AppState, department_id: Uuid, item: Uuid) -> Result<DataKey> {
    let wrapped: Option<Vec<u8>> = sqlx::query_scalar("SELECT wrapped_key FROM items WHERE id = $1 AND department_id = $2")
        .bind(item)
        .bind(department_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(AppError::not_found)?;
    let Some(wrapped) = wrapped else {
        return Err(AppError::conflict("item_disposed", "This item was disposed of. Its content no longer exists."));
    };
    let parent = department(conn, state, department_id).await?;
    unwrap_item(&parent, item, &wrapped)
}

pub fn unwrap_item(department: &DataKey, item: Uuid, wrapped: &[u8]) -> Result<DataKey> {
    department.unwrap(place("items", "wrapped_key", &item.to_string(), Some(item)), wrapped)
}
