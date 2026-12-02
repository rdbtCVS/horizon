# Horizon no Xbox Dev Mode

## Auditoria do fork

Base auditada: `MHoshi1/horizon`, commit `8c402229c92778294e2a729623355f8427372a3c`.

| Área | Código e implicação para UWP |
| --- | --- |
| Pontos de entrada | `crates/horizon-game/src/main.rs` contém o executável `horizon-client` e chama `horizon_game::main`. `horizon-client` é a biblioteca de jogo e controla o loop de janelas com `winit` em `game.rs`. `horizon-client-lib` expõe sistemas compartilhados. O launcher GPUI tem workspace independente em `launcher/` e inicia executáveis externos. |
| Build | O workspace declara Rust mínimo 1.95 e os workflows leem `tools/ci/rust-version`. `.cargo/config.toml` configura aliases e `-Zthreads=8`. Os `build.rs` do jogo e do launcher cuidam de recursos Windows, o do cliente gera a API de mods, e o do preparador reúne entradas dos exportadores. `game-build.yml`, `launcher.yml` e `ci.yml` cobrem Windows desktop. A etapa `exporters` usa dados produzidos no host. |
| APIs de desktop | `horizon-client`, `horizon-client-input`, `horizon-client-lib` e `horizon-client-render` dependem de `winit`. Há subprocessos em `launcher/src/process`, `horizon-prepare/src/java.rs` e na feature `runtime-process` de mods. `launcher/src/sources.rs` também chama um processo para criar junções. O port precisa chamar o jogo em processo e isolar esses caminhos. |
| Dependências nativas | No desktop, o `libmimalloc-sys` vendorizado usa `cc` para compilar um wrapper C++17 em MSVC. O alvo UWP usa o alocador de sistema e exclui tanto `mimalloc` quanto `libmimalloc-sys` do grafo. O cliente usa `cpal` 0.16 e `gilrs` 0.11 com features de áudio e controle. A compatibilidade dos imports dessas dependências, de TLS e dos componentes de mods requer compilação e inspeção de PE. O downloader desktop usa reqwest configurado com rustls e ureq com a feature TLS. |
| Apresentação | O renderer usa wgpu 30.0.1. No Windows desktop, `gfx/device.rs` em geral tenta Vulkan antes de DX12 em Auto. O HAL local oferecia `HWND`, DirectComposition e SwapChainPanel. O jogo chamava `create_surface` com a janela de `winit`. O HAL também carrega D3D12, DXGI e o compilador de shaders dinamicamente, caminhos que precisam de verificação sob AppContainer. |
| Assets | `launcher/src/minecraft_versions.rs` lê o manifesto oficial, `sources.rs` resolve a versão com hashes fixados e `mojang.rs` planeja cliente, bibliotecas, índice e objetos. `downloads` já oferece progresso e verificação de cache. O preparador também precisa do JAR do servidor e executa os exportadores com JDK 25. O cliente consome recursos preparados, além dos sons importados do índice. |

## Primeiro incremento

A seleção de GPU em `horizon-client-render` solicita somente DX12 por hardware no alvo UWP. Em `third_party/wgpu-hal`, o caminho UWP aceita um `RawWindowHandle::WinRt` com uma referência COM válida para a `CoreWindow`. Ele passa a fila de apresentação D3D12 para `IDXGIFactory2::CreateSwapChainForCoreWindow`, usa alpha opaco e desativa tearing. A configuração reaproveita a espera da fila de apresentação e `ResizeBuffers` existentes. O desktop continua com o loop de `winit`.

Passe `--target x86_64-uwp-windows-msvc` ao Cargo. O alvo informa `target_vendor = "uwp"`, `target_abi = "uwp"` e `target_env = "msvc"`. As dependências condicionais e o código do port usam o vendor para distinguir UWP de Windows desktop.

O renderer agora aceita `RenderWindow::CoreWindow` e dimensões físicas entregues pelo host. Inicialização, recuperação de superfície, troca do renderer e compositor usam a mesma conversão de handle. A superfície DX12 retém sua referência COM. A geração de quadros em thread separada segue disponível para a janela desktop. O caminho CoreWindow apresenta pelo renderer principal.

## Manifesto 26.3

