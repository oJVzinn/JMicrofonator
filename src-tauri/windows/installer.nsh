; Copyright VB-Audio: the official VB-CABLE package is embedded unmodified.
!define JMICROFONATOR_WINDOWS_DIR "${__FILEDIR__}"

!macro NSIS_HOOK_POSTINSTALL
  ${IfNot} ${Silent}
    ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\VBAudioVACMME" "ImagePath"
    ${If} $0 == ""
      MessageBox MB_YESNO|MB_ICONQUESTION "Instalar o dispositivo de áudio virtual VB-CABLE?$\r$\n$\r$\nVB-CABLE é um donationware da VB-Audio (www.vb-cable.com). Contribuições são bem-vindas. A instalação exige permissão de administrador. Reinicie o Windows após instalar o driver." IDNO skip_vb_cable
      InitPluginsDir
      SetOutPath "$PLUGINSDIR\VB-CABLE"
      File /r "${JMICROFONATOR_WINDOWS_DIR}\..\target\vb-cable\*"
      ClearErrors
      ExecShellWait "runas" "$OUTDIR\VBCABLE_Setup_x64.exe"
      ${If} ${Errors}
        MessageBox MB_OK|MB_ICONINFORMATION "O instalador do VB-CABLE não foi iniciado. Reabra este instalador ou acesse www.vb-cable.com para instalar o driver."
      ${EndIf}
      SetOutPath "$INSTDIR"
      skip_vb_cable:
    ${EndIf}
  ${EndIf}
!macroend
