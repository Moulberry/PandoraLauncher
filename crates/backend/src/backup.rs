use std::{collections::HashSet, ffi::OsString, fs, io, path::{Path, PathBuf}, sync::{Arc, RwLock}};

use bridge::handle::FrontendHandle;

use crate::BackendState;

/// The backup folder chosen in the settings, used to back up instances automatically after they close
static BACKUP_FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

pub async fn set_backup_folder(backend: Arc<BackendState>, folder: PathBuf) {
    *BACKUP_FOLDER.write().unwrap() = Some(folder.clone());
    restore_instances(backend, folder, false).await;
}

/// Remembers that the instance folder `instance_dir` was deleted or renamed on this computer, so it isn't restored from the backup folder on the next start
pub fn mark_deleted(backend: &BackendState, instance_dir: &Path) {
    if let Some(name) = instance_dir.file_name() {
        let name = name.to_string_lossy().into_owned();
        backend.config.lock().modify(|config| _ = config.deleted_instances.insert(name));
    }
}

/// Backs up a single instance once its game has closed, if a backup folder is set
pub fn backup_after_close(send: &FrontendHandle, instance_dir: &Path) {
    let Some(folder) = BACKUP_FOLDER.read().unwrap().clone() else {
        return;
    };
    let Some(name) = instance_dir.file_name() else {
        return;
    };
    let dest = folder.join(name);
    let instance_dir = instance_dir.to_path_buf();
    let send = send.clone();
    tokio::task::spawn_blocking(move || {
        if dest.exists() && !dest.join("info_v1.json").is_file() {
            send.send_error(format!("Unable to back up instance, {dest:?} already exists and isn't an instance"));
        } else if let Err(err) = mirror_dir(&instance_dir, &dest) {
            send.send_error(format!("Unable to back up instance: {err}"));
        }
    });
}

/// Copies every instance that isn't running into `folder`, mirroring it so that removed files are removed from the backup too
pub async fn backup_instances(backend: Arc<BackendState>, folder: PathBuf) {
    let instances_dir = backend.directories.instances_dir.clone();
    let canonical_instances_dir = fs::canonicalize(&instances_dir).unwrap_or_else(|_| instances_dir.to_path_buf());
    if fs::canonicalize(&folder).is_ok_and(|folder| folder.starts_with(&canonical_instances_dir)) {
        backend.send.send_warning("The backup folder can't be inside the instances folder");
        return;
    }

    let running: HashSet<OsString> = backend.instance_state.read().instances.iter()
        .filter(|instance| !instance.processes.is_empty())
        .filter_map(|instance| instance.root_path.file_name().map(OsString::from))
        .collect();

    let result = tokio::task::spawn_blocking(move || -> io::Result<(usize, usize)> {
        let (mut backed_up, mut skipped) = (0, 0);
        for entry in fs::read_dir(&instances_dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            if running.contains(&entry.file_name()) {
                skipped += 1;
                continue;
            }
            let dest = folder.join(entry.file_name());
            if dest.exists() && !dest.join("info_v1.json").is_file() {
                // Never overwrite a folder that isn't an instance backup
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{dest:?} already exists and isn't an instance")));
            }
            mirror_dir(&entry.path(), &dest)?;
            backed_up += 1;
        }
        Ok((backed_up, skipped))
    }).await;

    match result {
        Ok(Ok((backed_up, 0))) => backend.send.send_success(format!("Backed up {backed_up} instances")),
        Ok(Ok((backed_up, skipped))) => backend.send.send_warning(format!("Backed up {backed_up} instances, skipped {skipped} running instances")),
        Ok(Err(err)) => backend.send.send_error(format!("Unable to back up instances: {err}")),
        Err(err) => backend.send.send_error(format!("Unable to back up instances: {err}")),
    }
}

/// Copies instances from `folder` that don't exist in the instances folder yet. Existing instances are never overwritten.
/// Instances deleted on this computer are only brought back when `include_deleted` is set (the restore button)
pub async fn restore_instances(backend: Arc<BackendState>, folder: PathBuf, include_deleted: bool) {
    let instances_dir = backend.directories.instances_dir.clone();
    let temp_dir = backend.directories.temp_dir.clone();
    let deleted = backend.config.lock().get().deleted_instances.clone();

    let result = tokio::task::spawn_blocking(move || -> io::Result<(usize, Vec<String>)> {
        let mut restored = 0;
        let mut no_longer_deleted = Vec::new();
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let dest = instances_dir.join(entry.file_name());
            if deleted.contains(&name) && dest.exists() {
                // An instance with this name was made again, so it's no longer deleted
                no_longer_deleted.push(name);
                continue;
            }
            if !entry.file_type()?.is_dir() || !entry.path().join("info_v1.json").is_file() || dest.exists() || (deleted.contains(&name) && !include_deleted) {
                continue;
            }
            // Copy to a temporary folder first so the launcher only sees the instance once it's complete
            let temp = temp_dir.join("restore").join(entry.file_name());
            _ = fs::remove_dir_all(&temp);
            mirror_dir(&entry.path(), &temp)?;
            fs::rename(&temp, &dest)?;
            restored += 1;
            if deleted.contains(&name) {
                no_longer_deleted.push(name);
            }
        }
        Ok((restored, no_longer_deleted))
    }).await;

    if let Ok(Ok((_, no_longer_deleted))) = &result && !no_longer_deleted.is_empty() {
        backend.config.lock().modify(|config| {
            for name in no_longer_deleted {
                config.deleted_instances.remove(name);
            }
        });
    }

    match result {
        Ok(Ok((0, _))) => {},
        Ok(Ok((restored, _))) => backend.send.send_success(format!("Restored {restored} instances")),
        Ok(Err(err)) => backend.send.send_error(format!("Unable to restore instances: {err}")),
        Err(err) => backend.send.send_error(format!("Unable to restore instances: {err}")),
    }
}

/// Makes `to` a plain copy of `from`. Unchanged files are skipped, and symlinks and junctions (e.g. synced folders) are left out
fn mirror_dir(from: &Path, to: &Path) -> io::Result<()> {
    if to.is_file() {
        fs::remove_file(to)?;
    }
    fs::create_dir_all(to)?;

    let mut copied = HashSet::new();
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let dest = to.join(entry.file_name());

        if file_type.is_symlink() {
            continue;
        } else if file_type.is_dir() {
            mirror_dir(&entry.path(), &dest)?;
        } else if file_type.is_file() {
            let metadata = entry.metadata()?;
            let unchanged = fs::metadata(&dest).is_ok_and(|existing| {
                existing.is_file() && existing.len() == metadata.len() && existing.modified().ok() == metadata.modified().ok()
            });
            if !unchanged {
                if dest.is_dir() {
                    fs::remove_dir_all(&dest)?;
                }
                fs::copy(entry.path(), &dest)?;
                if let Ok(modified) = metadata.modified() {
                    _ = fs::File::options().write(true).open(&dest).and_then(|file| file.set_modified(modified));
                }
            }
        } else {
            continue;
        }
        copied.insert(entry.file_name());
    }

    for entry in fs::read_dir(to)? {
        let entry = entry?;
        if copied.contains(&entry.file_name()) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path()).or_else(|_| fs::remove_dir(entry.path()))?;
        }
    }

    Ok(())
}
