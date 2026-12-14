Unicode true
; Set the compression algorithm. Default is LZMA.
!if "{{compression}}" == ""
  SetCompressor /SOLID lzma
!else
  SetCompressor /SOLID "{{compression}}"
!endif

!include MUI2.nsh
!include FileFunc.nsh
!include x64.nsh
!include WordFunc.nsh
!include "StrFunc.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"
${StrLoc}

!define MANUFACTURER "{{manufacturer}}"
!define PRODUCTNAME "{{product_name}}"
!define FILEDISCRIPTION "{{file_description}}"
!define VERSION "{{version}}"
!define VERSIONWITHBUILD "{{version_with_build}}"
!define INSTALLMODE "{{install_mode}}"
!define LICENSE "{{license}}"
!define INSTALLERICON "{{installer_icon}}"
!define SIDEBARIMAGE "{{sidebar_image}}"
!define HEADERIMAGE "{{header_image}}"
!define MAINBINARYNAME "{{main_binary_name}}"
!define MAINBINARYSRCPATH "{{main_binary_path}}"
!define BUNDLEID "{{bundle_id}}"
!define COPYRIGHT "{{copyright}}"
!define OUTFILE "{{out_file}}"
!define ARCH "{{arch}}"
!define PLUGINSPATH "{{additional_plugins_path}}"
!define ALLOWDOWNGRADES "{{allow_downgrades}}"
!define DISPLAYLANGUAGESELECTOR "{{display_language_selector}}"
!define INSTALLWEBVIEW2MODE "{{install_webview2_mode}}"
!define WEBVIEW2INSTALLERARGS "{{webview2_installer_args}}"
!define WEBVIEW2BOOTSTRAPPERPATH "{{webview2_bootstrapper_path}}"
!define WEBVIEW2INSTALLERPATH "{{webview2_installer_path}}"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCTNAME}"
!define MANUPRODUCTKEY "Software\${MANUFACTURER}\${PRODUCTNAME}"
!define UNINSTALLERSIGNCOMMAND "{{uninstaller_sign_cmd}}"
!define ESTIMATEDSIZE "{{estimated_size}}"

Name "${PRODUCTNAME}"
BrandingText "${COPYRIGHT}"
OutFile "${OUTFILE}"

VIProductVersion "${VERSIONWITHBUILD}"
VIAddVersionKey "ProductName" "${PRODUCTNAME}"
VIAddVersionKey "FileDescription" "${PRODUCTNAME}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

; Plugins path, currently exists for linux only
!if "${PLUGINSPATH}" != ""
    !addplugindir "${PLUGINSPATH}"
!endif

!if "${UNINSTALLERSIGNCOMMAND}" != ""
  !uninstfinalize '${UNINSTALLERSIGNCOMMAND}'
!endif

; Handle install mode, `perUser`, `perMachine` or `both`
!if "${INSTALLMODE}" == "perMachine"
  RequestExecutionLevel highest
!endif

!if "${INSTALLMODE}" == "currentUser"
  RequestExecutionLevel user
!endif

!if "${INSTALLMODE}" == "both"
  !define MULTIUSER_MUI
  !define MULTIUSER_INSTALLMODE_INSTDIR "${PRODUCTNAME}"
  !define MULTIUSER_INSTALLMODE_COMMANDLINE
  !if "${ARCH}" == "x64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !else if "${ARCH}" == "arm64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !endif
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_KEY "${UNINSTKEY}"
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_VALUENAME "CurrentUser"
  !define MULTIUSER_INSTALLMODEPAGE_SHOWUSERNAME
  !define MULTIUSER_INSTALLMODE_FUNCTION RestorePreviousInstallLocation
  !define MULTIUSER_EXECUTIONLEVEL Highest
  !include MultiUser.nsh
!endif

; installer icon
!if "${INSTALLERICON}" != ""
  !define MUI_ICON "${INSTALLERICON}"
!endif

; installer sidebar image
!if "${SIDEBARIMAGE}" != ""
  !define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDEBARIMAGE}"
!endif

; installer header image
!if "${HEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE
  !define MUI_HEADERIMAGE_BITMAP  "${HEADERIMAGE}"
!endif

; Installer pages, must be ordered as they appear
; 1. Welcome Page
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME

; 2. License Page (if defined)
!if "${LICENSE}" != ""
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !insertmacro MUI_PAGE_LICENSE "${LICENSE}"
!endif

; 3. Install mode (if it is set to `both`)
!if "${INSTALLMODE}" == "both"
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !insertmacro MULTIUSER_PAGE_INSTALLMODE
!endif

Var PassiveMode

; 4-2. Choose CPU, NVIDIA or AMD edition
Var RadioCpuEdition
Var RadioGpuEdition
Var RadioAmdEdition
Var DialogChooseEdition
Var SelectedEdition
Function InheritInstalledEdition
  ${If} $SelectedEdition == "amd"
  ${OrIf} $SelectedEdition == "gpu"
  ${OrIf} $SelectedEdition == "cpu"
    Return
  ${EndIf}
  ; Keep this in sync with installed_edition in vrct-backend/src/compute.rs.
  StrCpy $0 "$INSTDIR\_internal"
  ${IfNot} ${FileExists} "$0\."
    StrCpy $0 "$INSTDIR\_internal.old"
  ${EndIf}
  ${If} ${FileExists} "$0\ct2-rocm\ctranslate2.dll"
    StrCpy $SelectedEdition "amd"
  ${ElseIf} ${FileExists} "$0\cublas64_12.dll"
    StrCpy $SelectedEdition "gpu"
  ${Else}
    StrCpy $SelectedEdition "cpu"
  ${EndIf}
FunctionEnd
Page custom PageChooseEdition PageLeaveChooseEdition
Function PageChooseEdition
    Call SkipIfPassive
    !insertmacro MUI_HEADER_TEXT "$(EditionTitle)" "$(EditionDescription)"
    nsDialogs::Create 1018
    Pop $DialogChooseEdition

    ${If} $DialogChooseEdition == error
        Abort
    ${EndIf}

    ${NSD_CreateRadioButton} 0 20u 100% 12u "$(EditionCpu)"
    Pop $RadioCpuEdition
    ${NSD_CreateRadioButton} 0 40u 100% 12u "$(EditionNvidia)"
    Pop $RadioGpuEdition
    ${NSD_CreateRadioButton} 0 60u 100% 24u "$(EditionAmd)"
    Pop $RadioAmdEdition

    ${If} $SelectedEdition == "gpu"
        SendMessage $RadioGpuEdition ${BM_SETCHECK} ${BST_CHECKED} 0
    ${ElseIf} $SelectedEdition == "amd"
        SendMessage $RadioAmdEdition ${BM_SETCHECK} ${BST_CHECKED} 0
    ${Else}
        SendMessage $RadioCpuEdition ${BM_SETCHECK} ${BST_CHECKED} 0
    ${EndIf}

    nsDialogs::Show
FunctionEnd

Function PageLeaveChooseEdition
    ${NSD_GetState} $RadioGpuEdition $0
    ${NSD_GetState} $RadioAmdEdition $1
    ${If} $0 == ${BST_CHECKED}
        StrCpy $SelectedEdition "gpu"
    ${ElseIf} $1 == ${BST_CHECKED}
        StrCpy $SelectedEdition "amd"
    ${Else}
        StrCpy $SelectedEdition "cpu"
    ${EndIf}
FunctionEnd

; Release channel (stable/beta) and specific-version pinning are controlled
; only via the /CHANNEL= and /VERSION= CLI flags (set by VRCT's own Updater
; tab -- see .onInit below and Section Install). Deliberately no GUI page
; for these: a user who double-clicks setup.exe standalone just gets the
; latest release of the channel this installer itself was published for,
; with no extra decisions to make.

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_COMPONENTS

; Maintenance can uninstall on Next. Choose the destination first, including
; when the user goes Back and selects a different folder.
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE PinInstallDirectory
!insertmacro MUI_PAGE_DIRECTORY

Var MenuInstallDirectory
!define MUI_PAGE_CUSTOMFUNCTION_PRE InitStartMenuFolder
Var SavedMenuFolder
Var AppStartMenuFolder
!insertmacro MUI_PAGE_STARTMENU Application $AppStartMenuFolder

