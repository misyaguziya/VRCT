; Included after MUI_LANGUAGE. The active NSIS language table also supplies
; the exact locale consumed by VRCT's desktop and VR views.
LangString AppLocale ${LANG_ENGLISH} "en"
LangString AppLocale ${LANG_JAPANESE} "ja"
LangString AppLocale ${LANG_KOREAN} "ko"
LangString AppLocale ${LANG_TRADCHINESE} "zh-Hant"
LangString AppLocale ${LANG_SIMPCHINESE} "zh-Hans"

LangString VrctOlderVersionInstalled ${LANG_ENGLISH} "An older version of VRCT is installed on your system."
LangString VrctOlderVersionInstalled ${LANG_JAPANESE} "お使いのシステムには、古いバージョンの VRCT がインストールされています。"
LangString VrctOlderVersionInstalled ${LANG_KOREAN} "시스템에 VRCT의 이전 버전이 설치되어 있습니다."
LangString VrctOlderVersionInstalled ${LANG_TRADCHINESE} "你的系統已經安裝舊版的 VRCT。"
LangString VrctOlderVersionInstalled ${LANG_SIMPCHINESE} "系统中已安装旧版本的 VRCT。"

LangString VrctUnknownVersionInstalled ${LANG_ENGLISH} "An unknown version of VRCT is installed on your system."
LangString VrctUnknownVersionInstalled ${LANG_JAPANESE} "お使いのシステムには、バージョン不明の VRCT がインストールされています。"
LangString VrctUnknownVersionInstalled ${LANG_KOREAN} "시스템에 버전을 확인할 수 없는 VRCT가 설치되어 있습니다."
LangString VrctUnknownVersionInstalled ${LANG_TRADCHINESE} "你的系統已經安裝版本不明的 VRCT。"
LangString VrctUnknownVersionInstalled ${LANG_SIMPCHINESE} "系统中已安装版本未知的 VRCT。"

; The rest of Tauri's olderOrUnknownVersionInstalled message, including spacing.
LangString VrctMaintenanceInstructions ${LANG_ENGLISH} " It's recommended that you uninstall the current version before installing. Select the operation you want to perform and click Next to continue."
LangString VrctMaintenanceInstructions ${LANG_JAPANESE} "インストールする前に、現在のバージョンをアンインストールすることをお勧めします。実行したい操作を選択し、「次へ」をクリックして続行します。"
LangString VrctMaintenanceInstructions ${LANG_KOREAN} " 설치하기 전에 현재 버전을 제거하는 것이 좋습니다. 수행하려는 작업을 선택하고 다음을 클릭하여 계속합니다."
LangString VrctMaintenanceInstructions ${LANG_TRADCHINESE} "建議你先解除安裝現在的版本後再進行安裝。選擇你想要進行的操作後再進行下一步。"
LangString VrctMaintenanceInstructions ${LANG_SIMPCHINESE} "推荐先卸载当前版本后再进行安装。选择你想要执行的操作后点击下一步以继续。"

; On return $0 contains the recognized locale or an empty string.
!macro ReadUiLanguageOption
  ${GetOptions} $CMDLINE "/UILANG=" $0
  ClearErrors
  ${If} $0 == "en"
    StrCpy $LANGUAGE ${LANG_ENGLISH}
  ${ElseIf} $0 == "ja"
    StrCpy $LANGUAGE ${LANG_JAPANESE}
  ${ElseIf} $0 == "ko"
    StrCpy $LANGUAGE ${LANG_KOREAN}
  ${ElseIf} $0 == "zh-Hant"
    StrCpy $LANGUAGE ${LANG_TRADCHINESE}
  ${ElseIf} $0 == "zh-Hans"
    StrCpy $LANGUAGE ${LANG_SIMPCHINESE}
  ${Else}
    StrCpy $0 ""
  ${EndIf}
!macroend

Var WriteUiLanguage
Function SelectInstallerLanguage
  ReadINIStr $0 "$INSTDIR\vrct-maintenance.ini" "Maintenance" "Language"
  ${If} $0 == ""
    Call MatchNsisRegistration
    ${If} $MatchesInstallDirectory == 1
      ReadRegStr $0 HKCU "${MANUPRODUCTKEY}" "Installer Language"
    ${EndIf}
  ${EndIf}
  ${If} $0 != ""
    StrCpy $LANGUAGE $0
  ${EndIf}
  !insertmacro ReadUiLanguageOption
  ; An unattended update without a language selection keeps the app setting.
  StrCpy $WriteUiLanguage 0
  ${IfThen} $0 != "" ${|} StrCpy $WriteUiLanguage 1 ${|}
  !if "${DISPLAYLANGUAGESELECTOR}" == "true"
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode != 1
    ${AndIf} $0 == ""
      LangDLL::LangDialog "Installer Language" "Please select a language." A ${MUI_LANGDLL_LANGUAGES} ""
      Pop $LANGUAGE
      ${If} $LANGUAGE == "cancel"
        Abort
      ${EndIf}
      StrCpy $WriteUiLanguage 1
    ${EndIf}
  !endif
FunctionEnd

Function WriteInstallerLanguage
  ${If} $WriteUiLanguage == 1
    ClearErrors
    GetTempFileName $1 "$INSTDIR"
    IfErrors language_write_failed
    FileOpen $0 "$1" w
    IfErrors language_temp_failed
    FileWrite $0 "$(AppLocale)"
    FileClose $0
    IfErrors language_temp_failed
    System::Call 'kernel32::MoveFileExW(w r1, w "$INSTDIR\installer_language.txt", i 9) i.r0'
    StrCmp $0 0 language_temp_failed
  ${EndIf}
  Return
  language_temp_failed:
    Delete "$1"
  language_write_failed:
    Abort "Could not save the UI language to $INSTDIR\installer_language.txt"
FunctionEnd
