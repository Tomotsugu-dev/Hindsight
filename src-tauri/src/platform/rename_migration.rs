//! Migrates OS-visible entries left under the previous app name (`hindsight`) to `Backglance`.
//!
//! The binary name, bundle identifier, and user data directories keep the old name, so user data
//! is untouched. This module handles these user-visible OS entries:
//! - All platforms: autostart registration.
//!
//! Windows shortcuts and the "Installed apps" registry entry are migrated by the installer
//! (`nsis/installer_hooks.nsh`). Debug builds skip all steps so development runs never overwrite
//! an installed release.

#[cfg(test)]
use std::path::Path;

#[cfg(test)]
use super::PRODUCT_NAME;

/// App name before the rebrand.
const OLD_NAME: &str = "hindsight";

// ── Autostart migration ──────────────────────────────────────────────────────

/// Moves an autostart registration from the previous name to the current name.
///
/// Call only when the user has autostart enabled: on macOS, querying login items talks to System
/// Events and would otherwise prompt users who never enabled autostart.
pub fn migrate_autostart(app: &tauri::AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    let new_name = super::autostart_name();
    if new_name == OLD_NAME {
        return;
    }
    match disable_old_autostart() {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => {
            log::warn!("Could not migrate the autostart entry {OLD_NAME}: {e}");
            return;
        }
    }
    use tauri_plugin_autostart::ManagerExt;
    match app.autolaunch().enable() {
        Ok(()) => log::info!("Moved the autostart entry from {OLD_NAME} to {new_name}"),
        Err(e) => {
            log::warn!("Removed the autostart entry {OLD_NAME}, could not add {new_name}: {e}")
        }
    }
}

/// Disables an enabled autostart entry under `OLD_NAME` and returns `Ok(true)` if one existed.
fn disable_old_autostart() -> auto_launch::Result<bool> {
    let old = old_autostart()?;
    if !old.is_enabled()? {
        return Ok(false);
    }
    old.disable()?;
    Ok(true)
}

/// Returns the autostart entry registered under `OLD_NAME`.
fn old_autostart() -> auto_launch::Result<auto_launch::AutoLaunch> {
    // On macOS, the login item name comes from the last part of the path, so the path is the old
    // name too. Only `enable` uses the path itself.
    auto_launch::AutoLaunchBuilder::new()
        .set_app_name(OLD_NAME)
        .set_app_path(OLD_NAME)
        .build()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    // PRODUCT_NAME 必须与 tauri.conf.json 的 productName 一致：安装包、.app、desktop 文件都按它命名
    #[test]
    fn product_name_matches_tauri_config() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(conf["productName"], PRODUCT_NAME);
    }

    #[test]
    fn app_bundle_of_finds_the_app() {
        let exe = Path::new("/Applications/hindsight.app/Contents/MacOS/hindsight");
        let app = PathBuf::from("/Applications/hindsight.app");
        assert_eq!(super::super::app_bundle_of(exe), Some(app));
    }

    // 不在 .app 里（开发构建）或嵌套了两层 .app：和自启插件一样不认
    #[test]
    fn app_bundle_of_needs_exactly_one_app() {
        let dev = Path::new("/repo/target/release/hindsight");
        let nested = Path::new("/A.app/Contents/B.app/Contents/MacOS/b");
        assert_eq!(super::super::app_bundle_of(dev), None);
        assert_eq!(super::super::app_bundle_of(nested), None);
    }

    // ── 开机自动启动迁移 ──

    // 旧登记项的名字在三个平台都是 hindsight，不随可执行文件的名字变
    #[test]
    fn old_autostart_is_named_hindsight() {
        assert_eq!(old_autostart().unwrap().get_app_name(), "hindsight");
    }
}
