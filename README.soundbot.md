# TeamSpeak Soundbot

Painel web e bot de áudio para TeamSpeak 6. O backend usa Fastify, SQLite, FFmpeg, Opus e um cliente de voz real. O frontend usa React, Vite, Tailwind e TanStack Query.

## Estado do projeto

Há uma implementação inicial executável de conexão, upload de áudio, comandos, fila e transmissão. **A transmissão ainda não foi validada em um servidor TeamSpeak 6 real neste ambiente.** Consulte [roadmap.md](roadmap.md) para o que foi concluído e o que falta. Recursos pedidos em `instructions.md` como TTS, tokens de API, eventos automáticos em tempo real e edição completa de configurações ainda não estão prontos.

## Instalação com Docker

1. `cp .env.example .env`
2. Preencha `TS_HOST`, `ADMIN_PASSWORD` e `JWT_SECRET`. Use uma senha forte e um segredo aleatório longo.
3. `docker compose up -d --build`
4. Acesse `http://127.0.0.1:8080`.

O usuário inicial é o valor de `ADMIN_USERNAME` (padrão: `admin`). A senha acompanha `ADMIN_PASSWORD` a cada inicialização do backend, inclusive quando o banco já existe. Após mudar o `.env`, recrie o serviço com `docker compose up -d --build`. O painel usa HTTP na rede local por padrão; se você configurar um proxy HTTPS, defina `COOKIE_SECURE=true` para exigir cookies apenas em HTTPS.

`WEB_BIND_ADDRESS` fica em `127.0.0.1` por padrão. Para uma rede privada como ZeroTier, use o IP privado da interface. O backend não publica porta. O servidor TeamSpeak existente não é alterado.

## Desenvolvimento

Node 24, FFmpeg e FFprobe são necessários. No macOS com Homebrew, instale os dois últimos com `brew install ffmpeg`; confirme com `ffmpeg -version` e `ffprobe -version`. Na raiz do projeto, crie `.env` a partir de `.env.example` e defina `ADMIN_USERNAME`, `ADMIN_PASSWORD` e `JWT_SECRET`. Execute `npm ci`. Em um terminal, execute `npm run dev:server`; em outro, `npm run dev:web`. Acesse `http://localhost:5173`. O comando local carrega o `.env`, usa `NODE_ENV=development` e grava banco, sons, identidade, vídeos e thumbnails em `apps/server/data/`. O caminho relativo `DATA_PATH` do `.env` é resolvido a partir de `apps/server`, independentemente do diretório de execução. No Docker, o mesmo diretório é montado em `/app/apps/server/data`. Reinicie o backend após alterar a senha no `.env`.

## Uso

Entre com o administrador, envie arquivos de áudio pelo Soundboard, crie um comando associado em Comandos e reproduza pela interface ou por `/pentelho nome` no chat do TeamSpeak. A API está em `/docs` e requer cookie de sessão nas rotas protegidas. Backups devem incluir todo o diretório `apps/server/data/` (banco, sons, identidade, vídeos e thumbnails); copie o SQLite com o serviço parado ou use o comando `.backup` do SQLite.

Para enviar sons, abra **Soundboard**, selecione um ou mais arquivos `.mp3`, `.ogg` (Opus ou Vorbis), `.wav`, `.flac` ou `.m4a` (AAC ou ALAC), ou arraste-os para a área indicada e clique em **Enviar**. O painel mostra a quantidade selecionada e o resultado de cada arquivo. Se aparecer **“FFprobe não encontrado”**, instale FFmpeg como descrito acima e reinicie o backend. O backend verifica o conteúdo com FFprobe, salva a extensão e o MIME reais e respeita os limites operacionais tipados do backend. A prévia local depende dos formatos que o navegador consegue reproduzir; a transmissão para o TS6 é decodificada pelo FFmpeg.

## Music Player (implementação em andamento)

Instale `yt-dlp` localmente (`python3 -m pip install yt-dlp`) e confirme que `yt-dlp` está no `PATH`; no Docker ele é instalado no backend. Abra **Music Player**, pesquise por título/artista ou cole um link HTTPS do YouTube, YouTube Music ou Spotify. Escolha **Adicionar à fila** para fontes reproduzíveis. Os comandos de chat usam o prefixo configurado, por padrão `/pentelho`: `search <termo>`, `select <número>`, `play <termo ou URL>`, `playlist <URL>`, `queue`, `clearqueue`, `pause`, `resume`, `shuffle`, `skip` e `stop`. Sons locais e músicas usam a mesma fila.

O controle **Volume da música** no Music Player começa em 20% (default tipado de 20), aceita valores de 0 a 100% e é salvo no SQLite quando alterado. Ele afeta a música em reprodução imediatamente, sem mudar o volume dos sons locais. O painel recebe o progresso pelo WebSocket sem consultar novamente todos os endpoints a cada atualização.

