; Headless native test only; never install the application or touch its keys.
Unicode true
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
OutFile "upgrade-guard-test.exe"
!include LogicLib.nsh
!include FileFunc.nsh
!ifndef TESTKEY
  !error "Compile only through test-windows-upgrade-guard.ps1"
!endif
!ifndef STAGEDIR
  !error "Missing isolated test directory"
!endif
!define PRODUCTNAME "MCSM isolated guard test"
!define LEGACYPRODUCTNAME "MCSM legacy isolated guard test"
!define PREVIOUSPRODUCTNAME "MCSM previous Zinc isolated guard test"
!define MAINBINARYNAME "mcsm-guard-test"
!define UNINSTKEY "${TESTKEY}\Uninstall"
!define MANUPRODUCTKEY "${TESTKEY}\Manufacturer"
!define OLDROOT "${STAGEDIR}\Старая версия с пробелами"
!include "upgrade-guard.nsh"
Var TestOldRoot
Var TestLog
Var TestRegValue

!macro AssertEqual actual expected code phase
  ${If} "${actual}" != "${expected}"
    FileWriteUTF16LE $TestLog "FAIL ${code} phase=${phase} actual=[${actual}] expected=[${expected}]$\r$\n"
    SetErrorLevel ${code}
    Goto guard_test_done
  ${EndIf}
!macroend

!macro AssertNoErrors code phase
  ${If} ${Errors}
    FileWriteUTF16LE $TestLog "FAIL ${code} phase=${phase} actual=[NSIS error flag] expected=[success]$\r$\n"
    SetErrorLevel ${code}
    Goto guard_test_done
  ${EndIf}
!macroend

!macro AssertMissing path code phase
  ${If} ${FileExists} "${path}"
    FileWriteUTF16LE $TestLog "FAIL ${code} phase=${phase} actual=[exists: ${path}] expected=[absent]$\r$\n"
    SetErrorLevel ${code}
    Goto guard_test_done
  ${EndIf}
!macroend

; All paths/values below belong to this GUID fixture, never an installed app.
!macro SetTestReg key field value
  ClearErrors
  WriteRegStr SHCTX "${key}" "${field}" "${value}"
  !insertmacro AssertNoErrors 60 "setup.registry.${field}.write"
  ClearErrors
  ReadRegStr $TestRegValue SHCTX "${key}" "${field}"
  !insertmacro AssertNoErrors 61 "setup.registry.${field}.read"
  !insertmacro AssertEqual $TestRegValue "${value}" 62 "setup.registry.${field}.readback"
!macroend

!macro WriteOwnedText path text code phase
  ClearErrors
  FileOpen $0 "${path}" w
  !insertmacro AssertNoErrors ${code} "${phase}.open"
  FileWrite $0 "${text}"
  !insertmacro AssertNoErrors ${code} "${phase}.write"
  FileClose $0
  !insertmacro AssertNoErrors ${code} "${phase}.close"
!macroend

!macro AssertRejected code
  Call ResolvePreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallValid 0 ${code} "case.${code}.reject.valid"
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 2 ${code} "case.${code}.reject.exit"
!macroend

!macro AssertResolved code
  FileWriteUTF16LE $TestLog "PHASE case.${code}.resolve$\r$\n"
  Call TraceOwnedState
  Call ResolvePreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallValid 1 ${code} "case.${code}.resolve.valid"
  !insertmacro AssertEqual $PreviousInstallDir $TestOldRoot ${code} "case.${code}.resolve.root"
  !insertmacro AssertEqual $PreviousUninstaller "$TestOldRoot\uninstall.exe" ${code} "case.${code}.resolve.exe"
!macroend

!macro AssertInvoked code
  !insertmacro AssertResolved ${code}
  Delete "$TestOldRoot\observed-root.txt"
  !insertmacro AssertMissing "$TestOldRoot\observed-root.txt" ${code} "case.${code}.observed-root.reset"
  FileWriteUTF16LE $TestLog "PHASE case.${code}.invoke$\r$\n"
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 0 ${code} "case.${code}.invoke.exit"
  ClearErrors
  FileOpen $0 "$TestOldRoot\observed-root.txt" r
  !insertmacro AssertNoErrors ${code} "case.${code}.observed-root.open"
  FileReadUTF16LE $0 $1
  !insertmacro AssertNoErrors ${code} "case.${code}.observed-root.read"
  FileClose $0
  !insertmacro AssertNoErrors ${code} "case.${code}.observed-root.close"
  !insertmacro AssertEqual $1 $TestOldRoot ${code} "case.${code}.observed-root"
