//! C7/C8 (2026-11-20): what each launch of a session had — its skills, its
//! tools — kept per task under `<data>/<folder>/<task>.json`, newest last.
//! A write that fails never stops a launch; callers only log it.

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Launches kept per task.
pub const KEPT: usize = 20;

/// The task's file; an id that is not a plain file name is kept under its
/// hash, so no id can point outside the folder.
pub fn file(data_dir: &Path, folder: &str, task_id: &str) -> PathBuf {
    let safe = !task_id.is_empty()
        && !task_id.starts_with('.')
        && task_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    let name = if safe {
        task_id.to_string()
    } else {
        Sha256::digest(task_id.as_bytes())[..6]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    data_dir.join(folder).join(format!("{name}.json"))
}

/// Every launch kept, oldest first; none when the file is missing or
/// unreadable. A launch this build does not understand (a newer one wrote
/// it) is left out, not the whole file.
pub fn read<T: DeserializeOwned>(path: &Path) -> Vec<T> {
    raw(path)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|launch| serde_json::from_value(launch).ok())
        .collect()
}

/// The launches as written; `None` when there is a file that is not a list.
fn raw(path: &Path) -> Option<Vec<serde_json::Value>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(_) => Some(Vec::new()),
    }
}

/// One more launch; only the last [`KEPT`] stay. Those this build does not
/// understand are written back as they were, and a file that is not a list
/// is set aside, not written over.
pub fn push<T: Serialize>(path: &Path, launch: T) -> Result<(), String> {
    let mut launches = match raw(path) {
        Some(launches) => launches,
        None => {
            std::fs::rename(path, path.with_extension("json.unreadable"))
                .map_err(|e| e.to_string())?;
            Vec::new()
        }
    };
    launches.push(serde_json::to_value(launch).map_err(|e| e.to_string())?);
    let skip = launches.len().saturating_sub(KEPT);
    let launches = &launches[skip..];
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let raw = serde_json::to_vec(launches).map_err(|e| e.to_string())?;
    super::atomic::write_atomic(path, &raw, super::atomic::FileMode::Private)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum Known {
        BuiltIn,
    }

    /// 2026-12-22: a word only a newer build knows used to drop the task's
    /// whole history on the next launch.
    #[test]
    fn what_a_newer_build_wrote_survives_an_older_one() {
        let dir = std::env::temp_dir().join(format!("aeroric-launch-{}", uuid::Uuid::new_v4()));
        let path = file(&dir, "log", "t1");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"["builtIn","pack"]"#).unwrap();
        assert_eq!(read::<Known>(&path), [Known::BuiltIn]);
        push(&path, Known::BuiltIn).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"["builtIn","pack","builtIn"]"#
        );

        std::fs::write(&path, "not json").unwrap();
        push(&path, Known::BuiltIn).unwrap();
        assert_eq!(read::<Known>(&path).len(), 1);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("json.unreadable")).unwrap(),
            "not json"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