Ao usar `/pentelho play`, `/pentelho select` ou `/pentelho playlist`, cada música adicionada aparece na página **Histórico** com o nome do usuário, o comando e o estado da reprodução. A migration `003_music_history_requests.sql` preserva os registros anteriores.

Se a busca falhar, o painel mostra o erro do `yt-dlp`. Verifique se a máquina ou o container consegue resolver e acessar `www.youtube.com`. O tempo máximo de busca é 8 segundos por padrão (default `musicDefaults.searchTimeoutSeconds`). A busca usa metadados resumidos para evitar consultar cada vídeo individualmente.

O Spotify é opcional. Defina `SPOTIFY_CLIENT_ID` e `SPOTIFY_CLIENT_SECRET` no `.env`, reinicie o backend e habilite `spotifyEnabled` por `PATCH /api/settings` para pesquisa e metadados. As credenciais devem ser de um app no [Spotify Developer Dashboard](https://developer.spotify.com/dashboard). A API não fornece áudio para transmissão, e os resultados Spotify aparecem como metadados, sem botão de reprodução. Consulte a [política do Spotify](https://developer.spotify.com/policy/) antes de integrar dados Spotify a outros serviços. O limite atual da busca Spotify no modo de desenvolvimento é 10 resultados por chamada. Links de álbum podem ser importados como metadados, sujeitos à paginação da API.

No Raspberry Pi, atualize o código e execute `docker compose up -d --build`. Faça backup do diretório `apps/server/data/database` antes da atualização. A migration `002_music.sql` cria novas tabelas sem apagar sons ou comandos existentes. A rede Docker permanece igual. O volume de dados agora usa `./apps/server/data:/app/apps/server/data`. Em outra instalação que ainda use `data/` na raiz, pare o backend e migre esses arquivos para `apps/server/data/` e configure somente `DATA_PATH` no `.env` conforme `.env.example` antes de reiniciar; não sobrescreva um banco de destino existente sem backup. A reprodução depende de acesso de rede ao YouTube e de a extração e transmissão serem autorizadas. Ducking ainda não está implementado: sons locais e músicas tocam em sequência na fila única. Pesquisa YouTube Music usa a busca de vídeos do YouTube com o termo “music”; os resultados são abertos pelo domínio Music. Ainda é necessário validar a transmissão em um TS6 real e o build Docker em ARM64.

## Conectar o bot ao seu servidor TeamSpeak 6

O bot entra como **cliente de voz** no servidor TS6 que você já possui. Ele não instala nem inicia outro servidor. Faça primeiro o teste na sua máquina:

1. Descubra o endereço e a **porta de voz** usados para conectar pelo cliente TeamSpeak. Em uma instalação padrão, a porta é `9987`. Use um IP ou domínio alcançável **a partir da máquina que roda o bot**. Se o servidor TS6 estiver na mesma máquina, normalmente `127.0.0.1` serve.
2. Abra o arquivo `.env` na raiz do projeto e preencha estes campos (substitua os valores de exemplo):

   ```env
   TS_HOST=192.168.1.50
   TS_PORT=9987
   TS_PASSWORD=
   TS_CHANNEL_PASSWORD=
   ```

   `TS_HOST` contém somente o host, sem `ts3server://`, `http://` ou `:porta`. Coloque a porta separadamente em `TS_PORT`. Use `TS_PASSWORD` apenas se o **servidor** exigir senha. O campo persistido `channel` de `PATCH /api/settings` é o nome do canal inicial; deixe vazio para usar o canal padrão do servidor. Se esse canal exigir senha, preencha `TS_CHANNEL_PASSWORD`.

3. Salve o `.env`. Na raiz do projeto, inicie ou **reinicie** o backend com `npm run dev:server`. Ele lê o `.env` na inicialização e tenta conectar automaticamente quando `TS_HOST` está preenchido. Em outro terminal, inicie o painel com `npm run dev:web` e acesse `http://localhost:5173`.
4. No cliente TeamSpeak, procure pelo nome persistido em `botName` na lista de usuários. No painel, abra **TeamSpeak** para verificar o estado e os canais. Se o bot estiver desconectado, leia o erro no terminal do backend e use o botão **Conectar** depois de corrigir a configuração.
5. Para testar o chat, esteja **no mesmo canal do bot** e envie `/pentelho help` no chat do canal ou em uma mensagem privada para ele. Para testar áudio, envie um arquivo aceito pelo **Soundboard**, crie um comando associado e execute-o no chat do canal. Peça a outra pessoa no canal para confirmar se ouviu. A validação real de áudio neste projeto ainda está pendente.

O servidor deve permitir que o bot entre e fale no canal. Se houver restrições de grupos, conceda ao bot as permissões de entrar no canal, falar e inscrever-se nos canais para listar usuários. O [TS6 Roadie](https://github.com/knkwebservices/ts6-roadie#teamspeak-side-setup), que usa a mesma biblioteca de cliente de voz, documenta essas permissões como `i_channel_join_power`, `i_client_talk_power` e `i_channel_subscribe_power`.

### Se não conectar

- **`TS_HOST não configurado`**: preencha `TS_HOST` e reinicie o backend.
- **Timeout ou conexão recusada**: confirme IP/domínio, porta de voz, acesso à rede e firewall. O bot precisa alcançar o servidor TS6 a partir da máquina onde está rodando.
- **`udp send failed ... ERR_SOCKET_BAD_PORT`**: reinicie o backend com a versão atual do projeto. O cliente agora resolve domínios para IPv4 ou IPv6 antes de abrir o socket UDP; esse erro ocorria com domínios que só resolvem para IPv6.
- **Senha ou canal incorreto**: confira `TS_PASSWORD`, `TS_DEFAULT_CHANNEL` e `TS_CHANNEL_PASSWORD`; são campos distintos.
- **Permissão insuficiente ou bot fora do canal**: revise o grupo do bot e as permissões de entrada, fala e inscrição nos canais.
- **Bot aparece, mas ninguém ouve**: confirme que outro usuário está no mesmo canal e que o bot tem permissão de fala. Registre o erro do terminal; a transmissão com este projeto ainda precisa ser validada em um servidor TS6 real.

A identidade do bot fica em `apps/server/data/identity/bot.json` no modo local. Guarde esse arquivo: se ele for perdido, o servidor reconhecerá o bot como outro usuário e as permissões atribuídas à identidade antiga não serão preservadas.

## Reproduzir música dentro do TeamSpeak

1. Configure a conexão do bot conforme a seção anterior e inicie o backend. Para rodar na máquina, use `npm run dev:server`; no Raspberry Pi com Docker, use `docker compose up -d --build`. No modo local, instale `yt-dlp` e FFmpeg. No Docker, ambos já vêm no backend.
2. Entre no **mesmo canal de voz do bot** no TeamSpeak. Confira se ele aparece na lista de usuários e tem permissão para falar. Se necessário, use a página **TeamSpeak** do painel para conectá-lo ou movê-lo ao seu canal.
3. No chat do canal, envie `/pentelho play Love Is Gone`. O bot pesquisa uma fonte reproduzível do YouTube, adiciona a música à fila e começa a transmitir no canal. Você também pode enviar um link direto, por exemplo `/pentelho play https://www.youtube.com/watch?v=ID_DO_VIDEO`.
4. Para escolher um resultado antes de tocar, envie `/pentelho search Love Is Gone` e depois `/pentelho select 1` (ou outro número mostrado na resposta). Use `/pentelho queue` para ver a fila, `/pentelho skip` para pular e `/pentelho stop` para interromper. `/pentelho pause` e `/pentelho resume` controlam a música atual.

Também é possível pesquisar na página **Music Player** do painel e clicar em **Adicionar à fila**; o áudio será transmitido pelo bot no canal em que ele estiver. Links e resultados do Spotify fornecem metadados, mas não áudio para o TeamSpeak. Se a busca retornar erro de DNS, timeout ou `yt-dlp`, verifique o acesso do backend a `www.youtube.com` e consulte os logs do terminal ou de `docker compose logs teamspeak-soundbot-server`.

## Teste real obrigatório

1. Configure `TS_HOST`, porta e senhas no `.env`; defina o canal padrão em `PATCH /api/settings` (`channel`).
2. Inicie o Compose e verifique `/api/bot/status` após login.
3. Confirme que o bot aparece como cliente de voz no servidor TS6 e entra no canal esperado.
4. Envie um arquivo de áudio válido, crie um comando `teste` e digite `/pentelho teste` no chat do canal.
5. Confirme com outro usuário que o áudio é ouvido, depois teste parar, fila e reconexão.
6. Reinicie os containers e confirme identidade, arquivos de áudio e comandos preservados.
7. Repita em Raspberry Pi 5 ARM64 e em AMD64. Registre a versão do servidor TS6, arquitetura, logs e resultado.

O pacote de protocolo foi obtido do projeto [TS6 Roadie](https://github.com/knkwebservices/ts6-roadie), licença MIT, e está em `vendor/`. Consulte `THIRD_PARTY_NOTICES.md`. O TS6 Roadie relata validação em um servidor TS6 beta12.1, mas isso não substitui o teste deste projeto.

## Configuração por responsabilidade

O `.env` contém infraestrutura e credenciais; preferências administrativas são persistidas no SQLite. Veja [docs/configuration.md](docs/configuration.md) para a lista completa, constantes, defaults, API e procedimento de migração. Atualize uma instalação primeiro com o `.env` legado para preservar os valores antes de removê-los. Não mova os arquivos: `DATA_PATH=./data` mantém `apps/server/data`.