!macroend

Function TraceOwnedState
  ; Diagnostics only, not a second resolver. Only fixture-controlled keys/files.
  Push $0
  ReadRegStr $0 SHCTX "${UNINSTKEY}" "DisplayName"
  FileWriteUTF16LE $TestLog "STATE DisplayName=[$0]$\r$\n"
  ReadRegStr $0 SHCTX "${UNINSTKEY}" "UninstallString"
  FileWriteUTF16LE $TestLog "STATE UninstallString=[$0]$\r$\n"
  Push $0
  Call McsmNormalizePath
  Pop $0
  FileWriteUTF16LE $TestLog "STATE actual-normalizer.uninstaller=[$0]$\r$\n"
  ReadRegStr $0 SHCTX "${UNINSTKEY}" "InstallLocation"
  FileWriteUTF16LE $TestLog "STATE InstallLocation=[$0]$\r$\n"
  ReadRegStr $0 SHCTX "${MANUPRODUCTKEY}" ""
  FileWriteUTF16LE $TestLog "STATE manufacturer=[$0] old-root=[$TestOldRoot]$\r$\n"
  ${If} ${FileExists} "$TestOldRoot\uninstall.exe"
    FileWriteUTF16LE $TestLog "STATE fixture.uninstaller=[exists]$\r$\n"
  ${Else}
    FileWriteUTF16LE $TestLog "STATE fixture.uninstaller=[missing]$\r$\n"
  ${EndIf}
  ${If} ${FileExists} "$TestOldRoot\${MAINBINARYNAME}.exe"
    FileWriteUTF16LE $TestLog "STATE fixture.app=[exists]$\r$\n"
  ${Else}
    FileWriteUTF16LE $TestLog "STATE fixture.app=[missing]$\r$\n"
  ${EndIf}
  Pop $0
FunctionEnd