Em 2026-12-01, a entrada `26.3` de `https://piston-meta.mojang.com/mc/game/version_manifest_v2.json` apontou para o JSON de SHA-1 `754b6bcf687e94523b96959bb4b55345144b4c70`. O JAR listado tem 41.483.720 bytes e SHA-1 `e877b6a07acd633fb3bb475002175cec036e7b87`, igual ao de `research-lock.json`. O índice 34 tem 597.235 bytes e SHA-1 `68d5b466a6b00596cc86778190e8d175557cb739`. Os SHA-1 dos dois JSONs e o tamanho do índice foram conferidos.

O JSON atualizado difere do JSON principal fixado em `assetIndex`, `arguments` e `libraries`. A publicação troca as coordenadas de `lwjgl-freetype` de `3.4.3` para `3.4.3-mojang-2.15.0`, inclusive os artefatos nativos listados. A aceitação do novo JSON pelo preparador depende de verificar essa alteração. Os pins do fork seguem os da revisão auditada.

## Execução no Xbox

- O dispatcher da `CoreWindow` entrega foco, fechamento e ciclo de suspensão ao loop do jogo. Eventos WinRT de teclado alimentam o mapeamento físico, a navegação e a entrada de caracteres. O ponteiro usa posições físicas nos menus e movimento relativo de `MouseDevice` durante a captura. A feature `controllers` mantém o Gamepad WinRT no mesmo loop.
- Na suspensão, o cliente libera a saída de áudio e enfileira um save com flush no servidor integrado, incluindo o servidor em carregamento. O trabalho executa entre ticks e encerra a deferral ao terminar. O servidor aguarda a retomada antes de continuar os ticks. Na retomada, a saída CPAL/WASAPI usa a política existente de até cinco novas tentativas se a primeira abertura falhar.
- O transporte de descoberta de serviços Minecraft, o POST de entrada em servidores Java e o login Microsoft no Xbox usam WinRT HTTP.
- A descoberta LAN usa UDP multicast e tenta restabelecer o socket no UWP após falha da interface. A hospedagem mantém o listener TCP e reabre o socket de anúncios LAN quando o envio falha. Teste descoberta, hospedagem e reconexão após mudar de rede no console.

### Conta Offline

No menu principal do Xbox, selecione **Offline Account** para jogar em mundos locais ou na LAN. O build aceita `HORIZON_MSA_CLIENT_ID` ausente ou vazio. Nesse caso, **Java Sign-In** informa que o ID precisa ser configurado para login Microsoft.

A conta offline usa o nome local persistente do Horizon e deriva o UUID Java v3 de `OfflinePlayer:<nome>`. O jogo grava o perfil em `LocalFolder/launch-session.json` com `user_type` igual a `offline` e `access_token` vazio. Com o jogo fechado, você pode editar o campo `name` nesse arquivo. O jogo recalcula o UUID ao abrir. Mudar de nome também muda a identidade usada nos mundos e na LAN.

A opção fica selecionada na próxima abertura e pula o cofre e as verificações online. Use **Java Sign-In** no menu para voltar à conta Microsoft quando houver um ID configurado. O downloader oficial e servidores Java em modo online exigem uma sessão Microsoft válida. O jogo offline carrega os recursos preparados que já estão no pacote.

### Entrar com uma conta Java no Xbox

1. Na compilação, configure `HORIZON_MSA_CLIENT_ID` com o ID público do aplicativo Microsoft Entra ID autorizado para o fluxo de código de dispositivo e aprovado para acesso às APIs do Minecraft. Use a mesma configuração descrita para o launcher. [Registro e aprovação do aplicativo](microsoft-account.md)
2. No menu principal, escolha **Java Sign-In**. No telefone ou computador, abra o endereço Microsoft mostrado na TV, digite o código exibido e conclua o login com a conta que possui Minecraft Java Edition.
3. O cliente troca a autorização por credenciais Xbox Live, XSTS e Minecraft, verifica titularidade e perfil e publica a sessão em `LocalFolder/launch-session.json`. O leitor compartilhado consome e remove esse arquivo. O downloader 26.3 e novas conexões Java usam a sessão ativa em memória.
4. O token de renovação Microsoft fica no `PasswordVault` do aplicativo. Na próxima abertura, o cliente usa o cofre para obter uma nova sessão. Durante o jogo, a renovação começa cinco minutos antes da expiração informada pelo serviço. Se o cofre recusar a gravação, o menu informa que a conta vale só para a sessão atual. Se a renovação tiver sido revogada, o menu pede um novo login.

