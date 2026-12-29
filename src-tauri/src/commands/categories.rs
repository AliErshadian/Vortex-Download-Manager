use super::Manager;
use crate::database::models::Category;
use crate::engine::manager::NewCategory;
use crate::utils::Result;

#[tauri::command]
pub async fn list_categories(manager: Manager<'_>) -> Result<Vec<Category>> {
    manager.categories().await
}

#[tauri::command]
pub async fn create_category(manager: Manager<'_>, category: NewCategory) -> Result<Vec<Category>> {
    manager.create_category(category).await
}

#[tauri::command]
pub async fn delete_category(manager: Manager<'_>, id: String) -> Result<Vec<Category>> {
    manager.delete_category(&id).await
}
