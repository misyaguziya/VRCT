Var RegistrationMutex
Var RegistrationState
Var RegistrationPending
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
  StrCpy $RegistrationPending 0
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
  ; Pass registry paths as data so System::Call does not parse the apostrophe
  ; in the manufacturer name as part of its call syntax.
  StrCpy $R5 "${MANUPRODUCTKEY}"
  System::Call 'advapi32::RegGetValueW(p r0, w R5, p 0, i r2, p 0, w .r5, *i ${REG_STRING_BYTES}) i.r6'
  StrCmp $6 0 product_read
  StrCmp $6 2 0 inspected
    StrCpy $5 ""
  product_read:
  ; The journal is the first write of a claim, before either shared key
  ; identifies the new owner. A lone legacy default does not reserve it.
  ; An access/type error must not be mistaken for an absent journal.
  System::Call 'advapi32::RegGetValueW(p r0, w R5, w "PendingRegistration", i r2, p 0, w .R1, *i ${REG_STRING_BYTES}) i.R2'
  ${IfThen} $R2 == 0 ${|} StrCpy $RegistrationPending 1 ${|}
  ${If} $R2 != 0
  ${AndIf} $R2 != 2
    Goto inspected
  ${EndIf}
  StrCpy $R5 "${UNINSTKEY}"
  System::Call 'advapi32::RegOpenKeyExW(p r0, w R5, i 0, i r1, *p .r3) i.r6'
  ${If} $6 == 2
    ${If} $R2 == 2
      StrCpy $RegistrationState "empty"
      Goto inspected
    ${EndIf}
    StrCpy $5 $R1
    StrCpy $8 2
    Goto pending_registration
  ${EndIf}
  StrCmp $6 0 0 inspected
  System::Call 'advapi32::RegGetValueW(p r3, p 0, w "UninstallString", i 2, p 0, w .r4, *i ${REG_STRING_BYTES}) i.r6'
  System::Call 'advapi32::RegGetValueW(p r3, p 0, w "InstallLocation", i 2, p 0, w .r7, *i ${REG_STRING_BYTES}) i.r8'
  ${If} $R2 == 0
    System::Call 'kernel32::CompareStringOrdinal(w R1, i -1, w r5, i -1, i 0) i.R4'
    ${If} $R4 != 2
      System::Call 'advapi32::RegCloseKey(p r3)'
      Goto inspected
    ${EndIf}
  ${EndIf}
  ${If} $6 == 2
  ${AndIf} $R2 == 2
    ; a05675b5 predates the journal. It created this key and wrote
    ; MainBinaryName before UninstallString. Only recognize that signature
    ; or a genuinely empty, readable key immediately after creation.
    System::Call 'advapi32::RegGetValueW(p r3, p 0, w "MainBinaryName", i 2, p 0, w .R3, *i ${REG_STRING_BYTES}) i.R4'
    ${If} $R4 == 0
      System::Call 'kernel32::CompareStringOrdinal(w R3, i -1, w "${MAINBINARYNAME}.exe", i -1, i 1) i.R4'
      ${IfThen} $R4 == 2 ${|} StrCpy $R2 0 ${|}
    ${ElseIf} $R4 == 2
      System::Call 'advapi32::RegQueryInfoKeyW(p r3, p 0, p 0, p 0, *i .R3, p 0, p 0, *i .R4, p 0, p 0, p 0, p 0) i.R5'
      ${If} $R5 == 0
      ${AndIf} $R3 == 0
      ${AndIf} $R4 == 0
        StrCpy $R2 0
      ${EndIf}
    ${EndIf}
  ${EndIf}
  System::Call 'advapi32::RegCloseKey(p r3)'
  StrCmp $8 0 +2
    StrCmp $8 2 0 inspected ; legacy setup omitted InstallLocation
  StrCmp $6 0 check_command
  StrCmp $6 2 0 inspected
  StrCmp $R2 0 0 inspected
  pending_registration:
    StrCmp $5 "" inspected
    StrCpy $4 "$5\uninstall.exe"
  check_command:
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
