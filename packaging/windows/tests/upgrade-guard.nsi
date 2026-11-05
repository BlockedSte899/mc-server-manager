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
!define MAINBINARYNAME "mcsm-guard-test"
!define UNINSTKEY "${TESTKEY}\Uninstall"
!define MANUPRODUCTKEY "${TESTKEY}\Manufacturer"
!define OLDROOT "${STAGEDIR}\Старая версия с пробелами"
!include "upgrade-guard.nsh"
Var TestOldRoot
Var TestLog

!macro AssertEqual actual expected code
  ${If} "${actual}" != "${expected}"
    FileWrite $TestLog "FAIL ${code}$\r$\n"
    SetErrorLevel ${code}
    Goto guard_test_done
  ${EndIf}
!macroend

!macro AssertRejected code
  Call ResolvePreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallValid 0 ${code}
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 2 ${code}
!macroend

!macro AssertResolved code
  Call ResolvePreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallValid 1 ${code}
  !insertmacro AssertEqual $PreviousInstallDir $TestOldRoot ${code}
  !insertmacro AssertEqual $PreviousUninstaller "$TestOldRoot\uninstall.exe" ${code}
!macroend

!macro AssertInvoked code
  !insertmacro AssertResolved ${code}
  Delete "$TestOldRoot\observed-root.txt"
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 0 ${code}
  ClearErrors
  FileOpen $0 "$TestOldRoot\observed-root.txt" r
  ${If} ${Errors}
    FileWrite $TestLog "FAIL ${code}: no child output$\r$\n"
    SetErrorLevel ${code}
    Goto guard_test_done
  ${EndIf}
  FileReadUTF16LE $0 $1
  FileClose $0
  !insertmacro AssertEqual $1 $TestOldRoot ${code}
!macroend

Section
  SetShellVarContext current
  SetRegView 64
  SetOutPath "${STAGEDIR}"
  FileOpen $TestLog "${STAGEDIR}\result.log" w
  GetFullPathName $TestOldRoot "${OLDROOT}"
  CreateDirectory "$TestOldRoot"
  WriteUninstaller "$TestOldRoot\uninstall.exe"
  FileOpen $0 "$TestOldRoot\${MAINBINARYNAME}.exe" w
  FileWrite $0 "dummy identity file, not an application"
  FileClose $0
  FileOpen $0 "$TestOldRoot\settings-canary.txt" w
  FileWrite $0 "keep-user-data"
  FileClose $0

  ; No registration / missing string / foreign display name.
  StrCpy $INSTDIR "${STAGEDIR}\new-default"
  !insertmacro AssertRejected 10
  Call RestorePreviousInstallLocation
  !insertmacro AssertEqual $INSTDIR "${STAGEDIR}\new-default" 10
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  !insertmacro AssertRejected 11
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "Another application"
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe$\"'
  !insertmacro AssertRejected 12
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"

  ; Reject a drive-root parent through the real shared normalizer/resolver.
  ; No root stubs are created: production validates the parent BEFORE checking
  ; either executable's existence, so this policy test needs no root files.
  Push 'C:\'
  Call McsmNormalizePath
  Pop $0
  !insertmacro AssertEqual $0 "" 32
  ${GetParent} 'C:\uninstall.exe' $0
  Push $0
  Call McsmNormalizePath
  Pop $0
  !insertmacro AssertEqual $0 "" 33
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" 'C:\uninstall.exe'
  !insertmacro AssertRejected 34
  !insertmacro AssertEqual $PreviousInstallDir "" 34
  !insertmacro AssertEqual $PreviousUninstaller "" 34

  ; Reject commands, not merely whitespace-split them. None may be executed.
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe$\" /S'
  !insertmacro AssertRejected 13
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe'
  !insertmacro AssertRejected 14
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" 'uninstall.exe'
  !insertmacro AssertRejected 15
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" 'C:\missing mcsm directory\uninstall.exe'
  !insertmacro AssertRejected 16
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" '$TestOldRoot\${MAINBINARYNAME}.exe'
  !insertmacro AssertRejected 17
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" '$TestOldRoot\*\uninstall.exe'
  !insertmacro AssertRejected 18
  IfFileExists "$TestOldRoot\observed-root.txt" 0 +3
    SetErrorLevel 19
    Goto guard_test_done

  ; Missing NEW manufacturer key -> quoted own InstallLocation. Real child
  ; verifies _?= kept the COMPLETE Unicode/spaced root, not its first word.
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" '$\"$TestOldRoot\uninstall.exe$\"'
  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" '$\"$TestOldRoot$\"'
  StrCpy $R2 "radio-canary"
  StrCpy $R5 "version-canary"
  !insertmacro AssertInvoked 20
  Call RestorePreviousInstallLocation
  !insertmacro AssertEqual $INSTDIR $TestOldRoot 20
  !insertmacro AssertEqual $R2 "radio-canary" 21
  !insertmacro AssertEqual $R5 "version-canary" 22

  ; Both roots absent -> validated executable's parent, no invented registry key.
  DeleteRegValue SHCTX "${UNINSTKEY}" "InstallLocation"
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" '$TestOldRoot\uninstall.exe'
  !insertmacro AssertInvoked 23

  ; Matching manufacturer root (quoted, trailing slash).
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" '$\"$TestOldRoot\$\"'
  !insertmacro AssertInvoked 24

  ; Stale/conflicting registry roots may NOT redirect _?= to a foreign folder.
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" 'C:\'
  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" '$\"C:\unrelated directory$\"'
  !insertmacro AssertInvoked 25

  ; Missing app identity file -> reject, even though uninstall.exe still exists.
  Delete "$TestOldRoot\${MAINBINARYNAME}.exe"
  !insertmacro AssertRejected 26
  FileOpen $0 "$TestOldRoot\${MAINBINARYNAME}.exe" w
  FileWrite $0 "dummy"
  FileClose $0

  ; Preserve the child exit code for both cancellation and failure.
  FileOpen $0 "$TestOldRoot\return-code.txt" w
  FileWrite $0 "1"
  FileClose $0
  !insertmacro AssertResolved 27
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 1 27
  FileOpen $0 "$TestOldRoot\return-code.txt" w
  FileWrite $0 "7"
  FileClose $0
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 7 28

  ; Launch fails after validation (file disappears). Must not report success.
  Delete "$TestOldRoot\uninstall.exe"
  Call RunPreviousNsisUninstaller
  !insertmacro AssertEqual $PreviousUninstallExitCode 2 29
  !insertmacro AssertRejected 30

  FileOpen $0 "$TestOldRoot\settings-canary.txt" r
  FileRead $0 $1
  FileClose $0
  !insertmacro AssertEqual $1 "keep-user-data" 31
  FileWrite $TestLog "PASS isolated NSIS resolver/invocation; UI NOT TESTED$\r$\n"
  SetErrorLevel 0
  guard_test_done:
    FileClose $TestLog
SectionEnd

Function un.onInit
  ; A broken _?= must not write anywhere outside this exact owned test root.
  ${If} $INSTDIR != "${OLDROOT}"
    SetErrorLevel 91
    Quit
  ${EndIf}
FunctionEnd

Section Uninstall
  FileOpen $0 "$INSTDIR\observed-root.txt" w
  FileWriteUTF16LE $0 "$INSTDIR"
  FileClose $0
  IfFileExists "$INSTDIR\return-code.txt" 0 default_exit
  FileOpen $0 "$INSTDIR\return-code.txt" r
  FileRead $0 $1
  FileClose $0
  SetErrorLevel $1
  Goto uninstall_done
  default_exit:
    SetErrorLevel 0
  uninstall_done:
SectionEnd
