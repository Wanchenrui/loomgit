!macro customInstall
  Push $0
  FileOpen $0 "$INSTDIR\resources\loomgit.installed" w
  FileClose $0
  Pop $0
!macroend