Function InitStartMenuFolder
  Call SkipIfPassive
  ; Preserve edits on Back within a copy. On a different destination load
  ; its saved choice (or MUI's default for a new installation).
  System::Call 'kernel32::CompareStringOrdinal(w "$MenuInstallDirectory", i -1, w "$INSTDIR", i -1, i 0) i.r0'
  ${If} $0 != 2
    ReadINIStr $AppStartMenuFolder "$INSTDIR\vrct-maintenance.ini" "Maintenance" "StartMenu"
    StrCpy $MenuInstallDirectory $INSTDIR
  ${EndIf}
FunctionEnd

; Offer maintenance only for a registration belonging to the selected folder.
Var RemovePreviousPackage
Var RegisteredDirectory
Var MatchesInstallDirectory
Var SelectedInstallPath
Var InstallDirectoryHandle
Var CreatedInstallDirectory
; Used by the bundler's language files (olderOrUnknownVersionInstalled, webview2*Error),
; so they must be declared before the language files are included
Var ExistingVersionKind
Var Webview2DownloadResult
Var Webview2InstallExitCode
Page custom PageReinstall PageLeaveReinstall
Function FindMaintenanceRegistration
  StrCpy $R7 ""
  StrCpy $R6 ""
  StrCpy $0 0
  wix_loop:
    EnumRegKey $1 HKLM "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall" $0
    StrCmp $1 "" wix_done ; Exit loop if there is no more keys to loop on
    IntOp $0 $0 + 1
    ReadRegStr $R0 HKLM "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$1" "DisplayName"
    ReadRegStr $R1 HKLM "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$1" "Publisher"
    StrCmp $R0 "${PRODUCTNAME}" 0 wix_loop
    StrCmp $R1 "${MANUFACTURER}" 0 wix_loop
    ; Windows Installer identifies an installed product by the subkey GUID.
    ; Bind the location check and the uninstall operation to that same product.
    StrCpy $R6 $1
    Call MatchMsiProduct
    StrCmp $MatchesInstallDirectory "1" 0 wix_loop
    StrCpy $R7 "wix"
    Return
  wix_done:

  Call MatchNsisRegistration
  ${IfThen} $MatchesInstallDirectory == "1" ${|} StrCpy $R7 "nsis" ${|}
FunctionEnd

Function MatchMsiProduct
  Push $0
  Push $1
  StrCpy $MatchesInstallDirectory 0
  ; MsiGetProductInfo accepts a product code and rejects malformed keys.
  System::Call 'msi::MsiGetProductInfoW(w R6, w "InstallLocation", w .r0, *i ${NSIS_MAX_STRLEN}) i.r1'
  ${If} $1 == 0
    StrCpy $RegisteredDirectory $0
    Call MatchMaintenanceDirectory
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd

Function CompareMaintenanceVersion
  StrCpy $ExistingVersionKind "$(older)"
  ${If} $R7 == "wix"
    ReadRegStr $R0 HKLM "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$R6" "DisplayVersion"
  ${Else}
    ReadRegStr $R0 SHCTX "${UNINSTKEY}" "DisplayVersion"
  ${EndIf}
  ${IfThen} $R0 == "" ${|} StrCpy $ExistingVersionKind "$(unknown)" ${|}

  nsis_tauri_utils::SemverCompare "${VERSION}" $R0
  Pop $R0
FunctionEnd

Function PageReinstall
  Call FindMaintenanceRegistration
  ${IfThen} $R7 == "" ${|} Abort ${|}
  Call CompareMaintenanceVersion
  ; Reinstalling the same version
  ${If} $R0 == 0
    StrCpy $R1 "$(alreadyInstalledLong)"
    StrCpy $R2 "$(addOrReinstall)"
    StrCpy $R3 "$(uninstallApp)"
    !insertmacro MUI_HEADER_TEXT "$(alreadyInstalled)" "$(chooseMaintenanceOption)"
    StrCpy $R5 "2"
  ; Upgrading
  ${ElseIf} $R0 == 1
    StrCpy $R1 "$(olderOrUnknownVersionInstalled)"
    StrCpy $R2 "$(uninstallBeforeInstalling)"
    StrCpy $R3 "$(dontUninstall)"
    !insertmacro MUI_HEADER_TEXT "$(alreadyInstalled)" "$(chooseHowToInstall)"
    StrCpy $R5 "1"
  ; Downgrading
  ${ElseIf} $R0 == -1
    StrCpy $R1 "$(newerVersionInstalled)"
    StrCpy $R2 "$(uninstallBeforeInstalling)"
    !if "${ALLOWDOWNGRADES}" == "true"
      StrCpy $R3 "$(dontUninstall)"
    !else
      StrCpy $R3 "$(dontUninstallDowngrade)"
    !endif
    !insertmacro MUI_HEADER_TEXT "$(alreadyInstalled)" "$(chooseHowToInstall)"
    StrCpy $R5 "1"
  ${Else}
    Abort
  ${EndIf}

  Call SkipIfPassive

  nsDialogs::Create 1018
  Pop $R4
  ${IfThen} $(^RTL) == 1 ${|} nsDialogs::SetRTL $(^RTL) ${|}

  ${NSD_CreateLabel} 0 0 100% 24u $R1
  Pop $R1

  ${NSD_CreateRadioButton} 30u 50u -30u 8u $R2
  Pop $R2

  ${NSD_CreateRadioButton} 30u 70u -30u 8u $R3
  Pop $R3
  ; disable this radio button if downgrading and downgrades are disabled
  !if "${ALLOWDOWNGRADES}" == "false"
    ${IfThen} $R0 == -1 ${|} EnableWindow $R3 0 ${|}
  !endif
  ; Back can change the installation and what the second choice means.
  SendMessage $R2 ${BM_SETCHECK} ${BST_CHECKED} 0

  ${NSD_SetFocus} $R2
  nsDialogs::Show
FunctionEnd
Function PageLeaveReinstall
  StrCpy $RemovePreviousPackage 0
  ${NSD_GetState} $R2 $R1

  ; $R5 holds whether we are reinstalling the same version or not
  ; $R5 == "1" -> different versions
  ; $R5 == "2" -> same version
  ;
  ; $R1 holds the radio buttons state. its meaning is dependant on the context
  StrCmp $R5 "1" 0 +2 ; Existing install is not the same version?
    StrCmp $R1 "1" reinst_uninstall reinst_done ; $R1 == "1", then user chose to uninstall existing version, otherwise skip uninstalling
  StrCmp $R1 "1" reinst_done ; Same version? skip uninstalling

  reinst_uninstall:
    ; Re-read the registration just before maintenance. Always operate on
    ; the directory chosen by the user, even when it has a filesystem alias.
    ${If} $R7 == "wix"
      Call MatchMsiProduct
    ${Else}
      Call MatchNsisRegistration
    ${EndIf}
    ${IfThen} $MatchesInstallDirectory != "1" ${|} Abort "$(unableToUninstall)" ${|}
    ${If} $R7 == "nsis"
    ${AndIf} $R5 == "1"
      ; A clean update retires obsolete files in the package transaction.
      ; Keep the registration, links and working runtime during download.
      StrCpy $RemovePreviousPackage 1
      Return
    ${EndIf}
    Call CheckInstallProcesses
    StrCpy $4 "$INSTDIR"
    ClearErrors
    ${If} $R7 == "wix"
      ; Closing the app can take several seconds. MSI resolves the product
      ; again at execution, so verify its current location after that wait.
      Call MatchMsiProduct
      ${IfThen} $MatchesInstallDirectory != 1 ${|} Abort "$(unableToUninstall)" ${|}
      HideWindow
      ClearErrors
      ExecWait '"$SYSDIR\msiexec.exe" /x "$R6"' $0
    ${Else}
      ; Run this setup's path-scoped uninstaller. Old uninstallers use an
      ; image-name kill even when launched with the correct _?= directory.
      Call RecoverPackage
      ${IfNot} ${FileExists} "$4\uninstall.exe"
        Abort "$(unableToUninstall)"
      ${EndIf}
      InitPluginsDir
      WriteUninstaller "$PLUGINSDIR\vrct-maintenance.exe"
      IfErrors 0 +2
        Abort "$(unableToUninstall)"
      ; Preserve the legacy dictionary before the uninstaller removes _internal.
      Call InheritInstalledEdition
      Push "_internal"
      Call PreserveDictionary
      Push "_internal.old"
      Call PreserveDictionary
      HideWindow
      ClearErrors
      ExecWait '"$PLUGINSDIR\vrct-maintenance.exe" /UILANG=$(AppLocale) _?=$4' $0
    ${EndIf}

    BringToFront

    ${IfThen} ${Errors} ${|} StrCpy $0 2 ${|} ; ExecWait failed, set fake exit code

    ${If} $0 <> 0
    ${OrIf} ${FileExists} "$4\${MAINBINARYNAME}.exe"
      ${If} $0 = 1 ; User aborted uninstaller?
        StrCmp $R5 "2" 0 +2 ; Is the existing install the same version?
          Quit ; ...yes, already installed, we are done
        Abort
      ${EndIf}
      MessageBox MB_ICONEXCLAMATION "$(unableToUninstall)"
      Abort
    ${ElseIf} $R5 == "2"
      ; The parent kept the directory open while the child uninstalled it.
      Call ReleaseInstallDirectory
      RMDir "$4"
      SetErrorLevel 0
      Quit ; The user selected Uninstall, not Reinstall.
    ${EndIf}
  reinst_done:
FunctionEnd

Function PreserveDictionary
  Pop $2
  StrCpy $0 "$INSTDIR\$2\sudachi\system.dic"
  ${If} ${FileExists} "$0"
  ${AndIfNot} ${FileExists} "$INSTDIR\weights\sudachi\legacy.dic"
    ClearErrors
    CreateDirectory "$INSTDIR\weights\sudachi"
    IfErrors dictionary_failed
    ; A backup on the same volume can be moved without a second full copy.
    ; Keep the active dictionary in place until maintenance has succeeded.
    ${If} $2 == "_internal.old"
      Rename "$0" "$INSTDIR\weights\sudachi\legacy.dic"
      IfErrors 0 dictionary_done
      ClearErrors
    ${EndIf}
    GetTempFileName $1 "$INSTDIR\weights\sudachi"
    IfErrors dictionary_failed
    System::Call 'kernel32::CopyFileW(w r0, w r1, i 0) i.r0'
    StrCmp $0 0 dictionary_temp_failed
    Rename "$1" "$INSTDIR\weights\sudachi\legacy.dic"
    IfErrors dictionary_temp_failed
  ${EndIf}
  dictionary_done:
  Return
  dictionary_temp_failed:
    Delete "$1"
  dictionary_failed:
    Abort "Could not preserve the existing Sudachi dictionary."
FunctionEnd

; Get the normalized path of an existing directory, including through a
; junction or a short name. Preserve the caller's WiX enumeration registers.
!macro MaintenanceDirectoryFunctions prefix
Function ${prefix}FinalDirectoryPath
  Exch $0
  Push $1
  Push $2
  StrCpy $1 $0 1
  StrCpy $2 $0 1 -1
  ${If} $1 == '"'
  ${AndIf} $2 == '"'
    StrCpy $0 $0 -1 1
  ${EndIf}
  ; Relative registry values must never resolve against the setup's cwd.
  StrCpy $1 $0 2
  StrCpy $2 $0 2 1
  ${If} $1 != "\\"
  ${AndIf} $2 != ":\"
    StrCpy $0 ""
  ${EndIf}
  ; An MSI directory property commonly includes a trailing separator.
  StrCpy $1 $0 1 -1
  StrLen $2 $0
  ${If} $1 == "\"
  ${AndIf} $2 > 3
    StrCpy $0 $0 -1
  ${EndIf}
  System::Call 'kernel32::CreateFileW(w r0, i 0, i 7, p 0, i 3, i 0x02000000, p 0) p.r1'
  StrCpy $0 ""
  ${If} $1 P<> -1
    System::Call 'kernel32::GetFinalPathNameByHandleW(p r1, w .r0, i ${NSIS_MAX_STRLEN}, i 0) i.r2'
    ${If} $2 == 0
    ${OrIf} $2 >= ${NSIS_MAX_STRLEN}
      StrCpy $0 ""
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r1)'
  ${EndIf}
  Pop $2
  Pop $1
  Exch $0
FunctionEnd

Function ${prefix}MatchMaintenanceDirectory
  Push $0
  Push $1
  Push $RegisteredDirectory
  Call ${prefix}FinalDirectoryPath
  Pop $0
  StrCpy $MatchesInstallDirectory "0"
  ${If} $0 != ""
    Push $INSTDIR
    Call ${prefix}FinalDirectoryPath
    Pop $1
    ; NSIS StrCmpS uses linguistic comparison (e.g. NFC and NFD compare equal).
    System::Call 'kernel32::CompareStringOrdinal(w r0, i -1, w r1, i -1, i 0) i.r1'
    StrCmp $1 2 0 +2 ; CSTR_EQUAL
      StrCpy $MatchesInstallDirectory "1"
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd

Function ${prefix}ReleaseInstallDirectory
  ${If} $InstallDirectoryHandle != ""
    System::Call 'kernel32::CloseHandle(p $InstallDirectoryHandle)'
    StrCpy $InstallDirectoryHandle ""
  ${EndIf}
  ${If} $CreatedInstallDirectory != ""
    RMDir "$CreatedInstallDirectory" ; only an empty, newly selected folder
    StrCpy $CreatedInstallDirectory ""
  ${EndIf}
