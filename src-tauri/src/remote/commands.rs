use tauri::{AppHandle, State};

use super::{RemoteState, RemoteStatus};

#[tauri::command]
pub async fn get_remote_status(state: State<'_, RemoteState>) -> Result<RemoteStatus, String> {
    Ok(state.status().await)
}

#[tauri::command]
pub async fn set_remote_enabled(
    app: AppHandle,
    state: State<'_, RemoteState>,
    enabled: bool,
) -> Result<RemoteStatus, String> {
    state.set_enabled(&app, enabled).await
}

#[tauri::command]
pub async fn regenerate_remote_pin(app: AppHandle, state: State<'_, RemoteState>) -> Result<RemoteStatus, String> {
    state.regenerate_pin(&app).await
}

#[tauri::command]
pub async fn remove_remote_phone(
    app: AppHandle,
    state: State<'_, RemoteState>,
    id: String,
) -> Result<RemoteStatus, String> {
    state.remove_phone(&app, &id).await
}
