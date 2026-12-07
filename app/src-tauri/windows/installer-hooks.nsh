; Let users change the language on upgrades even if an older installer saved one.
!define MUI_LANGDLL_ALWAYSSHOW

!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $R0 SHCTX "${UNINSTKEY}" "MainBinaryName"
  ${If} $R0 == "yonder.exe"
    ; Tauri's normal check only checks the new executable name.
    !insertmacro CheckIfAppIsRunning "$INSTDIR\yonder.exe" "${PRODUCTNAME}"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Keep the existing Run value name so Windows retains its StartupApproved state.
  ReadRegStr $R0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${If} $R0 == "$INSTDIR\yonder.exe --background"
  ${OrIf} $R0 == '"$INSTDIR\yonder.exe" --background'
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" '"$INSTDIR\${MAINBINARYNAME}.exe" --background'
  ${EndIf}
!macroend