Section
  SetShellVarContext current
  SetRegView 64
  ClearErrors
  FileOpen $TestLog "${STAGEDIR}\result.log" w
  ${If} ${Errors}
    SetErrorLevel 40 ; Parent reports this even if no log could be opened.
    Quit
  ${EndIf}
  FileWriteUTF16LE /BOM $TestLog "PHASE setup.begin$\r$\n"
  !insertmacro AssertNoErrors 41 "setup.log.write"
  ClearErrors
  SetOutPath "${STAGEDIR}"
  !insertmacro AssertNoErrors 42 "setup.outdir"
  ; NSIS 3.09 GetFullPathName may query the last component via file_exists.
  ; Create the constant owned directory BEFORE normalizing it; never derive
  ; file IO from an unchecked/possibly empty normalization result.
  ClearErrors
  CreateDirectory "${OLDROOT}"
  !insertmacro AssertNoErrors 43 "setup.directory.create"
  ClearErrors
  GetFullPathName $TestOldRoot "${OLDROOT}"
  !insertmacro AssertNoErrors 44 "setup.root.normalize"
  !insertmacro AssertEqual $TestOldRoot "${OLDROOT}" 44 "setup.root.identity"
  ClearErrors
  WriteUninstaller "$TestOldRoot\uninstall.exe"
  !insertmacro AssertNoErrors 45 "setup.uninstaller.write"
  ${IfNot} ${FileExists} "$TestOldRoot\uninstall.exe"
    FileWriteUTF16LE $TestLog "FAIL 45 phase=setup.uninstaller.exists actual=[missing] expected=[exists]$\r$\n"
    SetErrorLevel 45
    Goto guard_test_done
  ${EndIf}
  !insertmacro WriteOwnedText "$TestOldRoot\${MAINBINARYNAME}.exe" "dummy identity file, not an application" 46 "setup.app"
  !insertmacro WriteOwnedText "$TestOldRoot\settings-canary.txt" "keep-user-data" 47 "setup.canary"

  ; No registration / missing string / foreign display name.
  StrCpy $INSTDIR "${STAGEDIR}\new-default"
  !insertmacro AssertRejected 10
  Call RestorePreviousInstallLocation
  !insertmacro AssertEqual $INSTDIR "${STAGEDIR}\new-default" 10 "case.10.restore-absent"
  !insertmacro SetTestReg "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  !insertmacro AssertRejected 11
  !insertmacro SetTestReg "${UNINSTKEY}" "DisplayName" "Another application"
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe$\"'
  !insertmacro AssertRejected 12
  !insertmacro SetTestReg "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"

  ; Reject a drive-root parent through the real shared normalizer/resolver.
  ; No root stubs are created: production validates the parent BEFORE checking
  ; either executable's existence, so this policy test needs no root files.
  Push 'C:\'
  Call McsmNormalizePath
  Pop $0
  !insertmacro AssertEqual $0 "" 32 "case.32.normalize.drive-root"
  ${GetParent} 'C:\uninstall.exe' $0
  Push $0
  Call McsmNormalizePath
  Pop $0
  !insertmacro AssertEqual $0 "" 33 "case.33.normalize.derived-parent"
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" 'C:\uninstall.exe'
  !insertmacro AssertRejected 34
  !insertmacro AssertEqual $PreviousInstallDir "" 34 "case.34.reject.root-empty"
  !insertmacro AssertEqual $PreviousUninstaller "" 34 "case.34.reject.exe-empty"

  ; Reject commands, not merely whitespace-split them. None may be executed.
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe$\" /S'
  !insertmacro AssertRejected 13
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe'
  !insertmacro AssertRejected 14
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" 'uninstall.exe'
  !insertmacro AssertRejected 15
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" 'C:\missing mcsm directory\uninstall.exe'
  !insertmacro AssertRejected 16
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" '$TestOldRoot\${MAINBINARYNAME}.exe'
  !insertmacro AssertRejected 17
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" '$TestOldRoot\*\uninstall.exe'
  !insertmacro AssertRejected 18
  !insertmacro AssertMissing "$TestOldRoot\observed-root.txt" 19 "case.19.no-invalid-command-ran"

  ; Missing NEW manufacturer key -> quoted own InstallLocation. Real child
  ; verifies _?= kept the COMPLETE Unicode/spaced root, not its first word.
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe$\"'
  !insertmacro SetTestReg "${UNINSTKEY}" "InstallLocation" '$\"$TestOldRoot$\"'
  ; The renamed product must recognize its previous DisplayName without
  ; changing keys, executing a foreign product or rewriting fixture data.
  !insertmacro SetTestReg "${UNINSTKEY}" "DisplayName" "${LEGACYPRODUCTNAME}"
  !insertmacro AssertResolved 35
  !insertmacro SetTestReg "${UNINSTKEY}" "DisplayName" "${PREVIOUSPRODUCTNAME}"
  !insertmacro AssertResolved 36
  !insertmacro SetTestReg "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  StrCpy $R2 "radio-canary"
  StrCpy $R5 "version-canary"
  !insertmacro AssertInvoked 20
  Call RestorePreviousInstallLocation
  !insertmacro AssertEqual $INSTDIR $TestOldRoot 20 "case.20.restored-root"
  !insertmacro AssertEqual $R2 "radio-canary" 21 "case.21.radio-preserved"
  !insertmacro AssertEqual $R5 "version-canary" 22 "case.22.version-preserved"

  ; Both roots absent -> validated executable's parent, no invented registry key.
  ClearErrors
  DeleteRegValue SHCTX "${UNINSTKEY}" "InstallLocation"
  !insertmacro AssertNoErrors 63 "setup.registry.InstallLocation.delete"
  !insertmacro SetTestReg "${UNINSTKEY}" "UninstallString" '$TestOldRoot\uninstall.exe'
  !insertmacro AssertInvoked 23

  ; Matching manufacturer root (quoted, trailing slash).
  !insertmacro SetTestReg "${MANUPRODUCTKEY}" "" '$\"$TestOldRoot\$\"'
  !insertmacro AssertInvoked 24

  ; Stale/conflicting registry roots may NOT redirect _?= to a foreign folder.
  !insertmacro SetTestReg "${MANUPRODUCTKEY}" "" 'C:\'
  !insertmacro SetTestReg "${UNINSTKEY}" "InstallLocation" '$\"C:\unrelated directory$\"'
  !insertmacro AssertInvoked 25

  ; Missing app identity file -> reject, even though uninstall.exe still exists.
  Delete "$TestOldRoot\${MAINBINARYNAME}.exe"
  !insertmacro AssertMissing "$TestOldRoot\${MAINBINARYNAME}.exe" 64 "setup.app.delete"
  !insertmacro AssertRejected 26
  !insertmacro WriteOwnedText "$TestOldRoot\${MAINBINARYNAME}.exe" "dummy" 65 "setup.app.restore"

  ; Preserve the child exit code for both cancellation and failure.
  !insertmacro WriteOwnedText "$TestOldRoot\return-code.txt" "1" 66 "setup.child-cancel"
  !insertmacro AssertResolved 27
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 1 27 "case.27.invoke.cancel"
  !insertmacro WriteOwnedText "$TestOldRoot\return-code.txt" "7" 67 "setup.child-failure"
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 7 28 "case.28.invoke.failure"

  ; Launch fails after validation (file disappears). Must not report success.
  Delete "$TestOldRoot\uninstall.exe"
  !insertmacro AssertMissing "$TestOldRoot\uninstall.exe" 68 "setup.uninstaller.delete"
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 2 29 "case.29.invoke.disappeared"
  !insertmacro AssertRejected 30

  ClearErrors
  FileOpen $0 "$TestOldRoot\settings-canary.txt" r
  !insertmacro AssertNoErrors 69 "case.31.canary.open"
  FileRead $0 $1
  !insertmacro AssertNoErrors 69 "case.31.canary.read"
  FileClose $0
  !insertmacro AssertNoErrors 69 "case.31.canary.close"
  !insertmacro AssertEqual $1 "keep-user-data" 31 "case.31.canary"
  FileWriteUTF16LE $TestLog "PASS isolated NSIS resolver/invocation; UI NOT TESTED$\r$\n"
  SetErrorLevel 0
  guard_test_done:
    FileClose $TestLog
