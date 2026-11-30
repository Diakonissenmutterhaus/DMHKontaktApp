//! Signed self-updates install into the current user's profile. Machine MSI
//! installations are never removed, repaired or elevated by the app.
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{ipc::Channel, Manager, ResourceId, Webview};
use tauri_plugin_updater::Update;

static INSTALL_RUNNING: AtomicBool = AtomicBool::new(false);

/// A taskbar/agent shortcut may still point at the machine MSI. Before any
/// database or single-instance lock is opened, prefer the newer user copy.
pub fn prefer_newer_user_installation(config: &tauri::Config) -> bool {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        windows_update::handoff(config).unwrap_or(false)
    }
    #[cfg(any(not(windows), debug_assertions))]
    {
        let _ = config;
        false
    }
}

pub fn updater_plugin<R: tauri::Runtime>(
) -> tauri::plugin::TauriPlugin<R, tauri_plugin_updater::Config> {
    let builder = tauri_plugin_updater::Builder::new();
    // MSI builds must fetch the per-user EXE too, never msiexec.
    #[cfg(windows)]
    let builder = builder.target(format!("windows-{}-nsis", std::env::consts::ARCH));
    builder.build()
}

#[derive(Clone, Serialize)]
#[serde(tag = "event", content = "data")]
pub enum UpdateEvent {
    #[serde(rename_all = "camelCase")]
    Started {
        content_length: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
        chunk_length: usize,
    },
    Installing,
}

struct InstallLock;
impl InstallLock {
    fn acquire() -> Result<Self, String> {
        INSTALL_RUNNING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| Self)
            .map_err(|_| "update_already_running".to_string())
    }
}
impl Drop for InstallLock {
    fn drop(&mut self) {
        INSTALL_RUNNING.store(false, Ordering::SeqCst);
    }
}

