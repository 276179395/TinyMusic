//! 配置中只存随机引用。写入、读回核对并原子替换配置后，才清理上一版凭据。
use super::{normalize_settings, Settings};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::Path};

const SERVICE: &str = "com.tinymusic.app";
const UNAVAILABLE: &str = "无法访问系统凭据存储，请解锁系统钥匙串后重试。";
pub(super) const FIELDS: [&str; 3] = ["webdav_password", "s3_access_key", "s3_secret_key"];

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Vault {
    #[serde(default)]
    ids: [Option<String>; 3],
    #[serde(skip)]
    pub warning: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct DiskSettings {
    #[serde(flatten)]
    settings: Settings,
    #[serde(default)]
    credentials: Vault,
}

trait Store {
    fn read(&self, id: &str) -> Result<String, String>;
    fn write(&self, id: &str, secret: &str) -> Result<(), String>;
    fn remove(&self, id: &str) -> Result<(), String>;
}

struct System;
fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, id).map_err(|_| UNAVAILABLE.to_owned())
}

impl Store for System {
    fn read(&self, id: &str) -> Result<String, String> {
        entry(id)?
            .get_password()
            .map_err(|_| UNAVAILABLE.to_owned())
    }
    fn write(&self, id: &str, secret: &str) -> Result<(), String> {
        entry(id)?
            .set_password(secret)
            .map_err(|_| UNAVAILABLE.to_owned())
    }
    fn remove(&self, id: &str) -> Result<(), String> {
        match entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(UNAVAILABLE.to_owned()),
        }
    }
}

impl Settings {
    fn secrets(&self) -> [&str; 3] {
        [
            &self.webdav_password,
            &self.s3_access_key,
            &self.s3_secret_key,
        ]
    }

    fn secrets_mut(&mut self) -> [&mut String; 3] {
        [
            &mut self.webdav_password,
            &mut self.s3_access_key,
            &mut self.s3_secret_key,
        ]
    }

    // IPC 中省略已保存的字段，未设置的字段返回空字符串。绝不回传凭据值或引用。
    pub(super) fn public_settings(&self) -> Result<serde_json::Value, String> {
        let mut out = serde_json::to_value(self).map_err(|e| e.to_string())?;
        for (i, secret) in self.secrets().iter().enumerate() {
            if secret.is_empty() && self.vault.ids[i].is_none() {
                out[FIELDS[i]] = "".into();
            }
        }
        if let Some(message) = &self.vault.warning {
            out["credential_warning"] = message.clone().into();
        }
        Ok(out)
    }

    pub(super) fn keep_secrets(&mut self, current: &Settings, keep: [bool; 3]) {
        let mut vault = current.vault.clone();
        for (i, field) in self.secrets_mut().into_iter().enumerate() {
            if keep[i] {
                *field = current.secrets()[i].to_owned();
            } else if field.is_empty() {
                // 钥匙串锁定时内存中的值也为空。显式清除后不能再按旧引用取回。
                vault.ids[i] = None;
            }
        }
        self.vault = vault;
    }
}

pub(super) fn load(dir: &Path) -> Result<Settings, String> {
    load_from(dir, &System)
}

fn load_from(dir: &Path, store: &impl Store) -> Result<Settings, String> {
    let bytes = match std::fs::read(dir.join("settings.json")) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(format!("读取设置失败：{e}")),
    };
    let DiskSettings {
        mut settings,
        credentials,
    } = serde_json::from_slice(&bytes).map_err(|_| "设置文件格式错误，已保留原文件")?;
    let normalized = normalize_settings(&mut settings);
    let mut migrate = false;
    for (i, field) in settings.secrets_mut().into_iter().enumerate() {
        if let Some(id) = &credentials.ids[i] {
            field.clear();
            if let Ok(value) = store.read(id) {
                *field = value;
            }
        } else if !field.is_empty() {
            migrate = true;
        }
    }
    settings.vault = credentials;
    if settings
        .secrets()
        .iter()
        .zip(&settings.vault.ids)
        .any(|(s, id)| s.is_empty() && id.is_some())
    {
        settings.vault.warning = Some(UNAVAILABLE.to_owned());
    } else if migrate || normalized {
        let old = settings.clone();
        if let Err(error) = save_to(dir, &old, &mut settings, store) {
            settings.vault.warning = Some(format!("设置迁移未完成，已保留原文件。{error}"));
        }
    }
    Ok(settings)
}

