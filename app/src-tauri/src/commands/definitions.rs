//! Declarations written from the app. The core checks the file the person last saw.

use notes_core::mapping::Coverage;
use notes_core::migrate::MigrationReport;
use notes_core::{
    ConceptCard, ConceptCheck, ConceptQuery, NewConcept, RelationDefinition, RelationDraft,
    RelationRename, RelationSchemas, SchemaFile, TypeDraft, TypeMatch,
};

use crate::*;

#[tauri::command]
pub(crate) async fn relation_definition(
    name: String,
    state: State<'_, AppState>,
) -> HostResult<RelationDefinition> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.relation_definition(&name)).await??)
}

#[tauri::command]
pub(crate) async fn relation_define(
    name: String,
    draft: RelationDraft,
    expected_hash: Option<String>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<RelationDefinition> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(
        spawn_blocking(move || session.define_relation(&name, &draft, expected_hash.as_deref()))
            .await??,
    )
}

#[tauri::command]
pub(crate) async fn relation_schemas(state: State<'_, AppState>) -> HostResult<RelationSchemas> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.relation_schemas()).await??)
}

#[tauri::command]
pub(crate) async fn relation_schema_save(
    name: String,
    entry: String,
    expected_hash: Option<String>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<RelationSchemas> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || {
        session.relation_schema_save(&name, &entry, expected_hash.as_deref())
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn relation_schema_delete(
    name: String,
    expected_hash: Option<String>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<RelationSchemas> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(
        spawn_blocking(move || session.relation_schema_delete(&name, expected_hash.as_deref()))
            .await??,
    )
}

#[tauri::command]
pub(crate) async fn relation_rename_plan(
    from: String,
    to: String,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<RelationRename> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.relation_rename_plan(&from, &to)).await??)
}

#[tauri::command]
pub(crate) async fn relation_rename(
    reviewed: RelationRename,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<MigrationReport> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.relation_rename(&reviewed)).await??)
}

#[tauri::command]
pub(crate) async fn schema_files(state: State<'_, AppState>) -> HostResult<Vec<SchemaFile>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.schema_files()).await??)
}

#[tauri::command]
pub(crate) async fn schema_file_save(
    file: String,
    text: String,
    expected_hash: Option<String>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<Vec<SchemaFile>> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(
        spawn_blocking(move || session.schema_file_save(&file, &text, expected_hash.as_deref()))
            .await??,
    )
}

#[tauri::command]
pub(crate) async fn schema_file_delete(
    file: String,
    expected_hash: String,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<Vec<SchemaFile>> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.schema_file_delete(&file, &expected_hash)).await??)
}

#[tauri::command]
pub(crate) async fn type_define(
    draft: TypeDraft,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.define_type(&draft)).await??)
}

#[tauri::command]
pub(crate) async fn type_match_counts(
    rules: Vec<TypeMatch>,
    state: State<'_, AppState>,
) -> HostResult<Vec<u32>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.type_match_counts(&rules)).await??)
}

#[tauri::command]
pub(crate) async fn concept_field_takes(
    current_note: String,
    field: String,
    state: State<'_, AppState>,
) -> HostResult<bool> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.field_takes_concepts(&current_note, &field)).await??)
}

#[tauri::command]
pub(crate) async fn concept_check(
    query: ConceptQuery,
    state: State<'_, AppState>,
) -> HostResult<ConceptCheck> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.concept_check(&query)).await??)
}

#[tauri::command]
pub(crate) async fn mapping_coverage(state: State<'_, AppState>) -> HostResult<Coverage> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.mapping_coverage()).await??)
}

#[tauri::command]
pub(crate) async fn concept_card(
    link: String,
    state: State<'_, AppState>,
) -> HostResult<Option<ConceptCard>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.concept_card(&link)).await??)
}

#[tauri::command]
pub(crate) async fn concept_add(
    concept: NewConcept,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.concept_add(&concept)).await??)
}