fn stable_version(value: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<_> = value.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

fn validate_package(
    version: &str,
    raw: &serde_json::Value,
    url: &str,
    signature: &str,
) -> Result<(), String> {
    // Earlier signed installers can remove an MSI and prompt for UAC. The
    // next release, 0.1.48, is the first with our fixed per-user template.
    if stable_version(version).is_none_or(|v| v < (0, 1, 48)) {
        return Err("update_requires_user_installer_0.1.48".into());
    }
    let target = format!("windows-{}-nsis", std::env::consts::ARCH);
    let package = &raw["platforms"][target];
    if signature.is_empty()
        || package["url"].as_str() != Some(url)
        || package["signature"].as_str() != Some(signature)
    {
        return Err("update_requires_signed_nsis_package".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn install_app_update(
    webview: Webview,
    rid: ResourceId,
    on_event: Channel<UpdateEvent>,
) -> Result<(), String> {
    let _lock = InstallLock::acquire()?;
    #[cfg(not(windows))]
    return Err("unsupported_installation".into());
    #[cfg(windows)]
    {
        let app = webview.app_handle();
        windows_update::prepare_destination(app)?;
        // The webview can only refer to a resource from the configured updater.
        let update = webview
            .resources_table()
            .get::<Update>(rid)
            .map_err(|e| e.to_string())?;
        validate_package(
            &update.version,
            &update.raw_json,
            update.download_url.as_str(),
            &update.signature,
        )?;
        let mut started = false;
        let bytes = update
            .download(
                |chunk_length, content_length| {
                    if !started {
                        started = true;
                        let _ = on_event.send(UpdateEvent::Started { content_length });
                    }
                    let _ = on_event.send(UpdateEvent::Progress { chunk_length });
                },
                || {},
            )
            .await
            .map_err(|e| e.to_string())?;
        // download() verifies the updater signature before returning bytes.
        windows_update::prepare_destination(app)?;
        crate::create_shutdown_safety_backup(app)?;
        let installer = windows_update::stage(app, &bytes)?;
        on_event
            .send(UpdateEvent::Installing)
            .map_err(|e| e.to_string())?;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        windows_update::launch(&installer)?;
        // The installer waits for this PID before replacing files. Unlike
        // ShellExecute, spawn reports launch/permission failures before exit.
        app.exit(0);
        // Do not resolve the IPC as if installation had completed. The new
        // process is started only by the installer after a successful copy.
        std::future::pending::<Result<(), String>>().await
    }
}

#[cfg(windows)]
mod windows_update {
    use super::*;
    use std::{
        fs,
        io::Write,
        os::windows::process::CommandExt,
        path::{Path, PathBuf},
        process::Command,
    };

    #[cfg_attr(debug_assertions, allow(dead_code))]
    fn executable_version(path: &Path) -> Option<(u64, u64, u64)> {
        use std::os::windows::ffi::OsStrExt;
        use windows::{
            core::{w, PCWSTR},
            Win32::Storage::FileSystem::*,
        };
        let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            let size = GetFileVersionInfoSizeW(PCWSTR(name.as_ptr()), None);
            if size == 0 || size > 1024 * 1024 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            GetFileVersionInfoW(PCWSTR(name.as_ptr()), None, size, data.as_mut_ptr().cast())
                .ok()?;
            let mut value = std::ptr::null_mut();
            let mut len = 0;
            if !VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut value, &mut len).as_bool()
                || value.is_null()
                || len < std::mem::size_of::<VS_FIXEDFILEINFO>() as u32
            {
                return None;
            }
            let info = std::ptr::read_unaligned(value.cast::<VS_FIXEDFILEINFO>());
            if info.dwSignature != 0xfeef04bd {
                return None;
            }
            Some((
                (info.dwFileVersionMS >> 16) as u64,
                (info.dwFileVersionMS & 0xffff) as u64,
                (info.dwFileVersionLS >> 16) as u64,
            ))
        }
    }

    #[cfg_attr(debug_assertions, allow(dead_code))]
    pub(super) fn handoff(config: &tauri::Config) -> Option<bool> {
        use windows::Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
            UI::Shell::{IsUserAnAdmin, SHGetFolderPathW, CSIDL_LOCAL_APPDATA},
        };
        // The new child waits until the old launcher releases its handles.
        if let Some(pid) = std::env::args().find_map(|arg| {
            arg.strip_prefix("--dmh-wait-parent=")
                .and_then(|p| p.parse::<u32>().ok())
        }) {
            if pid != std::process::id() {
                if let Ok(handle) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
                    let result = unsafe { WaitForSingleObject(handle, 30000) };
                    let _ = unsafe { CloseHandle(handle) };
                    if result != WAIT_OBJECT_0 {
                        return Some(true);
                    }
                }
            }
        }
        if unsafe { IsUserAnAdmin() }.as_bool() {
            return None;
        }
        let product = config.product_name.as_deref()?;
        if product.contains(['/', '\\', ':']) || product == "." || product == ".." {
            return None;
        }
        let mut local = [0u16; 260];
        unsafe { SHGetFolderPathW(None, CSIDL_LOCAL_APPDATA as i32, None, 0, &mut local) }.ok()?;
        let length = local.iter().position(|c| *c == 0)?;
        let local =
            fs::canonicalize(PathBuf::from(String::from_utf16(&local[..length]).ok()?)).ok()?;
        let current = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
        let candidate = fs::canonicalize(local.join(product).join(current.file_name()?)).ok()?;
        if candidate == current || !owned_location(&candidate, &local) {
            return None;
        }
        // Read the executable's actual version, not a potentially stale registry label.
        let next = executable_version(&candidate)?;
        if next < (0, 1, 48) || next <= stable_version(env!("CARGO_PKG_VERSION"))? {
            return None;
        }
        Command::new(candidate)
            .args(
                std::env::args_os()
                    .skip(1)
                    .filter(|a| !a.to_string_lossy().starts_with("--dmh-wait-parent=")),
            )
            .arg(format!("--dmh-wait-parent={}", std::process::id()))
            .creation_flags(0x08000000)
            .spawn()
            .ok()?;
        Some(true)
    }

    fn owned_location(folder: &Path, local: &Path) -> bool {
        folder != local && folder.starts_with(local)
    }

    fn prepare_folder(local: &Path, product: &str) -> Result<PathBuf, String> {
        if product.is_empty()
            || product.contains(['/', '\\', ':'])
            || product == "."
            || product == ".."
        {
            return Err("invalid_update_product_directory".into());
        }
        let local = fs::canonicalize(local).map_err(|e| e.to_string())?;
        let folder = local.join(product);
        // Resolve existing junctions before creating or writing anything.
        if folder.exists()
            && !owned_location(
                &fs::canonicalize(&folder).map_err(|e| e.to_string())?,
                &local,
            )
        {
            return Err("update_directory_outside_user_profile".into());
        }
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let resolved = fs::canonicalize(&folder).map_err(|e| e.to_string())?;
        if !owned_location(&resolved, &local) {
            return Err("update_directory_outside_user_profile".into());
        }
        let probe = resolved.join(format!(".dmh-update-{}.tmp", uuid::Uuid::new_v4()));
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(|e| e.to_string())?;
        drop(file);
        fs::remove_file(probe).map_err(|e| e.to_string())?;
        Ok(resolved)
    }

    pub(super) fn prepare_destination(app: &tauri::AppHandle) -> Result<PathBuf, String> {
        // Never run user-writable update packages with an elevated token.
        if unsafe { windows::Win32::UI::Shell::IsUserAnAdmin() }.as_bool() {
            return Err("update_requires_standard_user_context".into());
        }
        let local = app.path().local_data_dir().map_err(|e| e.to_string())?;
        prepare_folder(
            &local,
            app.config()
                .product_name
                .as_deref()
                .ok_or("missing_product_name")?,
        )
    }

    pub(super) fn stage(app: &tauri::AppHandle, bytes: &[u8]) -> Result<PathBuf, String> {
        if !bytes.starts_with(b"MZ") {
            return Err("update_package_is_not_exe".into());
        }
        let root = app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("updates");
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
        // Clean only our stale staging directories, never data/install files.
        for entry in fs::read_dir(&root).map_err(|e| e.to_string())?.flatten() {
            if !entry
                .file_name()
                .to_string_lossy()
                .starts_with("dmh-signed-")
            {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let Ok(resolved) = fs::canonicalize(entry.path()) else {
                continue;
            };
            if !resolved.starts_with(&root) || resolved == root {
                continue;
            }
            if meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() > 86400)
            {
                let _ = fs::remove_dir_all(resolved);
            }
        }
        let folder = root.join(format!("dmh-signed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&folder).map_err(|e| e.to_string())?;
        let path = folder.join("update.exe");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub(super) fn launch(installer: &Path) -> Result<(), String> {
        Command::new(installer)
            .args(["/S", "/R", "/UPDATE"])
            .arg(format!("/DMHPID={}", std::process::id()))
            .creation_flags(0x08000000)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("update_launch_failed: {e}"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn rejects_missing_executable_version_metadata() {
            assert!(executable_version(Path::new(r"C:\does-not-exist\update.exe")).is_none());
        }
        #[test]
        fn reads_actual_windows_file_version() {
            let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
            let version = executable_version(&system.join("System32/kernel32.dll")).unwrap();
            assert!(version.0 >= 6);
        }
        #[test]
        fn creates_writable_user_destination_without_registration_or_domain() {
            let local =
                std::env::temp_dir().join(format!("dmh-user-update-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&local).unwrap();
            let folder = prepare_folder(&local, "DMH Backup").unwrap();
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
            assert_eq!(prepare_folder(&local, "DMH Backup").unwrap(), folder);
            for invalid in [
                "",
                "..",
                "../Program Files",
                "C:\\Program Files",
                "other/app",
            ] {
                assert!(prepare_folder(&local, invalid).is_err());
            }
            fs::remove_dir_all(local).unwrap();
        }
        #[test]
        fn other_users_machine_locations_and_sibling_prefixes_are_rejected() {
            let local = Path::new(r"C:\Users\test\AppData\Local");
            assert!(owned_location(&local.join("DMH Backup"), local));
            for blocked in [
                local,
                Path::new(r"C:\Program Files\DMH Backup"),
                Path::new(r"C:\Users\other\AppData\Local\DMH Backup"),
                Path::new(r"C:\Users\test\AppData\Local-other\DMH Backup"),
            ] {
                assert!(!owned_location(blocked, local));
            }
        }
        #[test]
        fn failed_launch_is_reported_without_exiting_app() {
            assert!(launch(Path::new(r"C:\does-not-exist\dmh-update.exe"))
                .unwrap_err()
                .starts_with("update_launch_failed:"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_installations_are_rejected_and_lock_releases_on_failure() {
        let lock = InstallLock::acquire().unwrap();
        assert!(InstallLock::acquire().is_err());
        drop(lock);
        assert!(InstallLock::acquire().is_ok());
    }
    #[test]
    fn old_installers_msi_and_mismatched_payloads_are_rejected() {
        let target = format!("windows-{}-nsis", std::env::consts::ARCH);
        let raw = serde_json::json!({"platforms": {target: {"url": "https://example.test/update.exe", "signature": "signed"}}});
        assert!(
            validate_package("0.1.48", &raw, "https://example.test/update.exe", "signed").is_ok()
        );
        for version in ["0.1.47", "0.1.48-beta", "bad", "1.2", "0.1.48.1"] {
            assert!(
                validate_package(version, &raw, "https://example.test/update.exe", "signed")
                    .is_err()
            );
        }
        assert!(
            validate_package("0.1.48", &raw, "https://example.test/update.msi", "signed").is_err()
        );
        assert!(
            validate_package("0.1.48", &raw, "https://example.test/update.exe", "other").is_err()
        );
        assert!(validate_package(
            "0.1.48",
            &serde_json::json!({}),
            "https://example.test/update.exe",
            "signed"
        )
        .is_err());
    }
    #[test]
    fn installer_is_per_user_silent_and_direct_installs_are_not_exposed() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            config["bundle"]["windows"]["nsis"]["installMode"],
            "currentUser"
        );
        assert_eq!(
            config["bundle"]["windows"]["nsis"]["template"],
            "installer/user-installer.nsi"
        );
        assert_eq!(
            config["plugins"]["updater"]["windows"]["installMode"],
            "quiet"
        );
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let permissions: Vec<_> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|v| v.starts_with("updater:"))
            .collect();
        assert_eq!(permissions, ["updater:allow-check"]);
    }
}
