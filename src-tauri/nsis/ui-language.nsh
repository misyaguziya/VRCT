; Included after MUI_LANGUAGE. The active NSIS language table also supplies
; the exact locale consumed by VRCT's desktop and VR views.
!macro EditionStrings lang locale title description cpu nvidia amd
  LangString AppLocale ${lang} "${locale}"
  LangString EditionTitle ${lang} "${title}"
  LangString EditionDescription ${lang} "${description}"
  LangString EditionCpu ${lang} "${cpu}"
  LangString EditionNvidia ${lang} "${nvidia}"
  LangString EditionAmd ${lang} "${amd}"
!macroend
!insertmacro EditionStrings ${LANG_ENGLISH} "en" "Initial settings" "Choose the edition to install. You can change it later by reinstalling." \
  "CPU version (smaller download, works on any PC)" "NVIDIA GPU version (larger download, faster recognition)" \
  "AMD GPU version (Radeon RX 7000 / 9000 or Ryzen AI 300 series, requires a recent AMD driver)"
!insertmacro EditionStrings ${LANG_JAPANESE} "ja" "初期設定" "インストールするエディションを選んでください。再インストールで変更できます。" \
  "CPU 版（ダウンロードサイズが小さく、どの PC でも使用できます）" "NVIDIA GPU 版（ダウンロードサイズは大きく、音声認識が高速です）" \
  "AMD GPU 版（Radeon RX 7000 / 9000 または Ryzen AI 300 シリーズ向け。新しい AMD ドライバーが必要です）"
!insertmacro EditionStrings ${LANG_KOREAN} "ko" "초기 설정" "설치할 버전을 선택하세요. 나중에 다시 설치하여 변경할 수 있습니다." \
  "CPU 버전 (다운로드 용량이 작으며 모든 PC에서 사용 가능)" "NVIDIA GPU 버전 (다운로드 용량이 크며 음성 인식 속도가 빠름)" \
  "AMD GPU 버전 (Radeon RX 7000 / 9000 또는 Ryzen AI 300 시리즈용, 최신 AMD 드라이버 필요)"
!insertmacro EditionStrings ${LANG_TRADCHINESE} "zh-Hant" "初始設定" "請選擇要安裝的版本。日後可重新安裝以變更版本。" \
  "CPU 版（下載較小，適用於所有電腦）" "NVIDIA GPU 版（下載較大，語音辨識較快）" \
  "AMD GPU 版（適用於 Radeon RX 7000 / 9000 或 Ryzen AI 300 系列，需要較新的 AMD 驅動程式）"
!insertmacro EditionStrings ${LANG_SIMPCHINESE} "zh-Hans" "初始设置" "请选择要安装的版本。以后可以通过重新安装更改版本。" \
  "CPU 版（下载较小，适用于所有电脑）" "NVIDIA GPU 版（下载较大，语音识别更快）" \
  "AMD GPU 版（适用于 Radeon RX 7000 / 9000 或 Ryzen AI 300 系列，需要较新的 AMD 驱动程序）"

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
