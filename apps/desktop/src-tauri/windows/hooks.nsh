; Stop the background daemon (and its php-cgi children) before files are replaced or removed.
!macro NSIS_HOOK_PREINSTALL
  nsExec::Exec 'taskkill /F /T /IM rustampd.exe'
  Pop $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'taskkill /F /T /IM rustampd.exe'
  Pop $0
!macroend
