Var RegistrationMutex
Var RegistrationState
!define /math REG_STRING_BYTES ${NSIS_MAX_STRLEN} * 2

!macro CheckMissingRegistrationFile path
  System::Call 'kernel32::GetFileAttributesW(w "${path}") i.r1 ?e'
  Pop $2
  ${If} $1 != -1
    StrCpy $RegistrationState "foreign"
    Goto inspected
  ${EndIf}
  StrCmp $2 2 +2 ; ERROR_FILE_NOT_FOUND
    StrCmp $2 3 0 inspected ; ERROR_PATH_NOT_FOUND
!macroend

!macro RegistrationFunctions prefix
Function ${prefix}LockRegistration
  ReadEnvStr $0 USERDOMAIN
  ReadEnvStr $1 USERNAME
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Global\${BUNDLEID}.NSIS.registration.$0.$1") p.r0'
  ${IfThen} $0 P= 0 ${|} Abort "Could not open the installation registration lock." ${|}
  StrCpy $RegistrationMutex $0
  System::Call 'kernel32::WaitForSingleObject(p r0, i -1) i.r1'
  ${If} $1 != 0
  ${AndIf} $1 != 128 ; WAIT_ABANDONED
    System::Call 'kernel32::CloseHandle(p r0)'
    StrCpy $RegistrationMutex ""
    Abort "Could not acquire the installation registration lock."
  ${EndIf}
FunctionEnd

Function ${prefix}UnlockRegistration
  ${If} $RegistrationMutex != ""
    System::Call 'kernel32::ReleaseMutex(p $RegistrationMutex)'
    System::Call 'kernel32::CloseHandle(p $RegistrationMutex)'
    StrCpy $RegistrationMutex ""
  ${EndIf}
FunctionEnd

; Unlike ReadRegStr/EnumRegValue, these calls distinguish absence from
; access denied, incorrect types and values too long for an NSIS string.
Function ${prefix}MatchNsisRegistration
  System::Store S
  StrCpy $MatchesInstallDirectory 0
  StrCpy $RegistrationState "error"
  StrCpy $0 0x80000001 ; HKCU
  !if "${INSTALLMODE}" == "perMachine"
    StrCpy $0 0x80000002
  !else if "${INSTALLMODE}" == "both"
    ${IfThen} $MultiUser.InstallMode == "AllUsers" ${|} StrCpy $0 0x80000002 ${|}
  !endif
  !if "${ARCH}" == "x64"
    StrCpy $1 0x101 ; KEY_QUERY_VALUE | KEY_WOW64_64KEY
    StrCpy $2 0x10002 ; RRF_SUBKEY_WOW6464KEY | RRF_RT_REG_SZ
  !else if "${ARCH}" == "arm64"
    StrCpy $1 0x101
    StrCpy $2 0x10002
  !else
    StrCpy $1 0x201
    StrCpy $2 0x20002
  !endif
  System::Call 'advapi32::RegGetValueW(p r0, w "${MANUPRODUCTKEY}", p 0, i r2, p 0, w .r5, *i ${REG_STRING_BYTES}) i.r6'
  StrCmp $6 0 product_read
  StrCmp $6 2 0 inspected
    StrCpy $5 ""
  product_read:
  System::Call 'advapi32::RegOpenKeyExW(p r0, w "${UNINSTKEY}", i 0, i r1, *p .r3) i.r6'
  ${If} $6 == 2
    StrCpy $RegistrationState "empty"
    Goto inspected
  ${EndIf}
  StrCmp $6 0 0 inspected
  System::Call 'advapi32::RegGetValueW(p r3, p 0, w "UninstallString", i 2, p 0, w .r4, *i ${REG_STRING_BYTES}) i.r6'
  System::Call 'advapi32::RegGetValueW(p r3, p 0, w "InstallLocation", i 2, p 0, w .r7, *i ${REG_STRING_BYTES}) i.r8'
  System::Call 'advapi32::RegCloseKey(p r3)'
  StrCmp $6 0 0 inspected
  StrCmp $8 0 +2
    StrCmp $8 2 0 inspected ; legacy setup omitted InstallLocation
  StrCpy $2 $4 1
  ${If} $2 == '"'
    StrCpy $2 $4 1 -1
    StrCmp $2 '"' 0 inspected
    StrCpy $4 $4 -1 1
  ${EndIf}
  ${GetFileName} "$4" $1
  System::Call 'kernel32::CompareStringOrdinal(w r1, i -1, w "uninstall.exe", i -1, i 1) i.r2'
  StrCmp $2 2 0 inspected
  ${GetParent} "$4" $9
  StrCpy $RegisteredDirectory $9
  Call ${prefix}MatchMaintenanceDirectory
  ${If} $MatchesInstallDirectory == 1
    StrCpy $RegisteredDirectory $5
    Call ${prefix}MatchMaintenanceDirectory
    ${If} $MatchesInstallDirectory == 1
    ${AndIf} $8 == 0
      StrCpy $RegisteredDirectory $7
      Call ${prefix}MatchMaintenanceDirectory
    ${EndIf}
    ${IfThen} $MatchesInstallDirectory == 1 ${|} StrCpy $RegistrationState "owned" ${|}
    Goto inspected
  ${EndIf}

  ; A moved installation or a directory containing only user settings can
  ; relinquish the entry. Keep it if any installed or backed-up payload
  ; remains, or a filesystem query did not definitely report absence.
  StrCpy $2 $9 2 1
  StrCmp $2 ":\" 0 inspected
  !insertmacro CheckMissingRegistrationFile "$4"
  !insertmacro CheckMissingRegistrationFile "$9\${MAINBINARYNAME}.exe"
  !insertmacro CheckMissingRegistrationFile "$9\VRCT-sidecar.exe"
  !insertmacro CheckMissingRegistrationFile "$9\_internal"
  !insertmacro CheckMissingRegistrationFile "$9\_internal.old"
  !insertmacro CheckMissingRegistrationFile "$9\.vrct-update"
  ${If} $5 != ""
    System::Call 'kernel32::CompareStringOrdinal(w r5, i -1, w r9, i -1, i 0) i.r2'
    StrCmp $2 2 0 inspected
  ${EndIf}
  ${If} $8 == 0
    StrCpy $2 $7 1
    ${If} $2 == '"'
      StrCpy $2 $7 1 -1
      StrCmp $2 '"' 0 inspected
      StrCpy $7 $7 -1 1
    ${EndIf}
    System::Call 'kernel32::CompareStringOrdinal(w r7, i -1, w r9, i -1, i 0) i.r2'
    StrCmp $2 2 0 inspected
  ${EndIf}
  StrCpy $RegistrationState "stale"
  inspected:
  System::Store L
FunctionEnd
!macroend
!insertmacro RegistrationFunctions ""
!insertmacro RegistrationFunctions "un."
