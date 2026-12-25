; Per-user installer for Kinwell Design. No administrator rights needed.
; Built by package.ps1, which passes VERSION, VERSION_NUMERIC, BINARY, OUTFILE,
; APP_ICON, DOC_ICON, LICENSES and REMOVE_LICENSES (and SIGN_SCRIPT when signing
; is configured). Always pass whole paths: do not join them with "/" in this
; file.
; Keep this file as UTF-8 with a byte order mark, or makensis garbles the
; texts that are not in Latin letters.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"

!define APP "Kinwell Design"
!define EXE "kinwell-design.exe"
!define PROGID "KinwellDesign.Document"
!define EXT ".kinwell"
; What the app was called before, and what its designs were saved as. They
; still open, and an install under that name is replaced.
!define OLD_APP "Tandem"
!define OLD_EXT ".tandem"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "Software\${APP}" "InstallDir"
RequestExecutionLevel user

VIProductVersion "${VERSION_NUMERIC}"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "${APP} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!ifdef SIGN_SCRIPT
  !uninstfinalize 'pwsh -NoProfile -File "${SIGN_SCRIPT}" "%1"' = 0
  !finalize 'pwsh -NoProfile -File "${SIGN_SCRIPT}" "%1"' = 0
!endif

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
; The installer speaks the language of Windows, and English where it has none of
; these (NSIS comes without Bengali and Urdu). No dialog asks, so a silent
; install stays silent.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "Hindi"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "Arabic"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "Indonesian"
!insertmacro MUI_LANGUAGE "Russian"

LangString CloseToContinue ${LANG_ENGLISH} "Close ${APP} to continue."
LangString CloseToContinue ${LANG_SIMPCHINESE} "请关闭 ${APP} 后继续。"
LangString CloseToContinue ${LANG_HINDI} "जारी रखने के लिए ${APP} बंद करें।"
LangString CloseToContinue ${LANG_SPANISH} "Cierra ${APP} para continuar."
LangString CloseToContinue ${LANG_ARABIC} "أغلق ${APP} للمتابعة."
LangString CloseToContinue ${LANG_FRENCH} "Fermez ${APP} pour continuer."
LangString CloseToContinue ${LANG_PORTUGUESEBR} "Feche o ${APP} para continuar."
LangString CloseToContinue ${LANG_INDONESIAN} "Tutup ${APP} untuk melanjutkan."
LangString CloseToContinue ${LANG_RUSSIAN} "Закройте ${APP}, чтобы продолжить."

LangString StillRunning ${LANG_ENGLISH} "${APP} is still running."
LangString StillRunning ${LANG_SIMPCHINESE} "${APP} 仍在运行。"
LangString StillRunning ${LANG_HINDI} "${APP} अभी भी चल रहा है।"
LangString StillRunning ${LANG_SPANISH} "${APP} sigue abierto."
LangString StillRunning ${LANG_ARABIC} "لا يزال ${APP} قيد التشغيل."
LangString StillRunning ${LANG_FRENCH} "${APP} est toujours ouvert."
LangString StillRunning ${LANG_PORTUGUESEBR} "O ${APP} ainda está aberto."
LangString StillRunning ${LANG_INDONESIAN} "${APP} masih berjalan."
LangString StillRunning ${LANG_RUSSIAN} "Программа ${APP} всё ещё запущена."

LangString DesignFile ${LANG_ENGLISH} "${APP} design"
LangString DesignFile ${LANG_SIMPCHINESE} "${APP} 设计文件"
LangString DesignFile ${LANG_HINDI} "${APP} डिज़ाइन"
LangString DesignFile ${LANG_SPANISH} "Diseño de ${APP}"
LangString DesignFile ${LANG_ARABIC} "تصميم ${APP}"
LangString DesignFile ${LANG_FRENCH} "Design ${APP}"
LangString DesignFile ${LANG_PORTUGUESEBR} "Design do ${APP}"
LangString DesignFile ${LANG_INDONESIAN} "Desain ${APP}"
LangString DesignFile ${LANG_RUSSIAN} "Макет ${APP}"