Uma integração externa autorizada também pode entregar uma sessão legítima em `LocalFolder/launch-session.json` no formato do launcher desktop (`name`, `uuid`, `access_token`, `user_type` e `xuid`). `expires_at` em segundos Unix é opcional. O arquivo tem validade de dois minutos, é consumido uma vez e o Xbox verifica o perfil, a titularidade e a expiração. A sessão importada expira sem renovação própria. Evite incluir o arquivo no staging ou no pacote.

### Cache de downloads

Com uma sessão Java aceita, a thread WinRT verifica titularidade e faz o cache em `LocalFolder/minecraft`. O resolvedor consulta o manifesto oficial e usa o documento primário fixado no fork quando a publicação atual diverge dos hashes aceitos. JAR, índice, objetos e bibliotecas Windows do manifesto são verificados por SHA-1 e tamanho em transferências de 64 KiB com um arquivo ativo por vez. A notificação no menu principal exibe progresso ou falha. Após uma interrupção, inicie o jogo com nova sessão válida para reaproveitar os arquivos verificados. O arquivo em andamento é baixado novamente.

O cache contém artefatos de origem. O cliente continua a carregar os recursos preparados de `resources/26.3` do pacote. A preparação usa JDK 25 no host de build.

## Preparação privada e empacotamento

O caminho UWP de `horizon-client::entry::prepare` aponta `--resources` para `resources/26.3` em `Package::Current().InstalledLocation()`. O diretório de jogo e o de logs são inicializados a partir de `ApplicationData::Current().LocalFolder()`. Esse caminho deixa de usar o holder desktop e constrói os argumentos sem `std::process::Command`. A rede e o áudio ainda precisam ser exercitados no AppContainer do Xbox.

### Preparar no Windows

No Developer PowerShell do Visual Studio, com SDK UWP x64, Python e JDK 25, defina `$MinecraftDir` para a instalação 26.3 da sua conta e `$ServerJar` para o JAR oficial do servidor correspondente aos pins do fork. Gere e confira a árvore de recursos na máquina de build.

```powershell
$Prepared = Join-Path $PWD ".local\xbox-prepared\26.3"
cargo run --locked --release -p horizon-prepare -- --prepare --complete --minecraft-dir $MinecraftDir --server-jar $ServerJar --output $Prepared
cargo run --locked --release -p horizon-prepare -- --check --output $Prepared
```

O staging inclui os recursos preparados no pacote local, que o Xbox lê diretamente da instalação. Mantenha o AppX, a árvore preparada e os arquivos de origem privados e fora do Git. Java roda na preparação do host Windows.

### Compilar, montar e assinar

Instale o conjunto MSVC x64, as ferramentas C++ para UWP, o Windows SDK x64 com as bibliotecas UWP e o Windows App Certification Kit. O alvo Rust Tier 3 exige nightly com `rust-src`.

Confira o ambiente antes de compilar. No **x64 Native Tools Command Prompt**, execute `where cl.exe`, `where lib.exe` e `where link.exe`. Para executar o roteiro abaixo, use o Developer PowerShell x64. O `LIB` desse ambiente precisa apontar para as bibliotecas x64 do MSVC e do Windows SDK, incluindo `mincore.lib`. O alvo Rust já passa `/APPCONTAINER` e `mincore.lib` ao linker.

```powershell
Get-Command cl.exe, lib.exe, link.exe, rc.exe, dumpbin.exe, MakeAppx.exe, SignTool.exe
$env:LIB -split ';' | Where-Object { $_ -and (Test-Path (Join-Path $_ 'mincore.lib')) }
rustup toolchain install nightly --component rust-src
rustc +nightly --print cfg --target x86_64-uwp-windows-msvc
cargo +nightly tree --locked --target x86_64-uwp-windows-msvc -p horizon-game -i ring
```

O grafo UWP mantém `ureq 2.12.1 → rustls 0.23.46 → ring 0.17.14` para caminhos HTTPS que ainda usam `ureq`. O login, a entrada em servidores e o downloader UWP usam WinRT HTTP. O grafo UWP exclui `mimalloc` e `libmimalloc-sys`. O desktop continua com a versão vendorizada de mimalloc.

