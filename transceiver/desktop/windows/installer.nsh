; electron-builder's installer keeps a copy of itself for an updater of its own, which this app doesn't use
!macro customInstall
  RMDir /r "$LOCALAPPDATA\${APP_FILENAME}-updater"
!macroend
