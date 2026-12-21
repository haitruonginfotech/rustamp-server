; Stop the background daemon (and its php-cgi children) and any running `rustamp mcp` before files are replaced or removed.
!macro NSIS_HOOK_PREINSTALL
  nsExec::Exec 'taskkill /F /T /IM rustampd.exe'
  Pop $0
  ; `rustamp.exe mcp` runs inside Claude Desktop / Claude Code and keeps resources\rustamp.exe locked ("Error opening file for writing").
  nsExec::Exec 'taskkill /F /T /IM rustamp.exe'
  Pop $0
  Sleep 700

  ; Browse appends the product name: D:\RUSTAMP-Server became D:\RUSTAMP-Server\RUSTAMP Server.
  ; When the parent folder is already called RUSTAMP-Server, install straight into it.
  StrLen $1 "\RUSTAMP Server"
  StrCpy $2 $INSTDIR "" -$1
  ${If} $2 == "\RUSTAMP Server"
    StrLen $3 $INSTDIR
    IntOp $3 $3 - $1
    StrCpy $4 $INSTDIR $3
    StrLen $5 "\RUSTAMP-Server"
    StrCpy $6 $4 "" -$5
    ${If} $6 == "\RUSTAMP-Server"
      StrCpy $INSTDIR $4
      SetOutPath $INSTDIR
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'taskkill /F /T /IM rustampd.exe'
  Pop $0
  ; `rustamp.exe mcp` runs inside Claude Desktop / Claude Code and keeps resources\rustamp.exe locked ("Error opening file for writing").
  nsExec::Exec 'taskkill /F /T /IM rustamp.exe'
  Pop $0
  Sleep 700
!macroend
