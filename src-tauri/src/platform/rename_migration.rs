//! Migrates OS-visible entries left under the previous app name (`hindsight`) to `Backglance`.
//!
//! The binary name, bundle identifier, and user data directories keep the old name, so user data
//! is untouched. This module handles the three user-visible OS entries:
//! - macOS: `.app` bundle rename (`hindsight.app` → `Backglance.app`) and sibling bundle cleanup;
//! - All platforms: autostart registration;
//! - Linux GNOME: pinned dock favorite.
//!
//! Windows shortcuts and the "Installed apps" registry entry are migrated by the installer
//! (`nsis/installer_hooks.nsh`). Debug builds skip all steps so development runs never overwrite
//! an installed release.

#[cfg(any(target_os = "macos", test))]
use std::path::Path;

#[cfg(any(target_os = "macos", target_os = "linux", test))]
use super::PRODUCT_NAME;

/// App name before the rebrand.
const OLD_NAME: &str = "hindsight";

// ── macOS app bundle migration ───────────────────────────────────────────────

/// Renames an existing pre-rebrand app bundle or removes a leftover sibling bundle.
///
/// - In-place auto-updates keep the old folder name (`hindsight.app`): renames in place to
///   `Backglance.app` and relaunches.
/// - Dragging from a DMG places `Backglance.app` beside `hindsight.app`: stops and removes the
///   old bundle.
///
/// Must run at the very start of `run`, before the single-instance plugin: relaunching exits the
/// current process, and if the old bundle is still running, single-instance would forward this
/// launch to it.
#[cfg(target_os = "macos")]
pub fn migrate_app_bundle() {
    if cfg!(debug_assertions) {
        return;
    }
    let Some(current_bundle) = super::canonical_exe()
        .as_deref()
        .and_then(super::app_bundle_of)
    else {
        return;
    };
    let (Some(parent_dir), Some(bundle_name)) = (
        current_bundle.parent(),
        current_bundle.file_name().and_then(|n| n.to_str()),
    ) else {
        return;
    };
    let old_bundle = parent_dir.join(format!("{OLD_NAME}.app"));
    let new_bundle = parent_dir.join(format!("{PRODUCT_NAME}.app"));
    let current_bundle_id = bundle_id(&current_bundle);
    let inspect_sibling =
        |name: &str| classify_sibling(&parent_dir.join(name), current_bundle_id.as_deref());
    match decide_bundle_action(bundle_name, inspect_sibling) {
        BundleAction::NoOp => {}
        BundleAction::RenameAndRelaunch => rename_and_restart(&current_bundle, &new_bundle),
        BundleAction::LaunchNewAndExit => {
            if launch_bundle(&new_bundle) {
                std::process::exit(0);
            }
        }
        BundleAction::StopAndRemoveOld => stop_and_remove_bundle(&old_bundle),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn migrate_app_bundle() {}

/// Action [`migrate_app_bundle`] should take for the currently running app bundle.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq, Eq)]
enum BundleAction {
    /// No migration needed; continue normal startup.
    NoOp,
    /// Running as `hindsight.app` with no `Backglance.app` beside it (after an in-place update):
    /// rename in place, launch the renamed bundle, and exit.
    RenameAndRelaunch,
    /// Running as `hindsight.app` beside our own `Backglance.app` (old bundle launched while both
    /// coexist): launch the new bundle and exit so the new bundle removes the old one.
    LaunchNewAndExit,
    /// Running as `Backglance.app` beside our own `hindsight.app` (first launch after dragging a
    /// DMG): stop any processes in the old bundle and remove it.
    StopAndRemoveOld,
}

/// Classification of a sibling `.app` path in the same directory.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy)]
enum Sibling {
    /// Path does not exist.
    Absent,
    /// `CFBundleIdentifier` matches the running bundle (confirmed to be our own app).
    SameApp,
    /// A different app, regular file, or symlink; never touch it.
    Other,
}

/// Decides the migration action from the running bundle name and its sibling's status.
#[cfg(any(target_os = "macos", test))]
fn decide_bundle_action(
    bundle_name: &str,
    inspect_sibling: impl Fn(&str) -> Sibling,
) -> BundleAction {
    let old_bundle_name = format!("{OLD_NAME}.app");
    let new_bundle_name = format!("{PRODUCT_NAME}.app");
    if bundle_name == old_bundle_name {
        match inspect_sibling(&new_bundle_name) {
            Sibling::Absent => BundleAction::RenameAndRelaunch,
            Sibling::SameApp => BundleAction::LaunchNewAndExit,
            Sibling::Other => BundleAction::NoOp,
        }
    } else if bundle_name == new_bundle_name
        && matches!(inspect_sibling(&old_bundle_name), Sibling::SameApp)
    {
        BundleAction::StopAndRemoveOld
    } else {
        BundleAction::NoOp
    }
}

#[cfg(target_os = "macos")]
fn classify_sibling(path: &Path, expected_bundle_id: Option<&str>) -> Sibling {
    // Use `symlink_metadata` so a dangling symlink still counts as occupied and is never
    // silently overwritten by `rename`.
    match std::fs::symlink_metadata(path) {
        Err(_) => return Sibling::Absent,
        // A symlink is never treated as our app, even if it points to our app.
        Ok(meta) if meta.file_type().is_symlink() => return Sibling::Other,
        Ok(_) => {}
    }
    match (bundle_id(path), expected_bundle_id) {
        (Some(id), Some(expected)) if id == expected => Sibling::SameApp,
        _ => Sibling::Other,
    }
}

#[cfg(target_os = "macos")]
fn bundle_id(bundle: &Path) -> Option<String> {
    let info = plist::Value::from_file(bundle.join("Contents/Info.plist")).ok()?;
    info.as_dictionary()?
        .get("CFBundleIdentifier")?
        .as_string()
        .map(str::to_owned)
}

/// Renames `current_bundle` to `new_bundle` in place and relaunches from the new path.
///
/// After renaming, the current process still resolves bundle resources at the old path and cannot
/// continue running. If launching the renamed bundle fails, attempts to rename it back.
#[cfg(target_os = "macos")]
fn rename_and_restart(current_bundle: &Path, new_bundle: &Path) {
    if let Err(e) = std::fs::rename(current_bundle, new_bundle) {
        log::warn!(
            "Could not rename {} to {}: {e}",
            current_bundle.display(),
            new_bundle.display()
        );
        return;
    }
    // Relaunch succeeded: exit this pre-rename process cleanly (code 0).
    if launch_bundle(new_bundle) {
        std::process::exit(0);
    }
    // Relaunch failed: rename back so this process can continue; exit non-zero (code 1) if even
    // rolling back fails.
    if let Err(e) = std::fs::rename(new_bundle, current_bundle) {
        log::warn!("Could not rename {} back: {e}", new_bundle.display());
        std::process::exit(1);
    }
}

/// Launches a fresh instance of `bundle`, forwarding the current command-line arguments.
///
/// Passes `-n` so macOS opens a new instance even if it treats the current process as the same app.
#[cfg(target_os = "macos")]
fn launch_bundle(bundle: &Path) -> bool {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let mut cmd = std::process::Command::new("/usr/bin/open");
    cmd.arg("-n").arg(bundle);
    if !args.is_empty() {
        cmd.arg("--args").args(&args);
    }
    match cmd.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            log::warn!(
                "Could not open {}: open exited with {status}",
                bundle.display()
            );
            false
        }
        Err(e) => {
            log::warn!("Could not open {}: {e}", bundle.display());
            false
        }
    }
}

