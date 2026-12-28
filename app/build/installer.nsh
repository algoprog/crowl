; Once Crowler is removed, Windows shall not go on trying to start it at login. An update also runs the uninstaller of the
; version before, and then this has to stay.
!macro customUnInstall
  ${ifNot} ${isUpdated}
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Crowler"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "Crowler"
  ${endIf}
!macroend
