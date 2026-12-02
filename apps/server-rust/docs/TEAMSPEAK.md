# TeamSpeak 6 & Gerenciamento Automático de Canais — Especificação Completa

Este documento descreve **100% das funcionalidades do bot TeamSpeak** presentes no backend original em Node.js (`apps/server/src/`) e que devem existir em paridade total no backend Rust (`apps/server-rust/`).

---

## 1. Conexão UDP TeamSpeak 3/6 (`teamspeak.ts` + `honey-voice-client.ts`)

1. **Identidade persistente (`bot.json`)**:
   - Armazenada em `<DATA_DIR>/identity/bot.json` no formato `{ "identity": "<base64(d)>:<offset>" }` com permissão `0600`.
   - Upgrade automático de Proof-of-Work para `securityLevel >= 10` antes de conectar.
2. **Resolução de endereço (`voice-address.ts`)**:
   - Validação de `TS_HOST` (sem protocolo/porta) e `TS_PORT` (`1..=65535`).
   - Resolução DNS suportando IPv4 e IPv6 (preferindo IPv4 quando ambos existem).
3. **Handshake criptográfico completo**:
   - `Init1` (steps 0 → 1 → 2 → 3 com desafio RSA → 4 com `clientinitiv`), reutilizando a resposta/alpha em caso de pacotes step 3 duplicados.
   - Caminho **TS6 / TS3 Ed25519** (`initivexpand2` → `clientek` com assinatura P-256 → validação da assinatura da licença → derivação Ed25519 com bloco TS6 `Ts5Server = 8` preservando cofator 8 → AES-128-EAX).
   - Caminho **P-256 legado** (`clientinitiv`).
   - Envio de `clientinit` com `client_nickname`, `client_version`, `client_platform`, `client_version_sign`, `client_key_offset`, `client_default_channel`, `client_default_channel_password`, `client_server_password` (SHA-1 Base64) e `hwid`.
   - Recepção de `initserver` (`aclid`), desfragmentação de pacotes e descompressão **QuickLZ nível 1**.
   - Inscrição imediata em todos os canais (`channelsubscribeall`) após `initserver`.
4. **Keepalive, Reconexão e Desconexão**:
   - `Ping`/`Pong` periódico (5 s) e reenvio confiável de comandos sem `Ack`.
   - Reconexão automática com backoff exponencial (5 s até 60 s) quando desconectado inesperadamente (exceto desconexão intencional/idle).
   - Desconexão limpa enviando `clientdisconnect`.
5. **Diretório ao vivo & Informações para a Tela**:
   - Sincronização contínua de `channellist`, `notifycliententerview`, `notifyclientleftview`, `notifyclientmoved`.
   - Emissão de `teamspeak.channels.updated` via WebSocket sempre que canais/clientes mudam.
   - Emissão de `bot.connected`, `bot.disconnected`, `bot.channel.changed`.
   - Endpoints HTTP:
     - `GET /api/bot/status` (`connected`, `channelId`, `error`, `uptimeSeconds`)
     - `POST /api/bot/connect`, `POST /api/bot/disconnect`, `POST /api/bot/reconnect`
     - `POST /api/bot/join` (`clientmove clid=<self> cid=<target>`)
     - `POST /api/bot/leave` (move para o canal padrão configurado)
     - `GET /api/teamspeak/channels` (`[{ id, name, parentId }]`)
     - `GET /api/teamspeak/users` (`[{ id, uid, name, channelId }]`, excluindo o próprio bot)
6. **Envio de Voz e Mensagens**:
   - Envio de frames de voz OpusMusic (`codec = 5`).
   - Envio de respostas de chat (`sendtextmessage`) fragmentadas em blocos de 900 caracteres.

---

## 2. Gerenciamento Automático de Canais (`auto-channel.ts`)

### 2.1 Monitoramento via ServerQuery (Independente da Conexão de Voz)

- Conecta via **SSH (porta 10022)** ou **Raw TCP (porta 10011)** usando `TS_QUERY_HOST`, `TS_QUERY_PROTOCOL`, `TS_QUERY_PORT`, `TS_QUERY_SERVER_ID`, `TS_QUERY_USER`, `TS_QUERY_PASSWORD` e opcionalmente `TS_QUERY_HOST_FINGERPRINT` (`SHA256:...`).
- Executa `use sid=<id>`, `clientlist -uid` (filtrando apenas `client_type=0`, ou seja, usuários humanos/voz e excluindo clientes ServerQuery) e `channellist`.
- Permite detectar usuários nos canais mesmo com o bot desconectado da voz.

### 2.2 Máquina de Estados

Estados suportados:

- `DISABLED`
- `WAITING_FOR_USERS`
- `WAITING_JOIN_DELAY`
- `CONNECTING`
- `CONNECTED`
- `WAITING_IDLE_TIMEOUT`
- `MOVING_CHANNEL`
- `DISCONNECTING`
- `MANUALLY_DISCONNECTED`
- `ERROR`

### 2.3 Contrato de Status (`GET /api/auto-channel/status` e WS `auto_channel.status`)

```json
{
  "enabled": true,
  "state": "CONNECTED",
  "channelId": "3",
  "channelName": "Sala Principal",
  "channelUsers": 2,
  "serverUsers": 4,
  "channelChangeAt": null,
  "disconnectAt": null,
  "reconnectAt": null,
  "nextTarget": null,
  "lastReason": "Usuários presentes no canal"
}
```

### 2.4 Regras de Comportamento