SectionEnd

Function un.onInit
  ClearErrors
  FileOpen $0 "${STAGEDIR}\child.log" w
  ${If} ${Errors}
    SetErrorLevel 92
    Quit
  ${EndIf}
  FileWriteUTF16LE /BOM $0 "CHILD phase=un.onInit.root actual=[$INSTDIR] expected=[${OLDROOT}]$\r$\n"
  FileClose $0
  ${If} ${Errors}
    SetErrorLevel 98 ; Diagnostic write/close failed, distinct from root mismatch.
    Quit
  ${EndIf}
  ; A broken _?= must not write anywhere outside this exact owned test root.
  ${If} $INSTDIR != "${OLDROOT}"
    SetErrorLevel 91
    Quit
  ${EndIf}
FunctionEnd

!macro ChildNoErrors code phase
  ${If} ${Errors}
    ; Constant owned path even if the child's INSTDIR was wrong.
    FileOpen $2 "${STAGEDIR}\child.log" a
    FileWriteUTF16LE $2 "FAIL ${code} phase=${phase} actual=[NSIS error flag] expected=[success]$\r$\n"
    FileClose $2
    SetErrorLevel ${code}
    Quit
  ${EndIf}
!macroend

Section Uninstall
  ClearErrors
  FileOpen $0 "$INSTDIR\observed-root.txt" w
  !insertmacro ChildNoErrors 93 "child.observed-root.open"
  ; Keep the original no-BOM echo: NSIS 3.09 FileReadUTF16LE supports it.
  FileWriteUTF16LE $0 "$INSTDIR"
  !insertmacro ChildNoErrors 94 "child.observed-root.write"
  FileClose $0
  !insertmacro ChildNoErrors 95 "child.observed-root.close"
  IfFileExists "$INSTDIR\return-code.txt" 0 default_exit
  FileOpen $0 "$INSTDIR\return-code.txt" r
  !insertmacro ChildNoErrors 96 "child.return-code.open"
  FileRead $0 $1
  !insertmacro ChildNoErrors 96 "child.return-code.read"
  FileClose $0
  !insertmacro ChildNoErrors 97 "child.return-code.close"
  SetErrorLevel $1
  Goto uninstall_done
  default_exit:
    SetErrorLevel 0
  uninstall_done:
SectionEnd
