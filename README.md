# JMicrofonator

Soundboard desktop em Tauri 2 para Ubuntu 26.04.1, GNOME 50, Wayland e PipeWire. Cada clipe toca em loop na entrada virtual **JMicrofonator**. Um toque pressiona a tecla de voz; outro toque no mesmo atalho encerra o loop e solta a tecla.

## Windows: protótipo experimental

O protótipo de console testa um clipe local pelo WASAPI. Ele usa um par de dispositivos de áudio virtual **já instalado**: selecione a saída de reprodução do par no protótipo e a entrada de gravação correspondente no CS2. O app não cria um driver de microfone nem muda os dispositivos padrão do Windows.

Baixe `prototipo_windows.exe` nos anexos de [GitHub Releases](https://github.com/oJVzinn/JMicrofonator/releases) ou nos artefatos da execução **Protótipo Windows** no GitHub Actions, ou compile no Windows com Rust e as ferramentas de compilação C++ do Visual Studio:

```powershell
cargo build --locked --manifest-path src-tauri/Cargo.toml --release --no-default-features --example prototipo_windows
```

No diretório do executável, liste as saídas e use o identificador WASAPI da saída virtual:

```powershell
.\prototipo_windows.exe --listar-saidas
.\prototipo_windows.exe '<ID WASAPI>' 'C:\caminho\clipe.wav' 'CTRL+SHIFT+F8' 'V'
```

Configure o modo pressionar para falar no CS2 com a tecla escolhida (`V` no exemplo). O controle de voz também pode ser um botão `Mouse1` a `Mouse5`; o atalho global do protótipo é de teclado. Com o jogo em foco, toque uma vez para iniciar o loop e outra para parar. Use `Ctrl+C` para encerrar o programa. Para validar, confira com outro jogador se pelo menos duas repetições chegam completas e se o segundo toque fecha a voz.

A interface Tauri, o instalador e a mistura com o microfone físico continuam disponíveis somente no Linux. O recebimento do controle simulado pelo CS2 no Windows ainda precisa ser testado em uma sessão real do jogo.

## Instalar e usar

Os pacotes publicados ficam em [GitHub Releases](https://github.com/oJVzinn/JMicrofonator/releases). Baixe o formato da sua distribuição (Linux x86-64):

| Distribuição | Pacote | Instalação no diretório do download |
| --- | --- | --- |
| Ubuntu 24.04+, Debian 13+ e derivados compatíveis | `.deb` | `sudo apt install ./JMicrofonator_*.deb` |
| Fedora e derivados com dependências compatíveis | `.rpm` | `sudo dnf install ./JMicrofonator-*.rpm` |
| Arch Linux e derivados | `.pkg.tar.zst` | `sudo pacman -U ./j-microfonator-bin-*.pkg.tar.zst` |
| Outros Linux compatíveis | `.AppImage` | Registro local abaixo |

Use `sha256sum -c --ignore-missing SHA256SUMS` no diretório do download para conferir o pacote baixado. Os binários são compilados no Ubuntu 24.04. Em todos os formatos, os atalhos e o controle de voz dependem dos portais do desktop (`GlobalShortcuts` e `RemoteDesktop`), e a entrada virtual usa o PipeWire com a interface PulseAudio. Ter um pacote para uma distribuição não confirma a compatibilidade de todos os ambientes gráficos.

### AppImage

Instale o AppImage no seu diretório pessoal e crie a entrada que o GNOME usa para identificar o app nos portais:

```sh
app="$HOME/.local/bin/JMicrofonator.AppImage"
desktop_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
install -Dm755 ./JMicrofonator_*.AppImage "$app"
mkdir -p "$desktop_dir"
cat > "$desktop_dir/io.github.jmicrofonator.JMicrofonator.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=JMicrofonator
Exec="$app"
Icon=audio-input-microphone
Terminal=false
Categories=AudioVideo;Audio;
EOF
"$app"
```

No AppImage, a autorização de leitura do mouse usa `pkexec` e `setfacl` do sistema e vale até desconectar ou reiniciar. Use um pacote nativo para instalar o auxiliar que permite salvar essa autorização. Se a distribuição não usa FUSE, execute com `APPIMAGE_EXTRACT_AND_RUN=1 "$app"`.

### Configurar o app e o CS2

Se você compilou o `.deb` localmente, instale-o a partir da raiz do projeto:

```sh
sudo apt install ./src-tauri/target/release/bundle/deb/JMicrofonator_0.1.3_amd64.deb
```

1. Abra o **JMicrofonator** antes do CS2. Em **Configurações → Controle de voz do CS2**, clique em **Capturar** e pressione a mesma tecla física ou botão que você usa para falar no jogo. Por padrão, o app usa **V**, espera **150 ms** depois de pressioná-la e dá **2 s** para voltar ao jogo ao tocar pela janela.
2. Clique em **Autorizar teclado** ou **Autorizar mouse**, conforme o controle de voz escolhido, e mantenha marcada a opção de lembrar a seleção no GNOME. O app restaura a autorização ao abrir, quando o portal permite. Teclado e mouse têm autorizações separadas. Se você revogar a permissão ou o desktop não a restaurar, autorize novamente.
3. Importe um WAV, MP3, FLAC ou Ogg Vorbis. Em **Editar**, ajuste o volume e capture ou digite um atalho, como `CTRL+SHIFT+F8` ou `Mouse4`. O GNOME decide quais atalhos de teclado ficam disponíveis. O app mostra a atribuição retornada e aguarda o primeiro disparo para confirmá-la. `Ctrl+Alt+F1` a `F12` ficam bloqueados porque trocam de terminal no GNOME.
4. No CS2, abra **Configurações → Áudio → Dispositivo de entrada de voz** e selecione **JMicrofonator**. Configure o modo de voz para pressionar para falar e confira a tecla em **Teclado/Mouse → Comunicação**. Se a entrada não aparecer, deixe o app aberto e reinicie o jogo para que ele releia a lista de dispositivos.
5. Com o CS2 em foco, toque no atalho. Toque novamente para parar. Outro atalho troca o clipe sem fechar a voz. Pelo botão da janela, volte ao jogo antes do fim da contagem.

Se quiser misturar sua voz aos clipes, selecione o **microfone físico** em **Configurações** e salve. Os dispositivos padrão do sistema são preservados. Fechar a janela oculta o app; reabra pelo ícone na bandeja do GNOME. **Sair** encerra o loop, libera a tecla e remove a entrada virtual. A bandeja no GNOME requer a extensão **AppIndicator**, incluída no Ubuntu padrão.

Os clipes são copiados para `${XDG_DATA_HOME:-$HOME/.local/share}/io.github.jmicrofonator.JMicrofonator/clips`, ao lado de `catalog.json`. Depois de importar, você pode mover os arquivos originais.

### Mapear teclado e mouse

- **Controle de voz:** a captura usa a posição física da tecla. Você também pode digitar um código Linux como `KEY_RIGHTCTRL`, `KEY_102ND`, `KEY_KPENTER` ou `KEY_MUTE`. Teclas reservadas ou tratadas pelo firmware podem não chegar à janela; a disponibilidade no CS2 depende de o jogo reconhecer o controle.
- **Atalhos de teclado:** a captura usa nomes XKB para distinguir setas, teclado numérico, pontuação, teclas multimídia e modificadores. Se uma tecla não chegar à janela, digite o nome XKB (por exemplo, `KP_Enter` ou `XF86AudioMute`). O GNOME ainda pode recusar ou reservar a combinação.
- **Botões do mouse:** `Mouse1` é o esquerdo, `Mouse2` é o direito, `Mouse3` é o clique da roda, `Mouse4` e `Mouse5` são os laterais, e `Mouse6` a `Mouse8` são os botões adicionais que o dispositivo expõe como botões de mouse. Girar a roda não equivale a um botão mantido pressionado.

Para **usar o mouse como atalho global de clipe** ou capturar botões laterais, selecione-o em **Configurações → Mouse para atalhos globais** e salve. O Wayland não oferece botões do mouse pelo portal `GlobalShortcuts`; o JMicrofonator lê apenas os botões do dispositivo selecionado, sem interceptar o clique nem monitorar o teclado. Dentro da janela do app, esses botões não disparam clipes.

Nos pacotes nativos, clique em **Permitir leitura permanente** e confirme uma vez na solicitação administrativa. A regra do `udev` dá leitura somente à sua conta e ao dispositivo escolhido. Ela continua valendo após reiniciar ou reconectar o mouse. Se o mouse não tiver número de série, reconecte-o na mesma porta. Para revogar, remova `/etc/udev/rules.d/99-jmicrofonator-mouse-<seu UID>.rules`, recarregue as regras com `sudo udevadm control --reload-rules` e reconecte o dispositivo.

Para conceder leitura **temporária** pelo terminal, rode o comando abaixo e clique em **Reconectar mouse** no app:

```sh
# Substitua o caminho pelo exibido na lista do app.
sudo setfacl -m "u:$USER:r--" "$(readlink -f '/dev/input/by-id/SEU-MOUSE-event-mouse')"
```

O comando `setfacl` faz parte do pacote `acl`. A permissão pode precisar ser concedida novamente após reconectar o mouse ou reiniciar. Se quiser usar um lateral **apenas como controle de voz** sem conceder leitura, digite `Mouse4` ou `Mouse5` e autorize o push-to-talk pelo portal.

## Desenvolvimento

Use Node.js 22.12+ (ou uma LTS posterior), npm e Rust estável via rustup. Na sessão gráfica do GNOME:

```sh
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev libpulse-dev libdbus-1-dev libxkbcommon-dev \
  pipewire-pulse xdg-desktop-portal-gnome
npm ci
```

Se o `.deb` ainda não estiver instalado, cadastre a identidade local usada pelos portais antes de executar em desenvolvimento. Rode isto na raiz do projeto:

```sh
desktop_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
desktop="$desktop_dir/io.github.jmicrofonator.JMicrofonator.desktop"
mkdir -p "$desktop_dir"
if [ ! -e "$desktop" ]; then
  sed "s|^Exec=.*|Exec=/usr/bin/env npm --prefix \"$PWD\" run tauri dev|" \
    src-tauri/linux/portal.desktop > "$desktop"
fi
npm run tauri dev
```

Para gerar o pacote:

```sh
npm run tauri build -- --bundles deb
```

## Publicar uma versão

Em **Actions → Release → Run workflow**, a execução manual compila e disponibiliza os pacotes Linux, o protótipo Windows e `SHA256SUMS` na página da execução, sem criar uma Release.

Para publicar, mantenha a versão do Tauri, do Cargo e do npm sincronizada, incluindo os arquivos de lock. Faça commit dessas mudanças e envie a tag correspondente:

```sh
git tag v0.1.2
git push origin v0.1.2
```

Substitua `0.1.2` pela versão do commit. O workflow recusa uma tag que não corresponda ao `version` em `src-tauri/tauri.conf.json`. A Release só fica pública depois que todos os pacotes Linux, o protótipo Windows e os checksums forem anexados.

## Validação no Ubuntu

Na sessão alvo, a captura de **JMicrofonator** confirmou repetições completas, troca de clipe e silêncio após a parada. Verificamos também o carregamento da mistura opcional do microfone físico e a remoção da entrada ao sair, com os dispositivos padrão preservados. Os quatro formatos foram reabertos a partir do catálogo depois de mover os originais. O binário extraído do `.deb` iniciou e encerrou normalmente.

**Pendente: teste de ponta a ponta no CS2 com autorização do teclado no GNOME e outro jogador.** O sucesso de `BindShortcuts` e a captura local de áudio, por si sós, não confirmam que o CS2 recebe o pressionar e o soltar ou que transmite pelo chat.

### Protótipo

Use um clipe local. Feche o app principal para liberar a saída virtual e configure **V** como tecla de voz do CS2. O exemplo solicita apenas o dispositivo de teclado pelo portal `RemoteDesktop`.

```sh
cargo run --manifest-path src-tauri/Cargo.toml --no-default-features \
  --example prototipo -- "/caminho/clipe.wav"
```

O protótipo solicita `CTRL+SHIFT+F8` e usa a combinação que o GNOME atribuir. `Ctrl+C` encerra. Para isolar uma possível falha, passe `--somente-atalho` em vez do caminho, ou acrescente `--somente-audio` depois do caminho. Para checar a entrada virtual fora do jogo, selecione **JMicrofonator** como fonte em um gravador; o nome interno na API PulseAudio é `jmicrofonator`.

### Roteiro de aceite no CS2

| Cenário | Resultado esperado |
| --- | --- |
| Com o jogo em foco, tocar uma vez e manter o atalho abaixado por um instante | Outro jogador ouve pelo menos duas repetições completas e a voz permanece aberta mesmo depois de soltar o atalho. |
| Tocar o mesmo atalho outra vez | O áudio para e o indicador de voz do jogo fecha. |
| Repetir a parada durante o atraso inicial, durante o áudio e perto do fim do clipe | Nenhum áudio reinicia nem fica tecla presa. Use um atraso maior para testar o primeiro caso. |
| Disparar outro clipe enquanto o primeiro toca | Só o segundo toca; o indicador de voz não fecha entre os clipes. |
| Usar **Parar**, **Sair**, revogar a sessão de teclado ou provocar uma falha de leitura | O loop termina. Autorize novamente após revogação; após corrigir uma falha de áudio, teste novo disparo. |
| Selecionar um microfone físico no app e falar durante o loop | O outro jogador ouve os clipes e a voz, mantendo o padrão do sistema. |
| Reiniciar com dois atalhos e os arquivos originais movidos; depois editar um dos atalhos | Os dois clipes permanecem disponíveis. O atalho antigo para de disparar e apenas o novo funciona. |
