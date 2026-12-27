; An update suggests "Do not uninstall". Only for an update: for the same version the second choice is "Uninstall".
; Tauri sets no choice before its page opens, and declares the variable after this file is read. So the
; function is made where NSIS_HOOK_PREFINISHPAGE goes, which comes later.
; ReinstallPageCheck belongs to the template of Tauri (seen in 2.13.1). makensis only warns when it is gone, so
; look at the update page again after a new version of Tauri.
!define MUI_CUSTOMFUNCTION_GUIINIT SuggestUpdateInPlace

!macro NSIS_HOOK_PREFINISHPAGE
  Function SuggestUpdateInPlace
    Push $0
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${If} $0 != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $0
      Pop $0
      ${If} $0 = 1
        StrCpy $ReinstallPageCheck 2
      ${EndIf}
    ${EndIf}
    Pop $0
  FunctionEnd
!macroend