FunctionEnd

!if "${prefix}" == ""
Function CheckInstallAncestors
  ; Resolve the deepest existing ancestor first. The destination itself
  ; may not exist yet and an earlier component may be a junction/8.3 name.
  System::Call 'kernel32::GetFullPathNameW(w "$INSTDIR", i ${NSIS_MAX_STRLEN}, w .r0, p 0) i.r1'
  ${IfThen} $1 == 0 ${|} Goto ancestor_error ${|}
  ${IfThen} $1 >= ${NSIS_MAX_STRLEN} ${|} Goto ancestor_error ${|}
  StrCpy $3 ""
  ${Do}
    System::Call 'kernel32::GetFileAttributesW(w r0) i.r1 ?e'
    Pop $2
    ${IfThen} $1 != -1 ${|} ${ExitDo} ${|}
    StrCmp $2 2 +2
      StrCmp $2 3 0 ancestor_error
    ${GetFileName} "$0" $1
    StrCmp $1 "" ancestor_error
    StrCpy $3 "\$1$3"
    ${GetParent} "$0" $0
    ; FileFunc returns "D:" for a child of the volume root. Win32 treats
    ; that spelling as the drive's current directory.
    StrCpy $1 $0 "" 1
    ${IfThen} $1 == ":" ${|} StrCpy $0 "$0\" ${|}
  ${Loop}
  Push $0
  Call FinalDirectoryPath
  Pop $0
  StrCmp $0 "" ancestor_error
  StrCpy $0 "$0$3"
  ; An existing child can be repaired in place. The parent's transaction
  ; also contains executable copies, but its new/old slots are never roots.
  ${GetFileName} "$0" $1
  ${GetParent} "$0" $2
  ${If} $1 == "new"
  ${OrIf} $1 == "old"
    ${If} ${FileExists} "$2\VRCT-package-transaction-v1"
      Abort "Choose a folder outside the package transaction at $2."
    ${EndIf}
  ${EndIf}
  ${If} ${FileExists} "$0\vrct-maintenance.ini"
  ${OrIf} ${FileExists} "$0\${MAINBINARYNAME}.exe"
  ${OrIf} ${FileExists} "$0\VRCT-sidecar.exe"
  ${OrIf} ${FileExists} "$0\.vrct-update\VRCT-package-transaction-v1"
    Return
  ${EndIf}
  ${Do}
    ${GetFileName} "$0" $1
    ${GetParent} "$0" $2
    StrCmp $2 "" ancestor_done
    StrCmp $2 $0 ancestor_done
    StrCpy $0 $2
    ${If} $1 == "_internal"
    ${OrIf} $1 == "_internal.old"
    ${OrIf} $1 == ".vrct-update"
    ${OrIf} $1 == "weights"
    ${OrIf} $1 == "logs"
    ${OrIf} $1 == "ime"
      ${If} ${FileExists} "$0\${MAINBINARYNAME}.exe"
      ${OrIf} ${FileExists} "$0\VRCT-sidecar.exe"
      ${OrIf} ${FileExists} "$0\vrct-maintenance.ini"
      ${OrIf} ${FileExists} "$0\.vrct-update\VRCT-package-transaction-v1"
        Abort "Choose a folder outside the managed files of the installation at $0."
      ${EndIf}
    ${EndIf}
  ${Loop}
  ancestor_error:
    Abort "Could not inspect the selected installation path."
  ancestor_done:
FunctionEnd
!endif

Function ${prefix}PinInstallDirectory
  Call ${prefix}ReleaseInstallDirectory
  StrCpy $SelectedInstallPath $INSTDIR
  !if "${prefix}" == ""
    Call CheckInstallAncestors
  !endif
  StrCpy $3 0
  !if "${prefix}" == ""
    ${IfNot} ${FileExists} "$INSTDIR\."
      ${GetParent} "$INSTDIR" $0
      CreateDirectory "$0"
      System::Call 'kernel32::CreateDirectoryW(w "$INSTDIR", p 0) i.r3'
    ${EndIf}
  !endif
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR") i.r1'
  ${IfThen} $1 == -1 ${|} Abort "Could not inspect the selected VRCT directory." ${|}
  IntOp $1 $1 & 0x10
  ${IfThen} $1 == 0 ${|} Abort "The selected VRCT path is not a directory." ${|}
  ; Open the directory once, following junctions. Denying delete sharing
  ; keeps its physical name bound to this directory throughout maintenance.
  System::Call 'kernel32::CreateFileW(w "$INSTDIR", i 0, i 3, p 0, i 3, i 0x02000000, p 0) p.r0'
  ${IfThen} $0 P= -1 ${|} Abort "Could not open the selected VRCT directory." ${|}
  StrCpy $InstallDirectoryHandle $0
  System::Call 'kernel32::GetFinalPathNameByHandleW(p r0, w .r1, i ${NSIS_MAX_STRLEN}, i 0) i.r2'
  ${If} $2 == 0
  ${OrIf} $2 >= ${NSIS_MAX_STRLEN}
    Abort "Could not resolve the selected VRCT directory."
  ${EndIf}
  ; NSIS, PowerShell and the shell links expect normal DOS or UNC paths.
  StrCpy $0 $1 8
  ${If} $0 == "\\?\UNC\"
    StrCpy $0 $1 "" 8
    StrCpy $INSTDIR "\\$0"
  ${Else}
    StrCpy $INSTDIR $1 "" 4
  ${EndIf}
  ${IfThen} $3 != 0 ${|} StrCpy $CreatedInstallDirectory $INSTDIR ${|}
FunctionEnd

Function ${prefix}CheckSelectedDirectory
  Push $0
  Push $1
  Push $2
  System::Call 'kernel32::GetFinalPathNameByHandleW(p $InstallDirectoryHandle, w .r0, i ${NSIS_MAX_STRLEN}, i 0) i.r2'
  ${If} $2 == 0
  ${OrIf} $2 >= ${NSIS_MAX_STRLEN}
    Goto selected_directory_changed
  ${EndIf}
  Push $SelectedInstallPath
  Call ${prefix}FinalDirectoryPath
  Pop $1
  System::Call 'kernel32::CompareStringOrdinal(w r0, i -1, w r1, i -1, i 0) i.r2'
  StrCmp $2 2 0 selected_directory_changed
  Push $INSTDIR
  Call ${prefix}FinalDirectoryPath
  Pop $1
  System::Call 'kernel32::CompareStringOrdinal(w r0, i -1, w r1, i -1, i 0) i.r2'
  StrCmp $2 2 0 selected_directory_changed
  Pop $2
  Pop $1
  Pop $0
  Return
  selected_directory_changed:
  Pop $2
  Pop $1
  Pop $0
  Abort "The selected VRCT directory has changed."
FunctionEnd
!macroend
!insertmacro MaintenanceDirectoryFunctions ""
!insertmacro MaintenanceDirectoryFunctions "un."
!include "..\..\..\..\nsis\registration.nsh"

; 7. Installation page
!insertmacro MUI_PAGE_INSTFILES



; 8. Finish page
;
; Don't auto jump to finish page after installation page,
; because the installation page has useful info that can be used debug any issues with the installer.
!define MUI_FINISHPAGE_NOAUTOCLOSE
; Use show readme button in the finish page as a button create a desktop shortcut
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(createDesktop)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateDesktopShortcut
; Show run app after installation.
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_FINISH

Function RunMainBinary
  Call CheckSelectedDirectory
  nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
FunctionEnd

; Uninstaller Pages
; 1. Confirm uninstall page
Var DeleteAppDataCheckbox
Var DeleteAppDataCheckboxState
!define /ifndef WS_EX_LAYOUTRTL         0x00400000
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow
Function un.ConfirmShow
    FindWindow $1 "#32770" "" $HWNDPARENT ; Find inner dialog
    ${If} $(^RTL) == 1
      System::Call 'USER32::CreateWindowEx(i${__NSD_CheckBox_EXSTYLE}|${WS_EX_LAYOUTRTL},t"${__NSD_CheckBox_CLASS}",t "$(deleteAppData)",i${__NSD_CheckBox_STYLE},i 50,i 100,i 400, i 25,i$1,i0,i0,i0)i.s'
    ${Else}
      System::Call 'USER32::CreateWindowEx(i${__NSD_CheckBox_EXSTYLE},t"${__NSD_CheckBox_CLASS}",t "$(deleteAppData)",i${__NSD_CheckBox_STYLE},i 0,i 100,i 400, i 25,i$1,i0,i0,i0)i.s'
    ${EndIf}
    Pop $DeleteAppDataCheckbox
    SendMessage $HWNDPARENT ${WM_GETFONT} 0 0 $1
    SendMessage $DeleteAppDataCheckbox ${WM_SETFONT} $1 1
FunctionEnd
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave
Function un.ConfirmLeave
    SendMessage $DeleteAppDataCheckbox ${BM_GETCHECK} 0 0 $DeleteAppDataCheckboxState
FunctionEnd
!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive
!insertmacro MUI_UNPAGE_CONFIRM

; 2. Uninstalling Page
!insertmacro MUI_UNPAGE_INSTFILES