O `ring` publicado no Cargo usa objetos assembly pré-gerados para Windows x64 e o `cc` compila o código C e arquiva os objetos com as ferramentas MSVC. Essa etapa não exige NASM ou Perl. No Linux, `cargo check` para UWP parou nesse script por falta de `lib.exe`. Se ocorrer no Windows, reabra o ambiente x64 e confira o executável encontrado e os overrides `CC` e `AR`. Mantenha o backend TLS e as features do desktop para reproduzir o grafo verificado.

Para habilitar o login Microsoft, defina o ID público do aplicativo aprovado antes do build. Pule a atribuição abaixo para compilar apenas com a opção offline disponível. Confirme que o comando termina com sucesso antes de usar o executável no staging.

```powershell
$env:HORIZON_MSA_CLIENT_ID = "<ID público do aplicativo Microsoft aprovado>"
cargo +nightly build -Z build-std=std,panic_abort --locked --release --target x86_64-uwp-windows-msvc -p horizon-game --bin horizon-client

$Exe = "target\x86_64-uwp-windows-msvc\release\horizon-client.exe"
dumpbin /headers $Exe
dumpbin /imports $Exe
```

Confira o PE32+ x64, o bit AppContainer e a lista de imports. Selecione em `Cert:\CurrentUser\My` um certificado com chave privada, EKU de assinatura de código e Subject igual ao Publisher do manifesto (`CN=Horizon Xbox Dev` por padrão). Defina `$SigningThumbprint` com o thumbprint desse certificado. Use um diretório novo por tentativa para o staging, o pacote e o relatório.

```powershell
$Run = Join-Path ".local" ("xbox-" + [guid]::NewGuid().ToString("N"))
$Stage = Join-Path $Run "stage"
$Package = Join-Path $Run "Horizon-x64.appx"
$Report = Join-Path $Run "Horizon-wack.xml"
python tools/stage_xbox_uwp.py --exe $Exe --resources $Prepared --output $Stage
MakeAppx.exe pack /d $Stage /p $Package
SignTool.exe sign /fd SHA256 /sha1 $SigningThumbprint $Package
SignTool.exe verify /pa /v $Package
python tools/stage_xbox_uwp.py --validate-package $Package --report $Report
```

O staging confere arquitetura, AppContainer e versão dos recursos preparados. A última etapa invoca o Windows App Certification Kit no host Windows. Use um Developer PowerShell elevado para a validação e acrescente `--appcert "C:\caminho\appcert.exe"` se o kit estiver fora do PATH e da instalação padrão. Abra o XML e confira o resultado **Supported API** e o resultado geral do pacote. O retorno do comando e a presença do XML, por si sós, não demonstram aprovação. Chamadas resolvidas dinamicamente e o comportamento no Xbox exigem validação no console. A versão mínima do manifesto é `10.0.19041.0`. [Documentação do SDK](https://learn.microsoft.com/pt-br/windows/uwp/debug-test-perf/windows-app-certification-kit)

No Xbox em Dev Mode, use a URL de Remote Access exibida no Dev Home. No Xbox Device Portal, abra **My games & apps**, selecione **Add**, envie o pacote e inclua as dependências exigidas pelo SDK. A instalação depende de o console aceitar a assinatura.

### Checklist no console

- Ativar pelo Dev Home, confirmar o primeiro frame e verificar o acesso aos recursos do pacote e a persistência dos saves em `LocalFolder`.
- Alternar foco, suspender e retomar durante o menu e durante um mundo. Suspender também durante o carregamento de um mundo. Reabrir o save e confirmar gravação, retomada de áudio e recuperação do dispositivo.
- Testar 720p, 1080p e 4K, incluindo redimensionamento entre frames e uso prolongado de buffers de terreno, HUD, índices e uniforms com a validação de GPU ligada.
- Compilar sem o ID de cliente, selecionar **Offline Account**, testar singleplayer e LAN e reiniciar para conferir a persistência do perfil.
- Entrar por código de dispositivo, reiniciar com o cofre preenchido e testar renovação, sessão expirada ou revogada e arquivo transitório inválido. Confirmar que o menu e o modo local continuam responsivos.
- Interromper o downloader, restaurar a rede, validar SHA-1 e tamanho e confirmar que arquivos íntegros são reutilizados.
- Conectar e desconectar Gamepad, teclado e mouse. Testar navegação, digitação, modificadores, rolagem, movimento e ações durante o jogo.
- Testar áudio após suspensão, descoberta e hospedagem LAN e conexão autenticada a um servidor Java.
