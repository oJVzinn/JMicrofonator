# JMicrofonator

Soundboard desktop em Tauri 2 para Ubuntu 26.04.1, GNOME 50, Wayland e PipeWire. Cada clipe toca em loop na entrada virtual **JMicrofonator**. Um toque pressiona a tecla de voz; outro toque no mesmo atalho encerra o loop e solta a tecla.

## Instalar e usar

```sh
sudo apt install ./src-tauri/target/release/bundle/deb/JMicrofonator_0.1.2_amd64.deb
```

1. Abra o **JMicrofonator** antes do CS2. Em **Configurações → Controle de voz do CS2**, clique em **Capturar** e pressione a mesma tecla física ou botão que você usa para falar no jogo. Por padrão, o app usa **V**, espera **150 ms** depois de pressioná-la e dá **2 s** para voltar ao jogo ao tocar pela janela.
2. Clique em **Autorizar teclado** ou **Autorizar mouse**, conforme o controle de voz escolhido, e confirme no GNOME. Se o GNOME encerrar a sessão ou você trocar o tipo do controle de voz, autorize novamente.
3. Importe um WAV, MP3, FLAC ou Ogg Vorbis. Em **Editar**, ajuste o volume e capture ou digite um atalho, como `CTRL+SHIFT+F8` ou `Mouse4`. O GNOME decide quais atalhos de teclado ficam disponíveis. O app mostra a atribuição retornada e aguarda o primeiro disparo para confirmá-la. `Ctrl+Alt+F1` a `F12` ficam bloqueados porque trocam de terminal no GNOME.
4. No CS2, abra **Configurações → Áudio → Dispositivo de entrada de voz** e selecione **JMicrofonator**. Configure o modo de voz para pressionar para falar e confira a tecla em **Teclado/Mouse → Comunicação**. Se a entrada não aparecer, deixe o app aberto e reinicie o jogo para que ele releia a lista de dispositivos.
5. Com o CS2 em foco, toque no atalho. Toque novamente para parar. Outro atalho troca o clipe sem fechar a voz. Pelo botão da janela, volte ao jogo antes do fim da contagem.

Se quiser misturar sua voz aos clipes, selecione o **microfone físico** em **Configurações** e salve. Os dispositivos padrão do sistema são preservados. Fechar a janela oculta o app; reabra pelo ícone na bandeja do GNOME. **Sair** encerra o loop, libera a tecla e remove a entrada virtual. A bandeja no GNOME requer a extensão **AppIndicator**, incluída no Ubuntu padrão.

Os clipes são copiados para `${XDG_DATA_HOME:-$HOME/.local/share}/io.github.jmicrofonator.JMicrofonator/clips`, ao lado de `catalog.json`. Depois de importar, você pode mover os arquivos originais.

### Mapear teclado e mouse

- **Controle de voz:** a captura usa a posição física da tecla. Você também pode digitar um código Linux como `KEY_RIGHTCTRL`, `KEY_102ND`, `KEY_KPENTER` ou `KEY_MUTE`. Teclas reservadas ou tratadas pelo firmware podem não chegar à janela; a disponibilidade no CS2 depende de o jogo reconhecer o controle.
- **Atalhos de teclado:** a captura usa nomes XKB para distinguir setas, teclado numérico, pontuação, teclas multimídia e modificadores. Se uma tecla não chegar à janela, digite o nome XKB (por exemplo, `KP_Enter` ou `XF86AudioMute`). O GNOME ainda pode recusar ou reservar a combinação.
- **Botões do mouse:** `Mouse1` é o esquerdo, `Mouse2` é o direito, `Mouse3` é o clique da roda, `Mouse4` e `Mouse5` são os laterais, e `Mouse6` a `Mouse8` são os botões adicionais que o dispositivo expõe como botões de mouse. Girar a roda não equivale a um botão mantido pressionado.

Para **usar o mouse como atalho global de clipe** ou capturar botões laterais, selecione-o em **Configurações → Mouse para atalhos globais** e salve. O Wayland não oferece botões do mouse pelo portal `GlobalShortcuts`; o JMicrofonator lê apenas os botões do dispositivo selecionado, sem interceptar o clique nem monitorar o teclado. Dentro da janela do app, esses botões não disparam clipes. Se o mouse estiver marcado **sem permissão de leitura**, clique em **Permitir leitura** e confirme no Ubuntu. Esse acesso vale só para o dispositivo escolhido. Se preferir conceder pelo terminal, rode o comando abaixo e clique em **Reconectar mouse** no app:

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