;Languages
{{#each languages}}
!insertmacro MUI_LANGUAGE "{{this}}"
{{/each}}
!insertmacro MUI_RESERVEFILE_LANGDLL
{{#each language_files}}
  !include "{{this}}"
{{/each}}

!include "..\..\..\..\nsis\ui-language.nsh"

!macro SetContext
  !if "${INSTALLMODE}" == "currentUser"
    SetShellVarContext current
  !else if "${INSTALLMODE}" == "perMachine"
    SetShellVarContext all
  !endif

  ${If} ${RunningX64}
    !if "${ARCH}" == "x64"
      SetRegView 64
    !else if "${ARCH}" == "arm64"
      SetRegView 64
    !else
      SetRegView 32
    !endif
  ${EndIf}
!macroend

Var TargetVersion
Var SelectedChannel
Function .onInit
  ${GetOptions} $CMDLINE "/P" $PassiveMode
  IfErrors +2 0
    StrCpy $PassiveMode 1

  ; Preselect the edition when launched from within the app
  ; (/EDITION=cpu, /EDITION=gpu or /EDITION=amd). The page
  ; is still shown so the user can change their mind before installing.
  ${GetOptions} $CMDLINE "/EDITION=" $0
  IfErrors +2 0
    StrCpy $SelectedEdition $0

  ; Pin the downloaded app package to a specific released version instead of
  ; always fetching the latest from the HF "main" revision (e.g.
  ; "/VERSION=3.4.2" for rollback). Falls back to latest when omitted.
  ${GetOptions} $CMDLINE "/VERSION=" $0
  IfErrors +2 0
    StrCpy $TargetVersion $0

  ; Default the release channel page to whatever channel this very
  ; installer was itself built/published for (a setup.exe downloaded from
  ; the beta GitHub release has "-beta"/"-rc" baked into ${VERSION}), so a
  ; standalone run without any flags still lands on a sensible default.
  ${StrLoc} $0 "${VERSION}" "-beta" ">"
  ${If} $0 == ""
    ${StrLoc} $0 "${VERSION}" "-rc" ">"
  ${EndIf}
  ${If} $0 == ""
    StrCpy $SelectedChannel "stable"
  ${Else}
    StrCpy $SelectedChannel "beta"
  ${EndIf}

  ; Launched from within the app (e.g. the user is on the beta channel and
  ; clicks "reinstall"/"switch edition"): use VRCT's current channel setting
  ; instead of the baked-in default above.
  ${GetOptions} $CMDLINE "/CHANNEL=" $0
  IfErrors +2 0
    StrCpy $SelectedChannel $0

  !insertmacro SetContext

  ${If} $INSTDIR == ""
    ; Set default install location
    !if "${INSTALLMODE}" == "perMachine"
      ${If} ${RunningX64}
        !if "${ARCH}" == "x64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else if "${ARCH}" == "arm64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else
          StrCpy $INSTDIR "$PROGRAMFILES\${PRODUCTNAME}"
        !endif
      ${Else}
        StrCpy $INSTDIR "$PROGRAMFILES\${PRODUCTNAME}"
      ${EndIf}
    !else if "${INSTALLMODE}" == "currentUser"
      StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"
    !endif

    Call RestorePreviousInstallLocation
  ${EndIf}


  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_INIT
  !endif
  Call SelectInstallerLanguage
  ${If} ${Silent}
  ${OrIf} $PassiveMode == 1
    Call PinInstallDirectory
  ${EndIf}
FunctionEnd


Section EarlyChecks
  ; Unattended installs do not offer the maintenance page's uninstall choice.
  !if "${ALLOWDOWNGRADES}" == "false"
  ${IfNot} ${Silent}
    StrCmp $PassiveMode 1 0 silent_downgrades_done
  ${EndIf}
    Call FindMaintenanceRegistration
    StrCmp $R7 "" silent_downgrades_done
    Call CompareMaintenanceVersion
    ; If downgrading
    ${If} $R0 == -1
      System::Call 'kernel32::AttachConsole(i -1)i.r0'
      ${If} $0 != 0
        System::Call 'kernel32::GetStdHandle(i -11)i.r0'
        System::call 'kernel32::SetConsoleTextAttribute(i r0, i 0x0004)' ; set red color
        FileWrite $0 "$(silentDowngrades)"
      ${EndIf}
      Abort
    ${EndIf}
  silent_downgrades_done:
  !endif

SectionEnd

Section WebView2
  ; Check if Webview2 is already installed and skip this section
  ${If} ${RunningX64}
    ReadRegStr $4 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${Else}
    ReadRegStr $4 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${EndIf}
  ReadRegStr $5 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"

  ${If} $4 != ""
  ${AndIf} $4 != "0.0.0.0"
  ${AndIf} ${FileExists} "$PROGRAMFILES32\Microsoft\EdgeWebView\Application\$4\msedgewebview2.exe"
    Goto webview2_done
  ${EndIf}
  ${If} $5 != ""
  ${AndIf} $5 != "0.0.0.0"
  ${AndIf} ${FileExists} "$LOCALAPPDATA\Microsoft\EdgeWebView\Application\$5\msedgewebview2.exe"
    Goto webview2_done
  ${EndIf}

  ; Sandbox can have a stale Edge Update version and a newer runtime already on disk.
  ; VRCT checks these folders with the WebView2 loader at launch.
  FindFirst $2 $3 "$PROGRAMFILES32\Microsoft\EdgeWebView\Application\*.*.*.*"
  ${DoWhile} $3 != ""
    ${If} ${FileExists} "$PROGRAMFILES32\Microsoft\EdgeWebView\Application\$3\msedgewebview2.exe"
    ${AndIf} ${FileExists} "$PROGRAMFILES32\Microsoft\EdgeWebView\Application\$3\msedge.dll"
      FindClose $2
      DetailPrint "Using the existing WebView2 Runtime in $3."
      Goto webview2_done
    ${EndIf}
    FindNext $2 $3
  ${Loop}
  FindClose $2

  ; Webview2 install modes
  !if "${INSTALLWEBVIEW2MODE}" == "downloadBootstrapper"
    Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
    DetailPrint "$(webview2Downloading)"
    NSISdl::download "https://go.microsoft.com/fwlink/p/?LinkId=2124703" "$TEMP\MicrosoftEdgeWebview2Setup.exe"
    Pop $0
    ${If} $0 == "success"
      DetailPrint "$(webview2DownloadSuccess)"
    ${Else}
      StrCpy $Webview2DownloadResult $0
      DetailPrint "$(webview2DownloadError)"
      Abort "$(webview2AbortError)"
    ${EndIf}
    StrCpy $6 "$TEMP\MicrosoftEdgeWebview2Setup.exe"
    Goto install_webview2
  !endif

  !if "${INSTALLWEBVIEW2MODE}" == "embedBootstrapper"
    InitPluginsDir
    File "/oname=$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" "${WEBVIEW2BOOTSTRAPPERPATH}"
    DetailPrint "$(installingWebview2)"
    StrCpy $6 "$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe"
    Goto install_webview2
  !endif

  !if "${INSTALLWEBVIEW2MODE}" == "offlineInstaller"
    Delete "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
    File "/oname=$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe" "${WEBVIEW2INSTALLERPATH}"
    DetailPrint "$(installingWebview2)"
    StrCpy $6 "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
    Goto install_webview2
  !endif

  Goto webview2_done

  install_webview2:
    DetailPrint "$(installingWebview2)"
    ; $6 holds the path to the webview2 installer
    ClearErrors
    ExecWait '"$6" ${WEBVIEW2INSTALLERARGS} /install' $1
    IfErrors 0 +2
      StrCpy $1 -1
    ; The bootstrapper/offline installer is only needed for this invocation.
    ; Remove it before handling the exit code so failure paths do not leave a
    ; stale multi-megabyte installer in %TEMP% either.
    Delete "$6"
    ${If} $1 == 0
      DetailPrint "$(webview2InstallSuccess)"
    ${Else}
      StrCpy $Webview2InstallExitCode $1
      DetailPrint "$(webview2InstallError)"
      Abort "$(webview2AbortError)"
    ${EndIf}
  webview2_done:
SectionEnd

!macro RunTargetProcess mode options
  ; A 32-bit PowerShell cannot read MainModule of a 64-bit VRCT.
  StrCpy $R0 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  ${If} ${FileExists} "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
    StrCpy $R0 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  ${EndIf}
  StrCpy $R1 ""
  ${IfThen} $DeleteAppDataCheckboxState == 1 ${|} StrCpy $R1 "-RemoveAppData" ${|}
  nsExec::ExecToLog '"$R0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\vrct-target-process.ps1" -Mode ${mode} -ExecutablePath "$INSTDIR\${MAINBINARYNAME}.exe" -SidecarPath "$INSTDIR\VRCT-sidecar.exe" ${options} $R1'
  Pop $R0
!macroend

!macro CheckIfAppIsRunning options prefix
  Call ${prefix}CheckSelectedDirectory
  InitPluginsDir
  File "/oname=$PLUGINSDIR\vrct-target-process.ps1" "..\..\..\..\nsis\target-process.ps1"
  !insertmacro RunTargetProcess Check "${options}"
  ${If} $R0 == 2
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode != 1
      MessageBox MB_OKCANCEL "$(appRunningOkKill)" IDOK +2
      Abort "$(appRunning)"
    ${EndIf}
    Call ${prefix}CheckSelectedDirectory
    !insertmacro RunTargetProcess Close "${options}"
  ${EndIf}
  ${If} $R0 != 0
    DetailPrint "$(failedToKillApp)"
    Abort "$(failedToKillApp)"
  ${EndIf}
  Call ${prefix}CheckSelectedDirectory
!macroend

; The interactive check has already unpacked the helper and obtained any
; consent to close the app. If it restarted while waiting, abort the write.
!macro RecheckStopped options prefix
  Call ${prefix}CheckSelectedDirectory
  !insertmacro RunTargetProcess Check "${options}"
  ${If} $R0 != 0
    Call ${prefix}UnlockRegistration
    ${IfThen} $R0 == 2 ${|} Abort "$(appRunning)" ${|}
    Abort "$(failedToKillApp)"
  ${EndIf}
  Call ${prefix}CheckSelectedDirectory
!macroend

Function CheckInstallProcesses
  !insertmacro CheckIfAppIsRunning "-PreserveDictionary" ""
FunctionEnd

; In: $R0 = the Windows "ProxyServer" setting. Out: $R0 = the proxy for HTTPS,
; or "" when there is none. The setting is either "host:port" for every
; protocol or "http=host:port;https=host:port;...".
Function SystemProxyForHttps
  Push $1
  ${StrLoc} $1 $R0 "=" ">"
  ${If} $1 != ""
    ${StrLoc} $1 $R0 "https=" ">"
    ${If} $1 != ""
      IntOp $1 $1 + 6
    ${Else}
      ${StrLoc} $1 $R0 "http=" ">"
      ${If} $1 == ""
        StrCpy $R0 ""
        Goto done
      ${EndIf}
      IntOp $1 $1 + 5
    ${EndIf}
    StrCpy $R0 $R0 "" $1
    ${StrLoc} $1 $R0 ";" ">"
    ${If} $1 != ""
      StrCpy $R0 $R0 $1
    ${EndIf}
  ${EndIf}
  done:
  Pop $1
FunctionEnd

!macro PackageTransaction action
  InitPluginsDir
  File "/oname=$PLUGINSDIR\package-transaction.ps1" "..\..\..\..\nsis\package-transaction.ps1"
  StrCpy $0 ""
  !if "${action}" == "Commit"
    ${IfThen} $RemovePreviousPackage == 1 ${|} StrCpy $0 "-RemovePrevious" ${|}
  !endif
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\package-transaction.ps1" -Action ${action} -Root "$INSTDIR" -MainBinary "${MAINBINARYNAME}.exe" $0'
  Pop $0
  ${IfThen} $0 != 0 ${|} Abort "Could not ${action} the VRCT package in $INSTDIR." ${|}
!macroend

Function RecoverPackage
  ${If} ${FileExists} "$INSTDIR\.vrct-update\."
    !insertmacro PackageTransaction Recover
  ${EndIf}
FunctionEnd

Section Install
  Call CheckInstallProcesses
  Call RecoverPackage
  !addplugindir "..\..\..\..\nsis\plugins\x86-unicode"
  ; 指定のURLからファイルをダウンロード
  !define SOFTWARE_RELEASE_REPO "ms-software/VRCT"
  !define SOFTWARE_RELEASE_REPO_BETA "ms-software/VRCT-beta"
  !define SOFTWARE_DOWNLOAD_FILENAME "VRCT.zip"
  !define SOFTWARE_DOWNLOAD_FILENAME_GPU "VRCT_cuda.zip"
  !define SOFTWARE_DOWNLOAD_FILENAME_AMD "VRCT_amd.zip"

  ; Free-space budget (MiB) per edition. The compressed archive is written to
  ; %TEMP%, the extracted tree to $INSTDIR, and both exist at once during
  ; extraction, so a same-drive install needs DOWNLOAD + EXTRACT together.
  ; Measured 2026-08: VRCT.zip ~485MB / ~1.5GB unpacked; VRCT_cuda.zip
  ; ~3461MB / ~5757MB unpacked. AMD adds 363 MiB deflated / 975 MiB unpacked
  ; to CPU (ct2-rocm, measured 2026-11). Values below add headroom -- re-measure and
  ; bump them when the packages grow.
  !define REQ_DOWNLOAD_MB_CPU 1024
  !define REQ_EXTRACT_MB_CPU 3072
  !define REQ_DOWNLOAD_MB_GPU 4096
  !define REQ_EXTRACT_MB_GPU 7168
  !define REQ_DOWNLOAD_MB_AMD 1536
  !define REQ_EXTRACT_MB_AMD 4096

  Var /GLOBAL i
  Var /GLOBAL cmder_dl
  Var /GLOBAL cmder_version
  Var /GLOBAL file_name
  Var /GLOBAL dl_retries
  Var /GLOBAL dl_transfer_id
  Var /GLOBAL dl_tick
  Var /GLOBAL dl_percent
  Var /GLOBAL dl_xfersize
  Var /GLOBAL release_revision
  Var /GLOBAL release_repo
  Var /GLOBAL effective_version
  Var /GLOBAL beta_marker_pos
  Var /GLOBAL req_dl_mb
  Var /GLOBAL req_extract_mb
  Var /GLOBAL dl_total
  Var /GLOBAL dl_parallel
  Var /GLOBAL dl_id0
  Var /GLOBAL dl_id1
  Var /GLOBAL dl_id2
  Var /GLOBAL dl_id3
  Var /GLOBAL package_hash_path
  Var /GLOBAL package_hash_id
  Var /GLOBAL package_hash_available
  Var /GLOBAL expected_package_hash
  Var /GLOBAL actual_package_hash
  Call InheritInstalledEdition
  ${If} $SelectedEdition == "gpu"
    StrCpy $file_name "${SOFTWARE_DOWNLOAD_FILENAME_GPU}"
    StrCpy $req_dl_mb ${REQ_DOWNLOAD_MB_GPU}
    StrCpy $req_extract_mb ${REQ_EXTRACT_MB_GPU}
  ${ElseIf} $SelectedEdition == "amd"
    StrCpy $file_name "${SOFTWARE_DOWNLOAD_FILENAME_AMD}"
    StrCpy $req_dl_mb ${REQ_DOWNLOAD_MB_AMD}
    StrCpy $req_extract_mb ${REQ_EXTRACT_MB_AMD}
  ${Else}
    StrCpy $file_name "${SOFTWARE_DOWNLOAD_FILENAME}"
    StrCpy $req_dl_mb ${REQ_DOWNLOAD_MB_CPU}
    StrCpy $req_extract_mb ${REQ_EXTRACT_MB_CPU}
  ${EndIf}

  ; --- Pre-flight: refuse to start if either target volume is too small ---
  ; Each setup's $PLUGINSDIR holds its own download. When it and $INSTDIR are
  ; on the same volume the archive and the extracted tree must fit together.
  ; DriveSpace returns "" on failure -> treat as "unknown" and don't block.
  ${GetRoot} "$PLUGINSDIR" $R0
  ${GetRoot} "$INSTDIR" $R1
  ${DriveSpace} "$R0\" "/D=F /S=M" $R2
  ${DriveSpace} "$R1\" "/D=F /S=M" $R3
  ${IfThen} $R2 == "" ${|} StrCpy $R2 -1 ${|}
  ${IfThen} $R3 == "" ${|} StrCpy $R3 -1 ${|}

  ${If} $R0 == $R1
    IntOp $R4 $req_dl_mb + $req_extract_mb
    ${If} $R2 >= 0
    ${AndIf} $R2 < $R4
      DetailPrint "Aborted: need $R4 MB free on $R0, only $R2 MB available"
      MessageBox MB_OK|MB_ICONSTOP "Not enough free disk space on drive $R0 to install the $SelectedEdition version.$\r$\n$\r$\nRequired: about $R4 MB$\r$\nAvailable: $R2 MB$\r$\n$\r$\nFree up space (or pick an install folder on another drive) and run the installer again." /SD IDOK
      Abort
    ${EndIf}
  ${Else}
    ${If} $R2 >= 0
    ${AndIf} $R2 < $req_dl_mb
      DetailPrint "Aborted: need $req_dl_mb MB free on TEMP drive $R0, only $R2 MB available"
      MessageBox MB_OK|MB_ICONSTOP "Not enough free space on the temporary-files drive $R0 to download the $SelectedEdition package.$\r$\n$\r$\nRequired: about $req_dl_mb MB$\r$\nAvailable: $R2 MB$\r$\n$\r$\nFree up space on $R0 and run the installer again." /SD IDOK
      Abort
    ${EndIf}
    ${If} $R3 >= 0
    ${AndIf} $R3 < $req_extract_mb
      DetailPrint "Aborted: need $req_extract_mb MB free on install drive $R1, only $R3 MB available"
      MessageBox MB_OK|MB_ICONSTOP "Not enough free space on the install drive $R1 for the $SelectedEdition version.$\r$\n$\r$\nRequired: about $req_extract_mb MB$\r$\nAvailable: $R3 MB$\r$\n$\r$\nFree up space (or choose another drive) and run the installer again." /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}

  ; Pin to a specific released version's HF tag (e.g. "/VERSION=3.4.2" -> tag
  ; "v3.4.2", or typed into the release-channel page) when requested for
  ; rollback; otherwise fetch the latest from the selected channel's "main".
  ${If} $TargetVersion != ""
    StrCpy $release_revision "v$TargetVersion"
    StrCpy $effective_version $TargetVersion

    ; Beta versions (e.g. "3.5.0-beta.1") are published to a separate HF repo,
    ; not the production one -- an explicit pinned version routes by its own
    ; string, regardless of which channel radio button is selected, since a
    ; given tag only ever exists in one of the two repos.
    ${StrLoc} $beta_marker_pos $effective_version "-beta" ">"
    ${If} $beta_marker_pos == ""
      ${StrLoc} $beta_marker_pos $effective_version "-rc" ">"
    ${EndIf}
    ${If} $beta_marker_pos == ""
      StrCpy $release_repo "${SOFTWARE_RELEASE_REPO}"
    ${Else}
      StrCpy $release_repo "${SOFTWARE_RELEASE_REPO_BETA}"
    ${EndIf}
  ${Else}
    ; No specific version pinned -- fetch the latest from whichever channel
    ; the user picked on the release-channel page.
    StrCpy $release_revision "main"
    ${If} $SelectedChannel == "beta"
      StrCpy $release_repo "${SOFTWARE_RELEASE_REPO_BETA}"
    ${Else}
      StrCpy $release_repo "${SOFTWARE_RELEASE_REPO}"
    ${EndIf}
  ${EndIf}

  StrCpy $cmder_dl "https://huggingface.co/$release_repo/resolve/$release_revision/$file_name"
  DetailPrint "Got URL : $cmder_dl"

  ; NScurl and curl.exe (libcurl) ignore the Windows proxy setting, which is
  ; where VPN tools in "system proxy" mode point browsers. Without it they
  ; connect directly and fail where Hugging Face is blocked (issue #124).
  ; libcurl does read HTTPS_PROXY, so pass the setting on through it, unless
  ; the user already set a proxy for curl.
  ; ponytail: a PAC script (AutoConfigURL) is not followed; setting HTTPS_PROXY by hand works there.
  ReadEnvStr $0 "HTTPS_PROXY"
  ReadEnvStr $1 "ALL_PROXY"
  ReadRegDWORD $2 HKCU "Software\Microsoft\Windows\CurrentVersion\Internet Settings" "ProxyEnable"
  ${If} "$0$1" == ""
  ${AndIf} $2 == 1
    ReadRegStr $R0 HKCU "Software\Microsoft\Windows\CurrentVersion\Internet Settings" "ProxyServer"
    Call SystemProxyForHttps
    ${If} $R0 != ""
      System::Call 'kernel32::SetEnvironmentVariable(t "HTTPS_PROXY", t R0)'
      DetailPrint "Using the system proxy: $R0"
    ${EndIf}
  ${EndIf}

  ; New releases publish a SHA-256 sidecar next to each package. Download it
  ; before the large archive so a package can be rejected before extraction.
  ; A missing sidecar is treated as a legacy release for backward-compatible
  ; rollback support; other sidecar download failures are fatal.
  StrCpy $package_hash_path "$PLUGINSDIR\$file_name.sha256"
  Delete "$package_hash_path"
  StrCpy $package_hash_available "0"
  DetailPrint "Downloading package checksum..."
  NScurl::http GET "$cmder_dl.sha256" "$package_hash_path" /BACKGROUND /COMPLETETIMEOUT 30s /END
  Pop $package_hash_id
  NScurl::wait /ID $package_hash_id /END
  NScurl::query /ID $package_hash_id "@ERROR@"
  Pop $0
  ${If} $0 == "OK"
    ClearErrors
    FileOpen $0 "$package_hash_path" r
    IfErrors package_hash_file_invalid
    FileRead $0 $expected_package_hash
    IfErrors package_hash_read_invalid
    FileClose $0
    StrLen $1 $expected_package_hash
    ${If} $1 != 64
      Goto package_hash_invalid
    ${EndIf}
    StrCpy $package_hash_available "1"
    DetailPrint "Package checksum downloaded"
    Goto package_hash_ready
  ${EndIf}

  NScurl::query /ID $package_hash_id "@ERRORTYPE@|@ERRORCODE@"
  Pop $1
  ${If} $1 == "HTTP|404"
    DetailPrint "Package checksum is unavailable; using legacy size-only validation"
    Delete "$package_hash_path"
    Goto package_hash_ready
  ${EndIf}
  DetailPrint "Could not download package checksum ($1)"
  Delete "$package_hash_path"
  MessageBox MB_OK|MB_ICONSTOP "Could not download the package checksum. Installation was aborted to protect the integrity of the downloaded package." /SD IDOK
  Abort

  package_hash_file_invalid:
    Delete "$package_hash_path"
    DetailPrint "Package checksum could not be read"
    MessageBox MB_OK|MB_ICONSTOP "The package checksum could not be read. Installation was aborted to protect the integrity of the downloaded package." /SD IDOK
    Abort

  package_hash_read_invalid:
    FileClose $0
    Delete "$package_hash_path"
    DetailPrint "Package checksum could not be read"
    MessageBox MB_OK|MB_ICONSTOP "The package checksum could not be read. Installation was aborted to protect the integrity of the downloaded package." /SD IDOK
    Abort

  package_hash_invalid:
    Delete "$package_hash_path"
    DetailPrint "Package checksum is invalid"
    MessageBox MB_OK|MB_ICONSTOP "The package checksum is invalid. Installation was aborted to protect the integrity of the downloaded package." /SD IDOK
    Abort

  package_hash_ready:

  ; The archive is unpacked with Windows' bundled bsdtar (see below). Bail out
  ; early with a clear message if it is missing rather than downloading GBs
  ; first only to fail at the end. This installer is 32-bit, so $SYSDIR is
  ; WOW64-redirected to SysWOW64 (no tar.exe there) -- disable redirection so
  ; the check and the later call both reach the real System32.
  ${DisableX64FSRedirection}
  ${If} ${FileExists} "$SYSDIR\tar.exe"
    StrCpy $R0 "ok"
  ${Else}
    StrCpy $R0 "missing"
  ${EndIf}
  ${EnableX64FSRedirection}
  ${If} $R0 == "missing"
    DetailPrint "Cannot continue: tar.exe is missing from System32 (requires Windows 10 1803 or later)"
    MessageBox MB_OK|MB_ICONSTOP "This installer needs the tar tool built into Windows 10 version 1803 (April 2018) and later.$\r$\n$\r$\nPlease update Windows, then run the installer again." /SD IDOK
    Abort
  ${EndIf}

  ; Probe the total size so the download can be split into byte ranges.
  ; $SYSDIR\curl.exe shares tar.exe's Windows baseline (checked above); if the
  ; probe fails, $dl_total stays "0" and a single stream is used instead.
  StrCpy $dl_total "0"
  ${DisableX64FSRedirection}
  nsExec::ExecToStack '"$SYSDIR\curl.exe" -sIL --fail --retry 2 -o NUL -w "%header{content-length}" "$cmder_dl"'
  Pop $0
  Pop $1
  ${EnableX64FSRedirection}
  ${If} $0 == 0
    System::Int64Op $1 + 0        ; keep leading digits, drop any trailing CR/LF
    Pop $dl_total
  ${EndIf}

  ; Use the parallel path only when the size is known AND the download volume
  ; can clearly hold the parts + the reassembled archive + the extracted tree
  ; at once (2x archive during "copy /b" + the unpacked size + margin). On a
  ; tighter disk, or if any parallel part fails at runtime, we fall back to a
  ; single stream (1x archive) which the pre-flight check above already sized.
  StrCpy $dl_parallel "0"
  ${If} $dl_total != "0"
    ${GetRoot} "$PLUGINSDIR" $R0
    ${DriveSpace} "$R0\" "/D=F /S=M" $R1
    System::Int64Op $dl_total / 524288      ; = 2 * archive size in MiB
    Pop $R2
    IntOp $R2 $R2 + $req_extract_mb
    IntOp $R2 $R2 + 1024                    ; margin
    ${If} $R1 != ""
    ${AndIf} $R1 > $R2
      StrCpy $dl_parallel "1"
    ${EndIf}
  ${EndIf}

  ; Download + extract is retried as a single unit: a transfer the downloader
  ; reports as OK can still be truncated (the HuggingFace CDN does this on
  ; multi-GB files), which only surfaces when the unpack fails. So on ANY
  ; failure (download error, or an unpack that yields no ${MAINBINARYNAME}.exe)
  ; we wipe the archive and pull a completely fresh copy.
  StrCpy $dl_retries 0
  install_attempt:
    Delete "$PLUGINSDIR\$file_name"
    Delete "$PLUGINSDIR\$file_name.p0"
    Delete "$PLUGINSDIR\$file_name.p1"
    Delete "$PLUGINSDIR\$file_name.p2"
    Delete "$PLUGINSDIR\$file_name.p3"

    ${If} $dl_parallel != "1"
      ; -------- Single connection (size unknown, tight disk, or retry) --------
      DetailPrint "Downloading $file_name..."
      NScurl::http GET "$cmder_dl" "$PLUGINSDIR\$file_name" /INSIST /RESUME /BACKGROUND /END
      Pop $dl_transfer_id
      StrCpy $dl_tick 0
      StrCpy $R4 0
      download_wait:
        Sleep 1000
        NScurl::query /ID $dl_transfer_id "@STATUS@"
        Pop $0
        ${If} $0 == "Complete"
          Goto single_download_done
        ${ElseIf} $0 == "Waiting"
        ${OrIf} $0 == "Running"
          IntOp $R4 $R4 + 1
          IntOp $dl_tick $dl_tick + 1
          ${If} $dl_tick >= 5
            StrCpy $dl_tick 0
            NScurl::query /ID $dl_transfer_id "@PERCENT@"
            Pop $dl_percent
            NScurl::query /ID $dl_transfer_id "@XFERSIZE@"
            Pop $dl_xfersize
            DetailPrint "Downloading $file_name... $dl_xfersize ($dl_percent%)"
          ${EndIf}
          ${If} $R4 >= 3600
            DetailPrint "Download timed out"
            Goto attempt_failed
          ${EndIf}
          Goto download_wait
        ${Else}
          DetailPrint "Download stopped with status $0"
          Goto attempt_failed
        ${EndIf}
      single_download_done:
      NScurl::wait /ID $dl_transfer_id /END
      NScurl::query /ID $dl_transfer_id "@ERROR@"
      Pop $0
      ${If} $0 != "OK"
        DetailPrint "Download failed ($0)"
        Goto attempt_failed
      ${EndIf}
    ${Else}
      ; -------- 4 byte ranges pulled concurrently, then reassembled --------
      ; $R0 = chunk, $R2 = 2*chunk (part2 start), $R3 = 3*chunk (part3 start),
      ; $R1 = scratch (range end), $R4 = watchdog tick. The last range is
      ; open-ended so it always covers the remainder.
      DetailPrint "Downloading $file_name (4 parallel connections)..."
      System::Int64Op $dl_total / 4
      Pop $R0
      System::Int64Op $R0 - 1
      Pop $R1
      NScurl::http GET "$cmder_dl" "$PLUGINSDIR\$file_name.p0" /HEADER "Range: bytes=0-$R1" /INSIST /BACKGROUND /END
      Pop $dl_id0
      System::Int64Op $R0 * 2
      Pop $R2
      System::Int64Op $R2 - 1
      Pop $R1
      NScurl::http GET "$cmder_dl" "$PLUGINSDIR\$file_name.p1" /HEADER "Range: bytes=$R0-$R1" /INSIST /BACKGROUND /END
      Pop $dl_id1
      System::Int64Op $R0 * 3
      Pop $R3
      System::Int64Op $R3 - 1
      Pop $R1
      NScurl::http GET "$cmder_dl" "$PLUGINSDIR\$file_name.p2" /HEADER "Range: bytes=$R2-$R1" /INSIST /BACKGROUND /END
      Pop $dl_id2
      NScurl::http GET "$cmder_dl" "$PLUGINSDIR\$file_name.p3" /HEADER "Range: bytes=$R3-" /INSIST /BACKGROUND /END
      Pop $dl_id3

      StrCpy $dl_tick 0
      StrCpy $R4 0
      par_wait:
        Sleep 1000
        IntOp $R4 $R4 + 1
        NScurl::query /ID $dl_id0 "@STATUS@"
        Pop $1
        NScurl::query /ID $dl_id1 "@STATUS@"
        Pop $2
        NScurl::query /ID $dl_id2 "@STATUS@"
        Pop $3
        NScurl::query /ID $dl_id3 "@STATUS@"
        Pop $4
        ${If} $1 == "Aborted"
        ${OrIf} $2 == "Aborted"
        ${OrIf} $3 == "Aborted"
        ${OrIf} $4 == "Aborted"
          DetailPrint "A download connection was aborted"
          Goto par_failed
        ${EndIf}
        ${If} $R4 > 3600
          DetailPrint "Download timed out"
          Goto par_failed
        ${EndIf}
        IntOp $dl_tick $dl_tick + 1
        ${If} $dl_tick >= 3
          StrCpy $dl_tick 0
          NScurl::query /ID $dl_id0 "@XFERSIZE_B@"
          Pop $5
          NScurl::query /ID $dl_id1 "@XFERSIZE_B@"
          Pop $6
          System::Int64Op $5 + $6
          Pop $5
          NScurl::query /ID $dl_id2 "@XFERSIZE_B@"
          Pop $6
          System::Int64Op $5 + $6
          Pop $5
          NScurl::query /ID $dl_id3 "@XFERSIZE_B@"
          Pop $6
          System::Int64Op $5 + $6
          Pop $5
          System::Int64Op $5 / 1048576
          Pop $7
          System::Int64Op $5 * 100
          Pop $8
          System::Int64Op $8 / $dl_total
          Pop $8
          System::Int64Op $dl_total / 1048576
          Pop $9
          DetailPrint "Downloading $file_name... $7 / $9 MB ($8%)"
        ${EndIf}
        StrCmp "$1$2$3$4" "CompleteCompleteCompleteComplete" par_done 0
        Goto par_wait
      par_done:
      NScurl::query /ID $dl_id0 "@ERROR@"
      Pop $1
      NScurl::query /ID $dl_id1 "@ERROR@"
      Pop $2
      NScurl::query /ID $dl_id2 "@ERROR@"
      Pop $3
      NScurl::query /ID $dl_id3 "@ERROR@"
      Pop $4
      ${If} $1 != "OK"
      ${OrIf} $2 != "OK"
      ${OrIf} $3 != "OK"
      ${OrIf} $4 != "OK"
        DetailPrint "Parallel download failed ($1 / $2 / $3 / $4)"
        Goto par_failed
      ${EndIf}
      DetailPrint "Combining parts..."
      nsExec::ExecToLog 'cmd /c copy /b "$PLUGINSDIR\$file_name.p0"+"$PLUGINSDIR\$file_name.p1"+"$PLUGINSDIR\$file_name.p2"+"$PLUGINSDIR\$file_name.p3" "$PLUGINSDIR\$file_name"'
      Pop $0
      ${If} $0 != 0
        DetailPrint "Could not combine downloaded parts (exit $0)"
        Goto par_failed
      ${EndIf}
      Delete "$PLUGINSDIR\$file_name.p0"
      Delete "$PLUGINSDIR\$file_name.p1"
      Delete "$PLUGINSDIR\$file_name.p2"
      Delete "$PLUGINSDIR\$file_name.p3"
      Goto par_ok
    par_failed:
      ; A parallel part failed (often disk-write pressure from 4 concurrent
      ; writers). Drop to a single connection for the remaining attempts.
      DetailPrint "Retrying with a single connection..."
      StrCpy $dl_parallel "0"
      Goto attempt_failed
    par_ok:
    ${EndIf}

    ${If} $package_hash_available == "1"
      NScurl::sha256 -file "$PLUGINSDIR\$file_name"
      Pop $actual_package_hash
      ${If} $actual_package_hash != $expected_package_hash
        DetailPrint "Package SHA-256 mismatch"
        Delete "$PLUGINSDIR\$file_name"
        Delete "$package_hash_path"
        MessageBox MB_OK|MB_ICONSTOP "The downloaded package failed SHA-256 verification. Installation was aborted." /SD IDOK
        Abort
      ${EndIf}
      DetailPrint "Package SHA-256 verified"
    ${EndIf}
    Delete "$package_hash_path"

    ; Claim staging under the same lock that guards publication and removal.
    ; Its marker identifies this root until the live package takes over.
    Call CheckInstallProcesses
    Call LockRegistration
    Call CheckInstallAncestors
    !insertmacro RecheckStopped "-PreserveDictionary" ""
    !insertmacro PackageTransaction Prepare
    Call UnlockRegistration
    DetailPrint "Extracting $file_name ..."
    ; NSIS unzip plugins (nsisunz, and Nsis7z regardless of its embedded 7-Zip
    ; version) use 32-bit file I/O in their glue code and silently fail on
    ; multi-GB archives -- that is what broke the GPU install. Shell out to
    ; Windows' bundled bsdtar instead: a real 64-bit process that reads Zip64
    ; and returns a usable exit code. Verified on VRCT_cuda.zip (Zip64, 4985
    ; entries, ~5.8GB unpacked). -v prints each file as it is written so the
    ; details view scrolls during extraction instead of sitting on
    ; "Extracting ..." until done.
    ${DisableX64FSRedirection}
    nsExec::ExecToLog '"$SYSDIR\tar.exe" -xvf "$PLUGINSDIR\$file_name" -C "$INSTDIR\.vrct-update\new"'
    Pop $0
    ${EnableX64FSRedirection}
    ${If} $0 == 0
    ${AndIf} ${FileExists} "$INSTDIR\.vrct-update\new\${MAINBINARYNAME}.exe"
    ${AndIf} ${FileExists} "$INSTDIR\.vrct-update\new\VRCT-sidecar.exe"
    ${AndIf} ${FileExists} "$INSTDIR\.vrct-update\new\_internal\*.*"
      Goto install_ready
    ${EndIf}
    DetailPrint "Incomplete package or extraction error (tar exit $0)"

  attempt_failed:
    IntOp $dl_retries $dl_retries + 1
    ${If} $dl_retries < 3
      DetailPrint "Retrying download + unpack ($dl_retries/3)..."
      Goto install_attempt
    ${EndIf}
    ; Keep the last (bad) archive instead of deleting it, so the failure can
    ; be diagnosed from %TEMP%.
    Var /GLOBAL archive_diagnostic
    StrCpy $archive_diagnostic ""
    ${If} ${FileExists} "$PLUGINSDIR\$file_name"
      ClearErrors
      GetTempFileName $0 "$TEMP"
      ${IfNot} ${Errors}
        System::Call 'kernel32::MoveFileExW(w "$PLUGINSDIR\$file_name", w r0, i 1) i.r1'
        ${If} $1 != 0
          StrCpy $archive_diagnostic "$\r$\n$\r$\nThe last download was kept for troubleshooting at:$\r$\n$0"
          DetailPrint "Giving up after 3 attempts; kept archive at $0"
        ${Else}
          Delete "$0"
        ${EndIf}
      ${EndIf}
    ${EndIf}
    Call RecoverPackage
    MessageBox MB_OK|MB_ICONSTOP "Could not download and unpack $file_name after 3 attempts.$\r$\n$\r$\nYour connection may be unstable or the disk may be full.$archive_diagnostic$\r$\n$\r$\nPlease try again later." /SD IDOK
    Abort

  install_ready:
  Call CheckInstallProcesses
  ; All writes go into the new tree. Renaming directory entries during
  ; commit preserves files shared with other installations by hard links.
  SetOutPath "$INSTDIR\.vrct-update\new"
  {{#each resources}}
    {{#unless this.[0]}}
      File "/oname={{this.[1]}}" "{{@key}}"
      ${If} ${FileExists} "$OUTDIR\_internal\llama\llama-server.exe"
        ClearErrors
        CopyFiles /SILENT "$OUTDIR\\{{this.[1]}}" "$OUTDIR\_internal\llama"
        IfErrors 0 +2
          Abort "Could not install {{this.[1]}} for llama-server.exe."
      ${EndIf}
    {{/unless}}
  {{/each}}
  ClearErrors
  WriteUninstaller "$OUTDIR\uninstall.exe"
  IfErrors 0 +2
    Abort "Could not stage the uninstaller."
  SetOutPath "$INSTDIR"
  Delete "$PLUGINSDIR\$file_name"
  Push "_internal"
  Call PreserveDictionary
  Push "_internal.old"
  Call PreserveDictionary

  Call LockRegistration
  Call MatchNsisRegistration
  ${IfThen} $RegistrationState == "error" ${|} Abort "Could not verify the VRCT registration." ${|}
  !insertmacro RecheckStopped "-PreserveDictionary" ""
  !insertmacro PackageTransaction Commit
  ClearErrors
  RMDir /r "$INSTDIR\_internal.old"
  IfFileExists "$INSTDIR\_internal.old\." 0 +2
    Abort "Could not remove the old runtime."

  Call WriteInstallerLanguage
  Call WriteOwnedRegistration
  Call UnlockRegistration
  ReadINIStr $SavedMenuFolder "$INSTDIR\vrct-maintenance.ini" "Maintenance" "StartMenu"

  ${If} $AppStartMenuFolder == ""
    StrCpy $AppStartMenuFolder $SavedMenuFolder
    ${IfThen} $AppStartMenuFolder == "" ${|} StrCpy $AppStartMenuFolder "${PRODUCTNAME}" ${|}
  ${EndIf}
  !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
    Call CreateStartMenuShortcut
  !insertmacro MUI_STARTMENU_WRITE_END
  Call SaveMaintenanceSettings
  ${If} ${Silent}
  ${OrIf} $PassiveMode == 1
    Call CreateDesktopShortcut
  ${EndIf}
  ${IfThen} $PassiveMode == 1 ${|} SetAutoClose true ${|}
SectionEnd

Function WriteOwnedRegistration
  ${IfThen} $RegistrationState == "foreign" ${|} Return ${|}
  ClearErrors
  ${If} $RegistrationState == "stale"
    ; The old owner is gone. Retire its conflicting fields before starting
    ; a new claim, which may itself be interrupted after any registry call.
    DeleteRegKey SHCTX "${UNINSTKEY}"
    DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "PendingRegistration"
    ClearErrors
    Call MatchNsisRegistration
    ${IfThen} $RegistrationState != "empty" ${|} Abort "Could not retire the stale registration." ${|}
  ${EndIf}
  ${If} $RegistrationState == "empty"
    WriteRegStr SHCTX "${MANUPRODUCTKEY}" "PendingRegistration" $INSTDIR
    IfErrors registration_failed
    StrCpy $RegistrationPending 1
  ${EndIf}
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" $INSTDIR
  IfErrors registration_failed
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "Installer Language" $LANGUAGE

  !if "${INSTALLMODE}" == "both"
    ; Save install mode to be selected by default for the next installation such as updating
    ; or when uninstalling
    WriteRegStr SHCTX "${UNINSTKEY}" $MultiUser.InstallMode 1
  !endif

  ; Save current MAINBINARYNAME for future updates from v2 updater
  WriteRegStr SHCTX "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"

  ; Registry information for add/remove programs
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"
  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoModify" "1"
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoRepair" "1"
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" "${ESTIMATEDSIZE}"
  IfErrors registration_failed
  ${If} $RegistrationPending == 1
    DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "PendingRegistration"
    IfErrors registration_failed
  ${EndIf}
  Return
  registration_failed:
    Abort "Could not write the VRCT registration."
FunctionEnd

Function SaveMaintenanceSettings
  ; Publish a new file rather than modifying a possibly hard-linked INI.
  ClearErrors
  GetTempFileName $0 "$INSTDIR"
  IfErrors failed
  FileOpen $1 "$0" w
  IfErrors failed
  FileWriteUTF16LE /BOM $1 "[Maintenance]$\r$\nLanguage=$LANGUAGE$\r$\nStartMenu=$SavedMenuFolder$\r$\n"
  FileClose $1
  IfErrors failed
  System::Call 'kernel32::MoveFileExW(w r0, w "$INSTDIR\vrct-maintenance.ini", i 9) i.r1'
  StrCmp $1 0 failed
  Return
  failed:
    Delete "$0"
    Abort "Could not save maintenance settings."
FunctionEnd

Function .onInstSuccess
  ; Check for `/R` flag only in silent and passive installers because
  ; GUI installer has a toggle for the user to (re)start the app
  IfSilent check_r_flag 0
  ${IfThen} $PassiveMode == 1 ${|} Goto check_r_flag ${|}
  Goto run_done
  check_r_flag:
    ${GetOptions} $CMDLINE "/R" $R0
    IfErrors run_done 0
      ${GetOptions} $CMDLINE "/ARGS" $R0
      Call CheckSelectedDirectory
      nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "$R0"
  run_done:
FunctionEnd

Function .onGUIEnd
  Call ReleaseInstallDirectory
FunctionEnd
Function .onInstFailed
  Call UnlockRegistration
  Call ReleaseInstallDirectory
FunctionEnd

Function un.onInit
  !insertmacro SetContext
  ${GetOptions} $CMDLINE "/P" $PassiveMode
  IfErrors +2 0
    StrCpy $PassiveMode 1

  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_UNINIT
  !endif
  Call un.PinInstallDirectory

  ; Maintenance starts before setup saves its new language in the registry.
  !insertmacro ReadUiLanguageOption
  ${If} $0 == ""
    ReadINIStr $0 "$INSTDIR\vrct-maintenance.ini" "Maintenance" "Language"
    ${If} $0 == ""
      Call un.MatchNsisRegistration
      ${If} $MatchesInstallDirectory == 1
        ReadRegStr $0 HKCU "${MANUPRODUCTKEY}" "Installer Language"
      ${EndIf}
    ${EndIf}
    ${IfThen} $0 != "" ${|} StrCpy $LANGUAGE $0 ${|}
  ${EndIf}
FunctionEnd

Function un.SkipIfPassive
  ${IfThen} $PassiveMode == 1 ${|} Abort ${|}
FunctionEnd

; From https://stackoverflow.com/a/42816728/16993372
!macro UnpinShortcut shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_StartMenuPin} ${IID_IStartMenuPinnedList} r0 ""
  ${If} $0 P<> 0
      System::Call 'SHELL32::SHCreateItemFromParsingName(ws, p0, g "${IID_IShellItem}", *p0r1)' "${shortcut}"
      ${If} $1 P<> 0
          ${IStartMenuPinnedList::RemoveFromList} $0 '(r1)'
          ${IUnknown::Release} $1 ""
      ${EndIf}
      ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

!macro ShortcutTargetFunction prefix
Function ${prefix}MatchShortcutTarget
  Exch $0
  StrCpy $MatchesInstallDirectory 0
  ; The desktop and Start Menu links can belong to different installations
  ; (for example, when a later setup creates just the Start Menu link).
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r1 ""
  ${If} $1 P<> 0
    ${IUnknown::QueryInterface} $1 '("${IID_IPersistFile}",.r2)'
    ${If} $2 P<> 0
      ${IPersistFile::Load} $2 '(r0,${STGM_READ}).r3'
      ${If} $3 == 0
        ${IShellLink::GetPath} $1 '(.r4,${NSIS_MAX_STRLEN},0,0).r3'
      ${EndIf}
      ${IUnknown::Release} $2 ""
      ${If} $3 == 0
        ${GetFileName} "$4" $3
        System::Call 'kernel32::CompareStringOrdinal(w r3, i -1, w "${MAINBINARYNAME}.exe", i -1, i 0) i.r3'
        ${If} $3 == 2
          ${GetParent} "$4" $RegisteredDirectory
          Call ${prefix}MatchMaintenanceDirectory
        ${EndIf}
      ${EndIf}
    ${EndIf}
    ${IUnknown::Release} $1 ""
  ${EndIf}
  Pop $0
FunctionEnd
!macroend
!insertmacro ShortcutTargetFunction ""
!insertmacro ShortcutTargetFunction "un."

!macro RemoveShortcutFunction prefix
Function ${prefix}RemoveOwnedShortcut
  Pop $4
  Push $4
  Push $4
  Call ${prefix}MatchShortcutTarget
  Pop $4
  ${If} $MatchesInstallDirectory == 1
    !insertmacro UnpinShortcut "$4"
    ClearErrors
    Delete "$4"
    IfErrors 0 +2
      Abort "Could not remove the shortcut $4."
  ${EndIf}
FunctionEnd

!macroend
!insertmacro RemoveShortcutFunction ""
!insertmacro RemoveShortcutFunction "un."

Function un.onInstFailed
  Call un.UnlockRegistration
  Call un.ReleaseInstallDirectory
FunctionEnd

!macro RemoveInstalled command relative
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\${relative}") i.r0 ?e'
  Pop $1
  ${If} $0 != -1
    ClearErrors
    !if "${command}" == "RMDir"
      RMDir /r "$INSTDIR\${relative}"
    !else
      Delete "$INSTDIR\${relative}"
    !endif
    IfErrors 0 +2
      Abort "Could not remove $INSTDIR\${relative}. Close applications using it and retry."
  ${ElseIf} $1 != 2
  ${AndIf} $1 != 3
    Abort "Could not inspect $INSTDIR\${relative} (Windows error $1)."
  ${EndIf}
!macroend

Section Uninstall
  !insertmacro CheckIfAppIsRunning "" "un."
  Call un.LockRegistration
  !insertmacro RecheckStopped "" "un."
  ${If} ${FileExists} "$INSTDIR\.vrct-update\."
    !insertmacro PackageTransaction Recover
  ${EndIf}
  Call un.MatchNsisRegistration
  ${IfThen} $RegistrationState == "error" ${|} Abort "Could not verify the VRCT registration." ${|}

  ; Older portable copies may lack the local ownership record. Publish it
  ; before removing either executable, including on an interrupted uninstall.
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\vrct-maintenance.ini", i 0, i 7, p 0, i 4, i 0x80, p 0) p.r0'
  ${IfThen} $0 P= -1 ${|} Abort "Could not preserve the local installation record." ${|}
  System::Call 'kernel32::CloseHandle(p r0)'
  ; Keep the registration and uninstaller available if any removal fails.
  !insertmacro RemoveInstalled Delete "${MAINBINARYNAME}.exe"
  {{#each resources}}
    {{#unless this.[0]}}
      !insertmacro RemoveInstalled Delete "{{this.[1]}}"
    {{/unless}}
  {{/each}}
  {{#each binaries}}
    !insertmacro RemoveInstalled Delete "{{this}}"
  {{/each}}
  ${If} $DeleteAppDataCheckboxState == 1
    !insertmacro RemoveInstalled Delete "config.json"
    !insertmacro RemoveInstalled Delete "process.log"
    !insertmacro RemoveInstalled Delete "error.log"
    !insertmacro RemoveInstalled Delete "crash_trace.log"
    !insertmacro RemoveInstalled Delete "freeze_trace.log"
    !insertmacro RemoveInstalled Delete "telemetry_state.json"
    !insertmacro RemoveInstalled RMDir "logs"
    !insertmacro RemoveInstalled RMDir "weights"
    !insertmacro RemoveInstalled RMDir "ime"
  ${EndIf}
  !insertmacro RemoveInstalled Delete "installer_language.txt"
  !insertmacro RemoveInstalled Delete "update.exe"
  !insertmacro RemoveInstalled RMDir "_internal"
  !insertmacro RemoveInstalled RMDir "_internal.old"

  ReadINIStr $AppStartMenuFolder "$INSTDIR\vrct-maintenance.ini" "Maintenance" "StartMenu"
  ${If} $AppStartMenuFolder == ""
    !insertmacro MUI_STARTMENU_GETFOLDER Application $AppStartMenuFolder
  ${EndIf}
  Push "$SMPROGRAMS\$AppStartMenuFolder\${MAINBINARYNAME}.lnk"
  Call un.RemoveOwnedShortcut
  ${IfThen} $MatchesInstallDirectory == 1 ${|} RMDir "$SMPROGRAMS\$AppStartMenuFolder" ${|}
  Push "$DESKTOP\${MAINBINARYNAME}.lnk"
  Call un.RemoveOwnedShortcut
  !insertmacro PackageTransaction FinishUninstall
  !insertmacro RemoveInstalled Delete "uninstall.exe"
  ${If} $RegistrationState == "owned"
    DeleteRegKey SHCTX "${UNINSTKEY}"
    DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "PendingRegistration"
    DeleteRegValue SHCTX "${MANUPRODUCTKEY}" ""
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" "Installer Language"
  ${EndIf}
  Call un.UnlockRegistration
  Call un.ReleaseInstallDirectory
  RMDir "$INSTDIR"

  ${IfThen} $PassiveMode == 1 ${|} SetAutoClose true ${|}
SectionEnd

Function RestorePreviousInstallLocation
  ; The in-app updater saves setup beside the running app and supplies both
  ; flags. Use that copy as the default when no explicit /D= was supplied.
  ${GetOptions} $CMDLINE "/EDITION=" $4
  ${IfNot} ${Errors}
    ${GetOptions} $CMDLINE "/CHANNEL=" $4
    ${IfNot} ${Errors}
      ${If} ${FileExists} "$EXEDIR\${MAINBINARYNAME}.exe"
      ${OrIf} ${FileExists} "$EXEDIR\VRCT-sidecar.exe"
        StrCpy $INSTDIR "$EXEDIR"
        Return
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ReadRegStr $4 SHCTX "${MANUPRODUCTKEY}" ""
  ${If} $4 != ""
    ; A stale default value alone cannot redirect an unattended install.
    Push $INSTDIR
    StrCpy $INSTDIR $4
    Call MatchNsisRegistration
    Pop $4
    ${IfThen} $MatchesInstallDirectory != 1 ${|} StrCpy $INSTDIR $4 ${|}
  ${EndIf}
FunctionEnd

Function SkipIfPassive
  ${IfThen} $PassiveMode == 1  ${|} Abort ${|}
FunctionEnd

!macro SetLnkAppUserModelId shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READWRITE})'
      ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r2)'
      ${If} $2 P<> 0
        System::Call 'Oleaut32::SysAllocString(w "${BUNDLEID}") i.r3'
        System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'
        System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_BSTR},,&i4 $3)p.r5'
        ${IPropertyStore::SetValue} $2 '($4,$5)'

        System::Call 'Oleaut32::SysFreeString($3)'
        System::Free $4
        System::Free $5
        ${IPropertyStore::Commit} $2 ""
        ${IUnknown::Release} $2 ""
        ${IPersistFile::Save} $1 '("${shortcut}",1)'
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

Var DestinationShortcut
Function CreateOwnedShortcut
  ${GetOptions} $CMDLINE "/NS" $0
  ${IfNot} ${Errors}
    Return
  ${EndIf}
  Call CheckSelectedDirectory
  ${If} ${FileExists} "$DestinationShortcut"
    Return
  ${EndIf}
  ${GetParent} "$DestinationShortcut" $0
  CreateDirectory "$0"
  InitPluginsDir
  ClearErrors
  CreateShortcut "$PLUGINSDIR\vrct-shortcut.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  ${IfThen} ${Errors} ${|} Return ${|}
  !insertmacro SetLnkAppUserModelId "$PLUGINSDIR\vrct-shortcut.lnk"
  ; Publish without overwriting a link another setup created in the meantime.
  System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\vrct-shortcut.lnk", w "$DestinationShortcut", i 1) i.r0'
FunctionEnd
Function CreateDesktopShortcut
  StrCpy $DestinationShortcut "$DESKTOP\${MAINBINARYNAME}.lnk"
  Call CreateOwnedShortcut
FunctionEnd

Function CreateStartMenuShortcut
  Call LockRegistration
  StrCpy $DestinationShortcut "$SMPROGRAMS\$AppStartMenuFolder\${MAINBINARYNAME}.lnk"
  Call CreateOwnedShortcut
  Push $DestinationShortcut
  Call MatchShortcutTarget
  ${If} $MatchesInstallDirectory == 1
    ${If} $SavedMenuFolder != ""
    ${AndIf} $SavedMenuFolder != $AppStartMenuFolder
      Push "$SMPROGRAMS\$SavedMenuFolder\${MAINBINARYNAME}.lnk"
      Call RemoveOwnedShortcut
      ${IfThen} $MatchesInstallDirectory == 1 ${|} RMDir "$SMPROGRAMS\$SavedMenuFolder" ${|}
    ${EndIf}
    StrCpy $SavedMenuFolder $AppStartMenuFolder
  ${EndIf}
  Call UnlockRegistration
FunctionEnd
