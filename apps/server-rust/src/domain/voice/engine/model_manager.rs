use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::contracts::{ModelManifest, ProviderCategory, VoiceError};

/// Explicit lifecycle status of a managed Voice Engine model — never conflates
/// "file exists on disk" (`Installed`) with validated/active operational status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelLifecycleStatus {
    NotInstalled,
    Downloading,
    Validating,
    Installed,
    Active,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ManagedModelRecord {
    pub manifest: ModelManifest,
    pub status: ModelLifecycleStatus,
    pub validation_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelStorageSummary {
    pub total_bytes: u64,
    pub installed_count: usize,
    pub active_count: usize,
    pub by_category_bytes: BTreeMap<String, u64>,
}

/// Centralized pure-domain Voice Engine model manager supporting VAD, KWS, STT, and TTS
/// with safe model switching + rollback, active-model deletion protection, and disk accounting.
#[derive(Debug, Default)]
pub struct ModelManager {
    models: BTreeMap<(ProviderCategory, String), ManagedModelRecord>,
    active_by_category: BTreeMap<ProviderCategory, String>,
}

impl ModelManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_manifest(
        &mut self,
        manifest: ModelManifest,
        status: ModelLifecycleStatus,
        validation_error: Option<String>,
    ) {
        let key = (manifest.category, manifest.id.clone());
        if status == ModelLifecycleStatus::Active {
            self.active_by_category
                .insert(manifest.category, manifest.id.clone());
        }
        self.models.insert(
            key,
            ManagedModelRecord {
                manifest,
                status,
                validation_error,
            },
        );
    }

    #[must_use]
    pub fn list(&self, category: Option<ProviderCategory>) -> Vec<ManagedModelRecord> {
        self.models
            .values()
            .filter(|rec| category.is_none_or(|c| rec.manifest.category == c))
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn active_model_id(&self, category: ProviderCategory) -> Option<&str> {
        self.active_by_category.get(&category).map(String::as_str)
    }

    /// Switches the active model for `category` using a fallible `validator` closure.
    /// If validation or loading fails, the previous active model remains untouched (safe rollback).
    pub fn switch_active_model<F>(
        &mut self,
        category: ProviderCategory,
        target_model_id: &str,
        validator: F,
    ) -> Result<ManagedModelRecord, VoiceError>
    where
        F: FnOnce(&ModelManifest) -> Result<(), String>,
    {
        self.switch_active_model_with_diagnostic(category, target_model_id, |manifest| {
            validator(manifest).map_err(|reason| {
                VoiceError::recoverable(&manifest.provider, reason).context(
                    "model_manager",
                    Some(target_model_id),
                    None,
                )
            })
        })
    }

    pub fn switch_active_model_with_diagnostic<F>(
        &mut self,
        category: ProviderCategory,
        target_model_id: &str,
        validator: F,
    ) -> Result<ManagedModelRecord, VoiceError>
    where
        F: FnOnce(&ModelManifest) -> Result<(), VoiceError>,
    {
        let key = (category, target_model_id.to_owned());
        let manifest = self
            .models
            .get(&key)
            .ok_or_else(|| {
                VoiceError::recoverable(
                    "model_manager",
                    format!("Modelo '{target_model_id}' não registrado"),
                )
                .context("model_manager", Some(target_model_id), None)
            })?
            .manifest
            .clone();

        if let Some(rec) = self.models.get_mut(&key) {
            rec.status = ModelLifecycleStatus::Validating;
        }

        if let Err(error) = validator(&manifest) {
            if let Some(rec) = self.models.get_mut(&key) {
                rec.status = ModelLifecycleStatus::Failed;
                rec.validation_error = Some(error.technical_details.clone());
            }
            // Previous active model stays Active (automatic rollback).
            return Err(error.context("model_manager", Some(target_model_id), None));
        }

        if let Some(prev_id) = self.active_by_category.get(&category).cloned()
            && prev_id != target_model_id
            && let Some(prev) = self.models.get_mut(&(category, prev_id))
            && prev.status == ModelLifecycleStatus::Active
        {
            prev.status = ModelLifecycleStatus::Installed;
        }

        self.active_by_category
            .insert(category, target_model_id.to_owned());
        let rec = self.models.get_mut(&key).ok_or_else(|| {
            VoiceError::fatal("model_manager", "Modelo desapareceu durante troca")
        })?;
        rec.status = ModelLifecycleStatus::Active;
        rec.validation_error = None;
        Ok(rec.clone())
    }

    /// Prevents deleting the currently active model or a model mid-download.
    pub fn ensure_deletable(
        &self,
        category: ProviderCategory,
        model_id: &str,
    ) -> Result<(), VoiceError> {
        if self
            .active_by_category
            .get(&category)
            .is_some_and(|active| active == model_id)
        {
            return Err(VoiceError::recoverable(
                "model_manager",
                format!(
                    "Não é possível remover o modelo ativo '{model_id}'; troque o modelo ativo antes de excluir"
                ),
            ));
        }
        if let Some(rec) = self.models.get(&(category, model_id.to_owned()))
            && rec.status == ModelLifecycleStatus::Downloading
        {
            return Err(VoiceError::recoverable(
                "model_manager",
                format!("Não é possível remover o modelo '{model_id}' durante download"),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn storage_summary(&self) -> ModelStorageSummary {
        let mut summary = ModelStorageSummary::default();
        for rec in self.models.values() {
            let occupies_disk = matches!(
                rec.status,
                ModelLifecycleStatus::Installed
                    | ModelLifecycleStatus::Active
                    | ModelLifecycleStatus::Validating
            );
            if occupies_disk {
                summary.installed_count += 1;
                summary.total_bytes = summary.total_bytes.saturating_add(rec.manifest.disk_bytes);
                let cat_key = format!("{:?}", rec.manifest.category).to_ascii_lowercase();
                *summary.by_category_bytes.entry(cat_key).or_insert(0) += rec.manifest.disk_bytes;
            }
            if rec.status == ModelLifecycleStatus::Active {
                summary.active_count += 1;
            }
        }
        summary
    }
}