; A running program cannot be overwritten, so ask the user to close it first.
!macro RequireClosed un
  Function ${un}RequireClosed
    retry:
    IfFileExists "$INSTDIR\${EXE}" 0 done
    ClearErrors
    FileOpen $0 "$INSTDIR\${EXE}" a
    IfErrors 0 close
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(CloseToContinue)" /SD IDCANCEL IDRETRY retry
    SetErrorLevel 1
    Abort "$(StillRunning)"
    close:
    FileClose $0
    done:
  FunctionEnd
!macroend
!insertmacro RequireClosed ""
!insertmacro RequireClosed "un."

!macro NotifyShell
  ; SHCNE_ASSOCCHANGED: make Explorer reread file types and icons.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

; Takes out an install under the old name. Its uninstaller is run in place so
; that it can be waited for, and it refuses while the old app is open, in which
; case everything of it stays.
Function RemoveOld
  ReadRegStr $0 HKCU "Software\${OLD_APP}" "InstallDir"
  StrCmp $0 "" done
  StrCmp $0 $INSTDIR done
  IfFileExists "$0\uninstall.exe" 0 done
  ExecWait '"$0\uninstall.exe" /S _?=$0' $1
  StrCmp $1 "0" 0 done
  Delete "$0\uninstall.exe"
  RMDir "$0"
  done:
FunctionEnd

Section "Install"
  Call RequireClosed
  Call RemoveOld
  SetOutPath "$INSTDIR"
  File "/oname=${EXE}" "${BINARY}"
  File "/oname=kinwell-document.ico" "${DOC_ICON}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  SetOutPath "$INSTDIR\licenses"
  File "${LICENSES}\*.*"
  SetOutPath "$INSTDIR"

  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "Software\${APP}" "InstallDir" "$INSTDIR"

  ; Documents
  WriteRegStr HKCU "Software\Classes\${PROGID}" "" "$(DesignFile)"
  WriteRegStr HKCU "Software\Classes\${PROGID}\DefaultIcon" "" "$INSTDIR\kinwell-document.ico"
  WriteRegStr HKCU "Software\Classes\${PROGID}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'
  WriteRegStr HKCU "Software\Classes\${EXT}" "" "${PROGID}"
  WriteRegStr HKCU "Software\Classes\${EXT}" "Content Type" "application/vnd.kinwell+json"
  WriteRegStr HKCU "Software\Classes\${EXT}\OpenWithProgids" "${PROGID}" ""
  WriteRegStr HKCU "Software\Classes\Applications\${EXE}\SupportedTypes" "${EXT}" ""
  WriteRegStr HKCU "Software\Classes\${OLD_EXT}" "" "${PROGID}"
  WriteRegStr HKCU "Software\Classes\${OLD_EXT}\OpenWithProgids" "${PROGID}" ""
  WriteRegStr HKCU "Software\Classes\Applications\${EXE}\SupportedTypes" "${OLD_EXT}" ""

  ; "Installed apps" entry
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" "$0"

  !insertmacro NotifyShell
SectionEnd

; Leaves an extension alone if another program has taken it over.
!macro Unassociate ext
  ReadRegStr $0 HKCU "Software\Classes\${ext}" ""
  StrCmp $0 "${PROGID}" 0 +3
    DeleteRegValue HKCU "Software\Classes\${ext}" ""
    DeleteRegValue HKCU "Software\Classes\${ext}" "Content Type"
  DeleteRegValue HKCU "Software\Classes\${ext}\OpenWithProgids" "${PROGID}"
  DeleteRegKey /ifempty HKCU "Software\Classes\${ext}\OpenWithProgids"
  DeleteRegKey /ifempty HKCU "Software\Classes\${ext}"
!macroend

Section "Uninstall"
  Call un.RequireClosed
  ; Only our own files: the folder was chosen by the user and may hold others.
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\kinwell-document.ico"
  Delete "$INSTDIR\uninstall.exe"
  !include "${REMOVE_LICENSES}"
  RMDir "$INSTDIR\licenses"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"

  !insertmacro Unassociate "${EXT}"
  !insertmacro Unassociate "${OLD_EXT}"
  DeleteRegKey HKCU "Software\Classes\${PROGID}"
  DeleteRegKey HKCU "Software\Classes\Applications\${EXE}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "Software\${APP}"

  !insertmacro NotifyShell
SectionEnd
