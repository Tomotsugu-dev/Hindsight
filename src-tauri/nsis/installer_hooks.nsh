; NSIS installer hooks for Backglance. Tauri's template inserts each macro defined here at the
; start or end of its install or uninstall section.

; The app name before the rename. The executable keeps this name.
!define OLD_NAME "hindsight"
!define OLD_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\hindsight"

; Reads the folder of the install from before the rename into $R0, or "" if there is none.
!macro ReadOldInstallDir
    ClearErrors
    ReadRegStr $R0 HKCU "${OLD_UNINSTKEY}" "InstallLocation"
    ; The template writes it in quotes
    StrCpy $R1 $R0 1
    ${If} $R1 == '"'
        StrCpy $R0 $R0 -1 1
    ${EndIf}
!macroend

; If the shortcut hindsight.lnk in `dir` opens the executable in `old_dir`, renames it to the
; app name. If the template already made a shortcut with the new name, deletes the old one instead.
!macro MoveOldShortcut dir old_dir
    !insertmacro IsShortcutTarget "${dir}\${OLD_NAME}.lnk" "${old_dir}\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
        ${If} ${FileExists} "${dir}\${PRODUCTNAME}.lnk"
            Delete "${dir}\${OLD_NAME}.lnk"
        ${Else}
            Rename "${dir}\${OLD_NAME}.lnk" "${dir}\${PRODUCTNAME}.lnk"
            !insertmacro SetShortcutTarget "${dir}\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        ${EndIf}
    ${EndIf}
!macroend

; Before the install writes files: stops the running hindsight.exe. The app stays in the tray, so
; during an upgrade the old process keeps hindsight.exe locked and NSIS fails with
; "Error opening file for writing". The template's own check for a running app does not work
; well for tray apps, so this kills it.
!macro NSIS_HOOK_PREINSTALL
    DetailPrint "Stopping hindsight.exe before install..."
    nsExec::Exec '"taskkill" /F /IM hindsight.exe /T'
    Sleep 1000

    ; Remove an old all-users install. Older versions used installMode "both", so an all-users
    ; install in Program Files can sit beside this per-user install. The updater then updates only
    ; one of them, while a shortcut can open the other, and the user still sees the old version.
    ; If HKLM has one, runs its uninstaller silently. This asks for UAC once; if the user
    ; declines, skips it and asks them to uninstall it by hand.
    ; The uninstaller's "delete user data?" question uses /SD IDNO, so silent mode answers No.
    ; The database and screenshots are in %APPDATA%\hindsight, not in the install folder.
    ClearErrors
    ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\hindsight" "UninstallString"
    IfErrors machine_copy_done
    StrCmp $0 "" machine_copy_done
    DetailPrint "Removing legacy all-users installation..."
    ; UninstallString looks like "C:\Program Files\hindsight\uninstall.exe", with quotes.
    ; ShellExecute does not accept quotes in its file argument, so drop the first and last character
    StrCpy $1 $0 "" 1
    StrCpy $1 $1 -1
    ClearErrors
    ExecShellWait "runas" "$1" "/S"
    IfErrors 0 +2
    DetailPrint "Legacy copy NOT removed (elevation declined). Please uninstall the old 'hindsight' under Program Files manually."
    ; The uninstaller copies itself to a temp folder and returns at once. Wait 2 s so it deletes
    ; the all-users shortcuts before this install writes the current user's shortcuts
    Sleep 2000
    machine_copy_done:

    ; Installed before the rename: install over it, in its folder. The executable path stays the
    ; same, so its autostart entry and taskbar pins still open the app
    !insertmacro ReadOldInstallDir
    ${If} $R0 != ""
    ${AndIf} ${FileExists} "$R0\${MAINBINARYNAME}.exe"
        DetailPrint "Updating the install in $R0..."
        StrCpy $INSTDIR $R0
        SetOutPath $INSTDIR
    ${EndIf}
!macroend

; After the install: gives the shortcuts of the install from before the rename the new name.
; This install has written its own "Installed apps" entry, so deletes the old one.
!macro NSIS_HOOK_POSTINSTALL
    !insertmacro ReadOldInstallDir
    ${If} $R0 != ""
        !insertmacro MoveOldShortcut "$SMPROGRAMS" "$R0"
        !insertmacro MoveOldShortcut "$DESKTOP" "$R0"
        DeleteRegKey HKCU "${OLD_UNINSTKEY}"
        DeleteRegKey HKCU "Software\${MANUFACTURER}\${OLD_NAME}"
    ${EndIf}
!macroend

; 卸载主流程开始前：把 hindsight.exe 杀掉，避免它握着安装目录里的可执行文件
; 或 %APPDATA% 里的 SQLite/截图，导致后续 RMDir 删不干净。
; nsExec::Exec 是静默执行（无黑窗一闪），taskkill /F /T 强杀含子进程。
!macro NSIS_HOOK_PREUNINSTALL
    DetailPrint "Stopping hindsight.exe before uninstall..."
    nsExec::Exec '"taskkill" /F /IM hindsight.exe /T'
    Sleep 1000
!macroend

; After the uninstall has deleted the program files, registry entries and shortcuts.
!macro NSIS_HOOK_POSTUNINSTALL
    ; An autostart entry under the old name that the app did not move. The template deletes only
    ; the one under the new name
    ${If} $UpdateMode <> 1
        DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${OLD_NAME}"
    ${EndIf}

    ; Asks whether to delete the user data too.
    ; - SetShellVarContext current makes $APPDATA the current user's AppData\Roaming. In a
    ;   perMachine install, SHCTX is all_users by default and $APPDATA would be ProgramData.
    ; - /SD IDNO answers No in a silent uninstall, so data is never deleted without asking.
    ; - Yes deletes %APPDATA%\hindsight with RMDir /r.
    SetShellVarContext current
    MessageBox MB_YESNO|MB_ICONQUESTION \
        "Also delete all user data (database, screenshots, login info)?$\n$\nThis cannot be undone." \
        /SD IDNO IDYES delete_user_data
    Goto skip_user_data
    delete_user_data:
        RMDir /r "$APPDATA\hindsight"
    skip_user_data:
!macroend
