; Added to the installer that Tauri makes. The encoding mark at the start of this file tells the
; compiler that it is UTF-8.

!macro NSIS_HOOK_POSTINSTALL
  ; Otherwise the uninstaller asks for the language when the app was installed without a window.
  WriteRegStr "${MUI_LANGDLL_REGISTRY_ROOT}" "${MUI_LANGDLL_REGISTRY_KEY}" "${MUI_LANGDLL_REGISTRY_VALUENAME}" $LANGUAGE
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; The optional service was installed separately, by an administrator. This uninstaller has no such
  ; rights, but the service can ask for them itself.
  ${If} $UpdateMode <> 1
  ${AndIf} $PassiveMode <> 1
    SetRegView 64
    ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LagsightTraffic" "UninstallString"
    SetRegView lastused
    ${If} $0 != ""
      ; 1025 is Arabic.
      ${If} $LANGUAGE = 1025
        StrCpy $1 "خدمة توقيت الحزم ما زالت مثبّتة. هل تريد إزالتها أيضًا؟$\r$\n$\r$\nاختر «لا» إذا كنت ستثبّت البرنامج من جديد."
      ${Else}
        StrCpy $1 "The packet timing service is still installed. Do you want to remove it too?$\r$\n$\r$\nChoose No if you are going to install the app again."
      ${EndIf}
      ${If} ${Cmd} `MessageBox MB_YESNO|MB_ICONQUESTION "$1" /SD IDNO IDYES`
        ExecWait $0
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