/// Stops any running processes inside `old_bundle`, then deletes it (user data lives outside `.app`).
#[cfg(target_os = "macos")]
fn stop_and_remove_bundle(old_bundle: &Path) {
    stop_processes_in(old_bundle);
    match std::fs::remove_dir_all(old_bundle) {
        Ok(()) => log::info!(
            "Deleted {}, an install from before the rename",
            old_bundle.display()
        ),
        Err(e) => log::warn!("Could not delete {}: {e}", old_bundle.display()),
    }
}

/// Stops all processes whose executable lives inside `bundle` (including child workers such as OCR).
///
/// Sends `SIGTERM` and waits up to 3 seconds for graceful shutdown before falling back to `SIGKILL`.
#[cfg(target_os = "macos")]
fn stop_processes_in(bundle: &Path) {
    use std::time::{Duration, Instant};

    let ps = match std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,comm="])
        .output()
    {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(e) => {
            log::warn!("Could not list processes: {e}");
            return;
        }
    };
    let pids = find_bundle_pids(&ps, bundle, std::process::id() as libc::pid_t);
    if pids.is_empty() {
        return;
    }
    // SAFETY: signal 0 only checks whether the process exists and sends no signal.
    let is_running = |pid: libc::pid_t| unsafe { libc::kill(pid, 0) == 0 };
    for &pid in &pids {
        // SAFETY: `pid` comes from `ps` and targets only processes inside the old bundle.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while pids.iter().any(|&pid| is_running(pid)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    for &pid in pids.iter().filter(|&&pid| is_running(pid)) {
        // SAFETY: Same as above; force-terminate processes still alive after the grace period.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

/// Parses PIDs from `ps -axo pid=,comm=` whose executable is inside `bundle` (excluding `own_pid`).
///
/// On macOS, `comm` contains the full executable path.
#[cfg(any(target_os = "macos", test))]
fn find_bundle_pids(ps: &str, bundle: &Path, own_pid: i32) -> Vec<i32> {
    let inside = format!("{}/Contents/", bundle.display());
    ps.lines()
        .filter_map(|line| {
            let (pid, exe) = line.trim_start().split_once(char::is_whitespace)?;
            if !exe.trim_start().starts_with(&inside) {
                return None;
            }
            pid.parse().ok()
        })
        .filter(|&pid| pid != own_pid)
        .collect()
}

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

// ── Linux GNOME dock favorite migration ──────────────────────────────────────

/// Restores the app in GNOME's pinned dock favorites after the `.desktop` file was renamed.
///
/// `.deb` and `.rpm` packages previously installed `hindsight.desktop` and now install
/// `Backglance.desktop`. Because GNOME tracks favorites by `.desktop` filename, upgrading drops
/// the pinned icon unless the entry is updated.
#[cfg(target_os = "linux")]
pub fn migrate_dock_favorite() {
    if cfg!(debug_assertions) {
        return;
    }
    let old = format!("{OLD_NAME}.desktop");
    let new = format!("{PRODUCT_NAME}.desktop");
    // The AUR package still installs `hindsight.desktop`, so skip when the new file is absent.
    if !std::path::Path::new("/usr/share/applications")
        .join(&new)
        .exists()
    {
        return;
    }
    let gsettings = |args: &[&str]| std::process::Command::new("gsettings").args(args).output();
    let list = match gsettings(&["get", "org.gnome.shell", "favorite-apps"]) {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        // Not running GNOME.
        _ => return,
    };
    let Some(updated) = replace_favorite(list.trim(), &old, &new) else {
        return;
    };
    match gsettings(&["set", "org.gnome.shell", "favorite-apps", updated.as_str()]) {
        Ok(out) if out.status.success() => {
            log::info!("Moved the dock favorite from {old} to {new}")
        }
        Ok(out) => log::warn!(
            "Could not move the dock favorite: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => log::warn!("Could not move the dock favorite: {e}"),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn migrate_dock_favorite() {}

/// Replaces `old` with `new` in a `gsettings` string-array list, or returns `None` if `old` is
/// absent or the format is unrecognized.
///
/// `list` has the `gsettings` array format `['a.desktop', 'b.desktop']`.
#[cfg(any(target_os = "linux", test))]
fn replace_favorite(list: &str, old: &str, new: &str) -> Option<String> {
    let inner = list.strip_prefix('[')?.strip_suffix(']')?;
    let ids = inner
        .split(',')
        .map(|item| item.trim().strip_prefix('\'')?.strip_suffix('\''))
        .collect::<Option<Vec<&str>>>()?;
    if !ids.contains(&old) {
        return None;
    }
    let has_new = ids.contains(&new);
    let mut moved = Vec::with_capacity(ids.len());
    for id in ids {
        if id != old {
            moved.push(id);
        } else if !has_new {
            moved.push(new);
        }
    }
    let quoted: Vec<String> = moved.iter().map(|id| format!("'{id}'")).collect();
    Some(format!("[{}]", quoted.join(", ")))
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

    // ── macOS 应用包迁移 ──

    /// 当前运行的应用叫 `file_name`，同目录下 `Backglance.app` 是 `new`、`hindsight.app` 是 `old`。
    fn action(file_name: &str, new: Sibling, old: Sibling) -> BundleAction {
        let beside = |name: &str| if name == "Backglance.app" { new } else { old };
        decide_bundle_action(file_name, beside)
    }

    #[test]
    fn old_app_alone_renames_itself() {
        assert_eq!(
            action("hindsight.app", Sibling::Absent, Sibling::Absent),
            BundleAction::RenameAndRelaunch
        );
    }

    #[test]
    fn old_app_beside_new_app_opens_it() {
        assert_eq!(
            action("hindsight.app", Sibling::SameApp, Sibling::Absent),
            BundleAction::LaunchNewAndExit
        );
    }

    // 旁边的 Backglance.app 是别的应用：不改名，也不打开它
    #[test]
    fn old_app_beside_another_app_stays() {
        assert_eq!(
            action("hindsight.app", Sibling::Other, Sibling::Absent),
            BundleAction::NoOp
        );
    }

    #[test]
    fn new_app_beside_old_app_removes_it() {
        assert_eq!(
            action("Backglance.app", Sibling::Absent, Sibling::SameApp),
            BundleAction::StopAndRemoveOld
        );
    }

    // 别的叫 hindsight 的应用（bundle id 不同）绝不删
    #[test]
    fn new_app_keeps_another_hindsight() {
        assert_eq!(
            action("Backglance.app", Sibling::Absent, Sibling::Other),
            BundleAction::NoOp
        );
    }

    // 用户自己改了名的应用不动
    #[test]
    fn renamed_by_the_user_stays() {
        assert_eq!(
            action("My Tracker.app", Sibling::SameApp, Sibling::SameApp),
            BundleAction::NoOp
        );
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

    #[test]
    fn find_bundle_pids_matches_the_app_only() {
        let ps = "\
    1 /sbin/launchd
  612 /Applications/hindsight.app/Contents/MacOS/hindsight
  613 /Applications/hindsight.app/Contents/MacOS/hindsight --ocr-worker
  700 /Applications/hindsight.app.bak/Contents/MacOS/hindsight
  701 /Applications/Backglance.app/Contents/MacOS/hindsight
";
        let pids = find_bundle_pids(ps, Path::new("/Applications/hindsight.app"), 701);
        assert_eq!(pids, vec![612, 613]);
    }

    // 路径里有空格也认得出
    #[test]
    fn find_bundle_pids_reads_paths_with_spaces() {
        let ps = "  42 /Users/a/My Apps/hindsight.app/Contents/MacOS/hindsight\n";
        let pids = find_bundle_pids(ps, Path::new("/Users/a/My Apps/hindsight.app"), 1);
        assert_eq!(pids, vec![42]);
    }

    #[test]
    fn find_bundle_pids_skips_this_process() {
        let ps = "  42 /Applications/hindsight.app/Contents/MacOS/hindsight\n";
        assert!(find_bundle_pids(ps, Path::new("/Applications/hindsight.app"), 42).is_empty());
    }

    // 指向我们自己应用的符号链接也算别的东西：不打开、不删、不覆盖
    #[cfg(target_os = "macos")]
    #[test]
    fn classify_sibling_treats_a_symlink_as_another_app() {
        let dir = std::env::temp_dir().join(format!(
            "hindsight-rename-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let app = dir.join("hindsight.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.app</string></dict></plist>"#,
        )
        .unwrap();
        let link = dir.join("Backglance.app");
        std::os::unix::fs::symlink(&app, &link).unwrap();

        let real = classify_sibling(&app, Some("com.example.app"));
        let linked = classify_sibling(&link, Some("com.example.app"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(real, Sibling::SameApp));
        assert!(matches!(linked, Sibling::Other));
    }

    // ── 开机自动启动迁移 ──

    // 旧登记项的名字在三个平台都是 hindsight，不随可执行文件的名字变
    #[test]
    fn old_autostart_is_named_hindsight() {
        assert_eq!(old_autostart().unwrap().get_app_name(), "hindsight");
    }

    // ── GNOME 程序坞收藏迁移 ──

    fn replace(list: &str) -> Option<String> {
        replace_favorite(list, "hindsight.desktop", "Backglance.desktop")
    }

    #[test]
    fn replace_favorite_keeps_the_place() {
        let list = "['firefox.desktop', 'hindsight.desktop', 'org.gnome.Nautilus.desktop']";
        let moved = "['firefox.desktop', 'Backglance.desktop', 'org.gnome.Nautilus.desktop']";
        assert_eq!(replace(list).as_deref(), Some(moved));
    }

    // 新名字已经在收藏里：只去掉旧的，不重复
    #[test]
    fn replace_favorite_drops_the_old_one_when_both_are_there() {
        let list = "['Backglance.desktop', 'hindsight.desktop']";
        assert_eq!(replace(list).as_deref(), Some("['Backglance.desktop']"));
    }

    #[test]
    fn replace_favorite_leaves_lists_without_the_old_one() {
        assert_eq!(replace("['firefox.desktop']"), None);
        // 空列表 gsettings 打印成 @as []
        assert_eq!(replace("@as []"), None);
    }

    // 读不懂的格式不改
    #[test]
    fn replace_favorite_leaves_lists_it_cannot_read() {
        assert_eq!(replace("['hindsight.desktop', firefox.desktop]"), None);
    }
}