pub(super) fn save(dir: &Path, old: &Settings, next: &mut Settings) -> Result<(), String> {
    save_to(dir, old, next, &System)
}

fn save_to(
    dir: &Path,
    old: &Settings,
    next: &mut Settings,
    store: &impl Store,
) -> Result<(), String> {
    let mut vault = next.vault.clone();
    vault.warning = None;
    let mut created = Vec::new();
    let result = (|| {
        for (i, value) in next.secrets_mut().into_iter().enumerate() {
            let previous = old.secrets()[i];
            // 启动时钥匙串锁定，解锁后点“测试连接”即可恢复，无需重启。
            if previous.is_empty() && value.is_empty() {
                if let Some(id) = &vault.ids[i] {
                    match store.read(id) {
                        Ok(secret) => *value = secret,
                        Err(_) => vault.warning = Some(UNAVAILABLE.to_owned()),
                    }
                    continue;
                }
            }
            if value.is_empty() {
                vault.ids[i] = None;
            } else if value.as_str() != previous || vault.ids[i].is_none() {
                let mut bytes = [0; 16];
                getrandom::fill(&mut bytes).map_err(|_| "无法生成凭据标识")?;
                let id = format!("{:032x}", u128::from_be_bytes(bytes));
                store.write(&id, value)?;
                created.push(id.clone());
                if store.read(&id)? != *value {
                    return Err("系统凭据存储校验失败".to_owned());
                }
                vault.ids[i] = Some(id);
            }
        }
        let disk = DiskSettings {
            settings: next.clone(),
            credentials: vault.clone(),
        };
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut temp, &disk).map_err(|e| e.to_string())?;
        temp.flush().map_err(|e| e.to_string())?;
        temp.as_file().sync_all().map_err(|e| e.to_string())?;
        temp.persist(dir.join("settings.json"))
            .map_err(|e| e.error.to_string())?;
        Ok(())
    })();
    if let Err(error) = result {
        for id in created {
            let _ = store.remove(&id);
        }
        return Err(error);
    }
    for id in old.vault.ids.iter().flatten() {
        if !vault.ids.iter().flatten().any(|new| new == id) && store.remove(id).is_err() {
            vault.warning = Some("旧凭据未能从系统凭据存储中移除。".to_owned());
        }
    }
    next.vault = vault;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap, fs};

    #[derive(Default)]
    struct Mock {
        values: RefCell<HashMap<String, String>>,
        locked: bool,
    }

    impl Store for Mock {
        fn read(&self, id: &str) -> Result<String, String> {
            if self.locked {
                return Err(UNAVAILABLE.into());
            }
            self.values
                .borrow()
                .get(id)
                .cloned()
                .ok_or_else(|| UNAVAILABLE.into())
        }
        fn write(&self, id: &str, value: &str) -> Result<(), String> {
            self.values
                .borrow_mut()
                .insert(id.to_owned(), value.to_owned());
            Ok(())
        }
        fn remove(&self, id: &str) -> Result<(), String> {
            self.values.borrow_mut().remove(id);
            Ok(())
        }
    }

    fn legacy(dir: &Path) {
        let mut old = serde_json::to_value(Settings::default()).unwrap();
        old["webdav_password"] = "test-dav-password".into();
        old["s3_access_key"] = "test-access-id".into();
        old["s3_secret_key"] = "test-s3-secret".into();
        fs::write(dir.join("settings.json"), old.to_string()).unwrap();
    }

    fn roundtrip(store: &impl Store) {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        legacy(dir);
        let migrated = load_from(dir, store).unwrap();
        assert!(
            migrated.vault.warning.is_none(),
            "{:?}",
            migrated.vault.warning
        );
        let file = fs::read_to_string(dir.join("settings.json")).unwrap();
        let public = migrated.public_settings().unwrap();
        for (i, secret) in migrated.secrets().iter().enumerate() {
            assert!(!secret.is_empty() && !file.contains(secret));
            assert!(public.get(FIELDS[i]).is_none());
        }
        assert!(public.get("credentials").is_none());
        assert!(!FIELDS.iter().any(|name| file.contains(name)));
        let restored = load_from(dir, store).unwrap();
        assert_eq!(restored.secrets(), migrated.secrets());
        let mut next: Settings = serde_json::from_value(public).unwrap();
        next.keep_secrets(&restored, [true; 3]);
        next.default_quality = "standard".into();
        save_to(dir, &restored, &mut next, store).unwrap();
        assert_eq!(next.vault.ids, restored.vault.ids);
        let mut changed = next.clone();
        changed.webdav_password = "new-dav-password".into();
        changed.s3_secret_key.clear();
        save_to(dir, &next, &mut changed, store).unwrap();
        let restarted = load_from(dir, store).unwrap();
        assert_eq!(
            restarted.secrets(),
            ["new-dav-password", "test-access-id", ""]
        );
        save_to(dir, &restarted, &mut Settings::default(), store).unwrap();
    }

    #[test]
    fn migration_restart_replace_and_clear() {
        let store = Mock::default();
        roundtrip(&store);
        assert!(store.values.borrow().is_empty());
    }

    #[test]
    fn locked_store_preserves_legacy_file_and_existing_references() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.join("settings.json");
        legacy(dir);
        let before = fs::read(&path).unwrap();
        let mut store = Mock {
            locked: true,
            ..Default::default()
        };
        let failed = load_from(dir, &store).unwrap();
        assert!(failed.vault.warning.is_some());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(store.values.borrow().is_empty());
        store.locked = false;
        let initial = load_from(dir, &store).unwrap();
        store.locked = true;
        let locked = load_from(dir, &store).unwrap();
        assert!(locked.vault.warning.is_some());
        let mut next = locked.clone();
        next.close_to_tray = !next.close_to_tray;
        save_to(dir, &locked, &mut next, &store).unwrap();
        store.locked = false;
        let mut unlocked = next.clone();
        save_to(dir, &next, &mut unlocked, &store).unwrap();
        assert!(unlocked.vault.warning.is_none());
        assert_eq!(unlocked.secrets(), initial.secrets());
        assert_eq!(load_from(dir, &store).unwrap().secrets(), initial.secrets());
    }

    #[test]
    fn explicit_clear_while_locked_does_not_restore_the_old_password() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Mock::default();
        legacy(dir.path());
        let initial = load_from(dir.path(), &store).unwrap();
        store.locked = true;
        let locked = load_from(dir.path(), &store).unwrap();
        let mut next: Settings = serde_json::from_value(locked.public_settings().unwrap()).unwrap();
        next.keep_secrets(&locked, [false, true, true]);
        store.locked = false;
        save_to(dir.path(), &locked, &mut next, &store).unwrap();
        let restored = load_from(dir.path(), &store).unwrap();
        assert_eq!(restored.public_settings().unwrap()["webdav_password"], "");
        assert_eq!(restored.s3_access_key, initial.s3_access_key);
        assert_eq!(restored.s3_secret_key, initial.s3_secret_key);
        assert_eq!(store.values.borrow().len(), 2);
    }

    #[test]
    fn failed_file_publish_rolls_back_new_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let store = Mock::default();
        legacy(dir.path());
        let old = load_from(dir.path(), &store).unwrap();
        let mut next = old.clone();
        next.s3_secret_key = "replacement".into();
        let bad_dir = dir.path().join("settings.json");
        assert!(save_to(&bad_dir, &old, &mut next, &store).is_err());
        assert_eq!(store.values.borrow().len(), 3);
        assert_eq!(
            load_from(dir.path(), &store).unwrap().secrets(),
            old.secrets()
        );
    }

    #[test]
    #[ignore = "requires a private unlocked test keyring"]
    fn system_store_roundtrip() {
        roundtrip(&System);
    }
}
