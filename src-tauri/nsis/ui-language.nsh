; Included after MUI_LANGUAGE. The active NSIS language table also supplies
; the exact locale consumed by VRCT's desktop and VR views.
LangString AppLocale ${LANG_ENGLISH} "en"
LangString AppLocale ${LANG_JAPANESE} "ja"
LangString AppLocale ${LANG_KOREAN} "ko"
LangString AppLocale ${LANG_TRADCHINESE} "zh-Hant"
LangString AppLocale ${LANG_SIMPCHINESE} "zh-Hans"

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
