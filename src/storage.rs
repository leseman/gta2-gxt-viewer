//! File loading, backups, atomic writes and small formatting helpers.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn format_bytes(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    let bytes = bytes as f64;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes / MIB)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes / KIB)
    } else {
        format!("{} B", bytes as usize)
    }
}

pub(crate) fn config_file() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GXT_VIEWER_CONFIG") {
        return Some(PathBuf::from(path));
    }

    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));

    base.map(|base| base.join("gxt-viewer").join("last-file"))
}

pub(crate) fn restore_last_path() -> Option<PathBuf> {
    let saved = std::fs::read_to_string(config_file()?).ok()?;
    let path = PathBuf::from(saved.trim());
    path.is_file().then_some(path)
}

pub(crate) fn remember_last_path(path: &Path) {
    let Some(config) = config_file() else {
        return;
    };
    if let Some(parent) = config.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(config, path.to_string_lossy().as_bytes());
}

pub(crate) fn read_file_limited(path: &Path, max_size: usize) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?;
    if metadata.len() > max_size as u64 {
        return Err(format!(
            "{} is too large for the viewer ({} bytes; limit is {} bytes).",
            path.display(),
            metadata.len(),
            max_size
        ));
    }

    let mut data = Vec::new();
    file.take((max_size as u64).saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;

    if data.len() > max_size {
        return Err(format!(
            "{} grew past the viewer limit of {} bytes while being read.",
            path.display(),
            max_size
        ));
    }

    Ok(data)
}

pub(crate) fn backup_dir() -> PathBuf {
    if let Some(directory) = std::env::var_os("GXT_VIEWER_BACKUP_DIR") {
        return PathBuf::from(directory);
    }

    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("backups")
}

pub(crate) fn backup_file(source: &Path) -> Result<PathBuf, String> {
    backup_file_to(source, &backup_dir())
}

pub(crate) fn backup_file_to(source: &Path, directory: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(directory)
        .map_err(|error| format!("Could not create {}: {error}", directory.display()))?;

    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "gxt".to_string());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);

    let mut destination = directory.join(format!("{file_name}.{stamp}.bak"));
    let mut counter = 2;
    while destination.exists() {
        destination = directory.join(format!("{file_name}.{stamp}-{counter}.bak"));
        counter += 1;
    }

    std::fs::copy(source, &destination).map_err(|error| {
        format!(
            "Could not back up {} to {}: {error}",
            source.display(),
            destination.display()
        )
    })?;

    Ok(destination)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "gxt".to_string());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();

    for attempt in 0..100 {
        let temporary = parent.join(format!(".{file_name}.tmp-{pid}-{stamp}-{attempt}"));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        };

        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = std::fs::remove_file(&temporary);
            return Err(error.to_string());
        }
        drop(file);

        if let Ok(metadata) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&temporary, metadata.permissions());
        }

        if let Err(error) = std::fs::rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.to_string());
        }

        return Ok(());
    }

    Err(format!(
        "Could not create a unique temporary file next to {}.",
        path.display()
    ))
}
