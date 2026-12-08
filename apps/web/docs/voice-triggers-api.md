# Contratos necessários — Voice Triggers

Estes endpoints são consumidos exclusivamente pelo frontend em `apps/web`. A execução de comandos, o STT, a wake word e o TTS pertencem ao backend; o navegador nunca captura microfone nem usa Web Speech API.

Todas as rotas exigem a sessão administrativa existente e ficam sob o prefixo `/api`. Erros de validação usam HTTP 400/422 e `{ "error": "mensagem" }`; recursos ausentes usam 404. O mock de desenvolvimento implementa estes mesmos formatos e só é usado quando `DEBUG=true` e a API está indisponível.

## Configuração e monitoramento

### `GET /voice-triggers/settings`

Retorna `VoiceSettings`: `enabled`, `language`, `wakeWord`, `wakeWordSensitivity` (0–1), `wakeWordTimeoutSeconds`, `sttProvider`, `sttModel`, `ttsEnabled`, `ttsProvider`, `ttsModel`, `ttsVoice`, `ttsSpeed` e `ttsVolume` (0–100).

### `PATCH /voice-triggers/settings`

Aceita o objeto completo acima e retorna a configuração persistida. Deve aplicar a mudança ao reconhecedor sem exigir que a página permaneça aberta.

### `GET /voice-triggers/status`

```json
{
  "state": "listening",
  "detail": "Reconhecimento ativo no canal Laaal.",
  "lastRecognizedAt": "2026-12-08T14:52:00.000Z"
}
```

`state`: `listening`, `disabled`, `degraded` ou `unavailable`.

### `GET /voice-triggers/providers`

Retorna uma lista de `{ id, name, kind, available, latencyMs, error }`. `kind` é `stt` ou `tts`; `latencyMs` e `error` podem ser nulos. Não incluir credenciais.

## Triggers

### `GET /voice-triggers`

Retorna `VoiceTrigger[]`, preferencialmente ordenados por prioridade decrescente e nome.

### `POST /voice-triggers`

Cria um trigger e retorna o recurso completo.

### `PATCH /voice-triggers/:id`

Aceita o objeto completo de criação ou somente `{ "enabled": boolean }` para ativação rápida. Retorna o recurso atualizado.

### `DELETE /voice-triggers/:id`

Remove o trigger e retorna `{ "ok": true }`.

### `POST /voice-triggers/:id/duplicate`

Duplica frases, ação e configurações. A cópia deve ter novo ID, sufixo `(cópia)` e iniciar desabilitada.

Formato de escrita:

```json
{
  "name": "Play Music",
  "description": "Pesquisa e reproduz uma música",
  "phrases": ["toca a música {query}"],
  "matchType": "pattern",
  "action": "music.play",
  "parameters": { "query": "{query}" },
  "priority": 100,
  "cooldownSeconds": 3,
  "minConfidence": 0.75,
  "requireWakeWord": true,
  "permissions": ["admin", "moderador"],
  "responseTts": "Tocando {query}",
  "enabled": true
}
```

O recurso lido inclui também `id`, `createdAt` e `updatedAt`. `matchType`: `exact`, `contains` ou `pattern`. Ações e parâmetros:

| Ação                                        | Parâmetros               |
| ------------------------------------------- | ------------------------ |
| `sound.play`                                | `soundId: number`        |
| `music.play`                                | `query: string`          |
| `music.pause`, `music.resume`, `music.skip` | nenhum                   |
| `playback.stop`                             | nenhum                   |
| `playback.volume`                           | `volume: number` (0–100) |
| `video.play`                                | `query: string`          |
| `video.stop`                                | nenhum                   |
| `bot.move`                                  | `channelId: string`      |
| `tts.speak`                                 | `text: string`           |

O backend deve validar permissões, cooldown, confiança, wake word, parâmetros dinâmicos e conflitos de prioridade. O frontend apenas configura e apresenta esses dados.

## Simulador

### `POST /voice-triggers/simulate`

Entrada: `{ "text": "Pentelho, toca a música Daft Punk", "dryRun": true }`.

Com `dryRun=true`, executa somente o pipeline de correspondência e nunca dispara a ação. Resposta:

```json
{
  "recognized": true,
  "matchedTrigger": { "id": "voice-1", "name": "Play Music", "action": "music.play" },
  "phraseMatched": "toca a música {query}",
  "parameters": { "query": "Daft Punk" },
  "confidence": 0.95,
  "responseTts": "Tocando Daft Punk",
  "message": "Comando reconhecido. Nenhuma ação foi executada."
}
```

Sem correspondência, `matchedTrigger` e `phraseMatched` são nulos e `parameters` é `{}`.

## Histórico

### `GET /voice-triggers/history?page=1&limit=10`

Usa a paginação comum `{ data, meta }`. Cada item contém:

```json
{
  "id": "execution-1",
  "triggerId": "voice-1",
  "triggerName": "Play Music",
  "phraseMatched": "toca a música {query}",
  "action": "music.play",
  "status": "completed",
  "confidence": 0.95,
  "latencyMs": 184,
  "executedAt": "2026-12-08T14:52:00.000Z",
  "error": null
}
```

`status`: `simulated`, `completed`, `error` ou `ignored`. Não persistir áudio, conversas completas ou transcrições contínuas. Guardar somente metadados do evento e a frase do trigger correspondente; para itens ignorados, usar um motivo curto, não a fala integral.

## Eventos em tempo real opcionais

Quando o WebSocket existente for estendido, eventos de configuração devem invalidar apenas `/voice-triggers/settings` e `/voice-triggers/status`; mudanças de trigger, apenas `/voice-triggers`; novas execuções, apenas `/voice-triggers/history` e `/voice-triggers/status`. Eventos de latência/providers devem atualizar apenas `/voice-triggers/providers`, sem propagar atualizações de alta frequência para o restante da aplicação.