1. **Inicialização (`main.rs`)**:
   - Inicia o loop de polling do `AutoChannelManager` (`pollIntervalSeconds`, padrão 10 s) com execução imediata do primeiro `tick()`.
   - Se `autoChannel.enabled == false` e `TS_HOST` estiver configurado, conecta o bot diretamente via `ts.connect()`.
   - Se `autoChannel.enabled == true`, o `AutoChannelManager` decide quando conectar e **para qual canal mover**.
2. **Seleção de Canal Alvo (`targets`)**:
   - Exclui canais listados em `ignoredChannels` (por `id` ou `name`).
   - Exclui o próprio bot (`ownUid`) e UIDs listados em `ignoredUids`.
   - Considera apenas canais com `count > 0`.
   - Ordenação:
     - `most_users`: maior número de usuários primeiro; empate resolvido por ordem numérica do `id`.
     - `first_available`: ordem numérica do `id`.
3. **Quando o bot está desconectado (`updateDisconnected`)**:
   - Se houver canais ocupados e nenhum timer ativo: entra em `WAITING_JOIN_DELAY`, agenda `waitSeconds = max(joinDelaySeconds, retrySeconds)`, define `reconnectAt` (ISO-8601) e `nextTarget`, emite `auto_channel.join_scheduled`.
   - Se todos os usuários saírem durante a espera: cancela timer, volta para `WAITING_FOR_USERS`, emite `auto_channel.join_cancelled`.
   - Ao expirar o delay (`joinExpired`):
     - Reconsulta o ServerQuery; se vazio, cancela.
     - Entra em `CONNECTING`, chama `ts.connect()`.
     - Tenta mover para o melhor canal alvo (`ts.join(target.id)`), percorrendo os alvos em ordem caso algum canal seja inacessível.
     - Ao entrar no canal alvo: zera `retrySeconds`, vai para `CONNECTED`, emite `auto_channel.target_selected` e `auto_channel.reconnected`.
     - Em erro: desconecta o bot, aplica backoff exponencial (`5s -> 10s -> ... -> 300s`), vai para `ERROR`, emite `auto_channel.error`.
4. **Quando o bot está conectado (`updateConnected`)**:
   - Se `count(currentChannel) > 0`: cancela eventual timer de idle (emitindo `auto_channel.idle_cancelled`) e mantém `CONNECTED`.
   - Se `count(currentChannel) == 0`: entra em `WAITING_IDLE_TIMEOUT`, define `channelChangeAt` (e `disconnectAt` se `disconnectWhenEmpty == true`), `nextTarget`, emite `auto_channel.idle_started`.
   - Ao expirar `idleTimeoutSeconds` (`idleExpired`):
     - Reconsulta o ServerQuery; se o canal voltou a ter usuários, aborta.
     - Emite `auto_channel.idle_expired`.
     - Se houver outro canal ocupado: entra em `MOVING_CHANNEL`, move via `ts.join(target.id)`, vai para `CONNECTED`, emite `auto_channel.channel_changed`.
     - Se não houver nenhum canal ocupado e `disconnectWhenEmpty == true`: entra em `DISCONNECTING`, desconecta o bot, vai para `WAITING_FOR_USERS`, emite `auto_channel.disconnected`.
5. **Controle Manual**:
   - `POST /api/bot/connect` / `POST /api/bot/reconnect` chamam `autoChannel.manualConnect()`.
   - `POST /api/bot/disconnect` chama `autoChannel.manualDisconnect()` (pausa o auto-channel em `MANUALLY_DISCONNECTED` até reconexão manual ou reativação nas configurações).
   - `PATCH /api/auto-channel/settings` persiste as novas configurações, cancela timers antigos, reajusta o intervalo de polling e dispara `tick()` imediato se ativado.

---

## 3. Sincronização WebSocket Inicial (`/ws`)

Ao estabelecer conexão autenticada em `/ws`, o backend envia imediatamente:

1. `{ "type": "bot.status", "payload": <BotStatus>, "at": "<ISO>" }`
2. `{ "type": "auto_channel.status", "payload": <AutoChannelStatus>, "at": "<ISO>" }`

Durante a operação, todos os eventos abaixo são transmitidos via broadcast:

- `bot.connected`, `bot.disconnected`, `bot.channel.changed`, `teamspeak.channels.updated`
- `auto_channel.status`, `auto_channel.user_detected`, `auto_channel.user_moved`, `auto_channel.user_left`, `auto_channel.join_scheduled`, `auto_channel.join_cancelled`, `auto_channel.target_selected`, `auto_channel.reconnected`, `auto_channel.channel_changed`, `auto_channel.idle_started`, `auto_channel.idle_cancelled`, `auto_channel.idle_expired`, `auto_channel.disconnected`, `auto_channel.error`

---

## 4. Comandos de Chat no TeamSpeak (`chat-handler.ts`)

- Escuta `notifytextmessage` (ignorando mensagens enviadas pelo próprio bot).
- Valida o prefixo configurado (`!pentelho`).
- Suporta comandos nativos (`help`, `sons`, `play`, `stop`, `pause`, `resume`, `shuffle`, `previous`, `repeat`, `seek`, `skip`, `volume`, `join`, `leave`, `queue`, `clearqueue`, `nowplaying`, `status`) e comandos personalizados cadastrados na tabela `commands` (respeitando `enabled`, `permission` e `cooldown_seconds`).
- Responde no mesmo alvo (canal se `targetmode == 2`, privado se `targetmode == 1`) em blocos de até 900 caracteres via `sendtextmessage`.
