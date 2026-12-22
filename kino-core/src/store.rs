use crate::models::{DebridKeys, InstalledAddon, KinoConfig, ProgressEntry, Result};
use chrono::Utc;
use std::path::{Path, PathBuf};
use tokio::sync::RwLock;

/// Thread-safe JSON persistence for Kino addons, library paths, and watch/read progress.
pub struct KinoStore {
    config_path: PathBuf,
    state: RwLock<KinoConfig>,
}

impl KinoStore {
    pub async fn load_or_init(data_dir: impl AsRef<Path>, default_library: impl AsRef<Path>) -> Result<Self> {
        let data_dir = data_dir.as_ref();
        tokio::fs::create_dir_all(data_dir).await?;
        let config_path = data_dir.join("kino_state.json");

        let config = if config_path.exists() {
            let raw = tokio::fs::read_to_string(&config_path).await?;
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            KinoConfig {
                library_dirs: vec![default_library.as_ref().to_string_lossy().to_string()],
                addons: Vec::new(),
                progress: Vec::new(),
                debrid: DebridKeys::default(),
            }
        };

        let store = Self {
            config_path,
            state: RwLock::new(config),
        };
        store.save().await?;
        Ok(store)
    }

    pub async fn snapshot(&self) -> KinoConfig {
        self.state.read().await.clone()
    }

    pub async fn upsert_addon(&self, addon: InstalledAddon) -> Result<()> {
        {
            let mut guard = self.state.write().await;
            if let Some(existing) = guard
                .addons
                .iter_mut()
                .find(|a| a.manifest.id == addon.manifest.id)
            {
                *existing = addon;
            } else {
                guard.addons.push(addon);
            }
        }
        self.save().await
    }

    pub async fn toggle_addon(&self, addon_id: &str, enabled: bool) -> Result<bool> {
        let changed = {
            let mut guard = self.state.write().await;
            if let Some(existing) = guard.addons.iter_mut().find(|a| a.manifest.id == addon_id) {
                existing.enabled = enabled;
                true
            } else {
                false
            }
        };
        if changed {
            self.save().await?;
        }
        Ok(changed)
    }

    pub async fn remove_addon(&self, addon_id: &str) -> Result<bool> {
        let removed = {
            let mut guard = self.state.write().await;
            let before = guard.addons.len();
            guard.addons.retain(|a| a.manifest.id != addon_id);
            guard.addons.len() != before
        };
        if removed {
            self.save().await?;
        }
        Ok(removed)
    }

    pub async fn upsert_progress(&self, mut entry: ProgressEntry) -> Result<()> {
        entry.updated_at = Utc::now().to_rfc3339();
        {
            let mut guard = self.state.write().await;
            guard.progress.retain(|p| p.media_id != entry.media_id);
            guard.progress.insert(0, entry);
            guard.progress.truncate(100);
        }
        self.save().await
    }

    pub async fn add_library_dir(&self, dir: String) -> Result<()> {
        {
            let mut guard = self.state.write().await;
            if !guard.library_dirs.contains(&dir) {
                guard.library_dirs.push(dir);
            }
        }
        self.save().await
    }

    pub async fn set_debrid_keys(&self, keys: DebridKeys) -> Result<()> {
        {
            let mut guard = self.state.write().await;
            guard.debrid = keys;
        }
        self.save().await
    }

    async fn save(&self) -> Result<()> {
        let snapshot = self.state.read().await.clone();
        let json = serde_json::to_string_pretty(&snapshot)?;
        tokio::fs::write(&self.config_path, json).await?;
        Ok(())
    }
}
