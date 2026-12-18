; Keep existing Windows installs and taskbar targets in place during the rename.
Var LunaLegacyInstall

!define LUNA_LEGACY_LOCATION "Software\minibrowser\MiniBrowser"
!define LUNA_LEGACY_UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\MiniBrowser"

!macro NSIS_HOOK_PREINSTALL
  StrCpy $LunaLegacyInstall ""
  ReadRegStr $0 SHCTX "${LUNA_LEGACY_LOCATION}" ""
  ReadRegStr $1 SHCTX "${LUNA_LEGACY_UNINSTALL}" "MainBinaryName"
  ReadRegStr $2 SHCTX "${LUNA_LEGACY_UNINSTALL}" "UninstallString"
  ${If} $0 != ""
  ${AndIf} $1 == "${MAINBINARYNAME}.exe"
  ${AndIf} $2 == "$\"$0\uninstall.exe$\""
  ${AndIf} ${FileExists} "$0\${MAINBINARYNAME}.exe"
    ${If} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
    ${OrIf} $INSTDIR == $0
      StrCpy $LunaLegacyInstall $0
      StrCpy $INSTDIR $0
      SetOutPath $INSTDIR
    ${EndIf}
  ${EndIf}
!macroend

!macro LunaRenameShortcut FOLDER
  !insertmacro IsShortcutTarget "${FOLDER}\MiniBrowser.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $0
  ${If} $0 == 1
    ${If} ${FileExists} "${FOLDER}\${PRODUCTNAME}.lnk"
      !insertmacro IsShortcutTarget "${FOLDER}\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      Pop $0
      ${If} $0 == 1
        Delete "${FOLDER}\MiniBrowser.lnk"
      ${EndIf}
    ${Else}
      Rename "${FOLDER}\MiniBrowser.lnk" "${FOLDER}\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $LunaLegacyInstall != ""
    !insertmacro LunaRenameShortcut "$SMPROGRAMS"
    !insertmacro LunaRenameShortcut "$DESKTOP"
    DeleteRegKey SHCTX "${LUNA_LEGACY_UNINSTALL}"
    DeleteRegKey SHCTX "${LUNA_LEGACY_LOCATION}"
  ${EndIf}

  ; Register Luna in HKCU so Windows Settings -> Default apps lists Luna immediately after install.
  WriteRegStr HKCU "Software\RegisteredApplications" "Luna" "Software\Clients\StartMenuInternet\Luna\Capabilities"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna" "" "Luna"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\DefaultIcon" "" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities" "ApplicationName" "Luna"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities" "ApplicationDescription" "Fast, low-RAM, zero-bloat Windows desktop web browser."
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities" "ApplicationIcon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities\Startmenu" "StartMenuInternet" "Luna"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities\URLAssociations" "http" "LunaHTML"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities\URLAssociations" "https" "LunaHTML"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities\FileAssociations" ".htm" "LunaHTML"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities\FileAssociations" ".html" "LunaHTML"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities\FileAssociations" ".xhtml" "LunaHTML"
  WriteRegStr HKCU "Software\Clients\StartMenuInternet\Luna\Capabilities\FileAssociations" ".pdf" "LunaPDF"
  WriteRegStr HKCU "Software\Classes\LunaHTML" "" "Luna HTML Document"
  WriteRegStr HKCU "Software\Classes\LunaHTML" "FriendlyTypeName" "Luna HTML Document"
  WriteRegStr HKCU "Software\Classes\LunaHTML\Application" "ApplicationName" "Luna"
  WriteRegStr HKCU "Software\Classes\LunaHTML\Application" "ApplicationIcon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\LunaHTML\DefaultIcon" "" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\LunaHTML\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\LunaPDF" "" "Luna PDF Document"
  WriteRegStr HKCU "Software\Classes\LunaPDF" "FriendlyTypeName" "Luna PDF Document"
  WriteRegStr HKCU "Software\Classes\LunaPDF\Application" "ApplicationName" "Luna"
  WriteRegStr HKCU "Software\Classes\LunaPDF\Application" "ApplicationIcon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\LunaPDF\DefaultIcon" "" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\LunaPDF\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\.pdf\OpenWithProgids" "LunaPDF" ""
  WriteRegStr HKCU "Software\Classes\.html\OpenWithProgids" "LunaHTML" ""
  WriteRegStr HKCU "Software\Classes\.htm\OpenWithProgids" "LunaHTML" ""
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe" "FriendlyAppName" "Luna"
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\DefaultIcon" "" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes" ".pdf" ""
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes" ".html" ""
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes" ".htm" ""
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes" ".xhtml" ""
!macroend
