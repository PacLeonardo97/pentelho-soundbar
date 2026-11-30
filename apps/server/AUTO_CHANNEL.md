# Gerenciamento automático de canais

O backend expõe `GET` e `PATCH /api/auto-channel/settings` e `GET /api/auto-channel/status`. As configurações são salvas na tabela `settings` do SQLite sob a chave `auto_channel` e aplicadas sem reiniciar. O WebSocket `/ws` envia `auto_channel.status` e eventos de transição.

O monitor usa a interface **SSH ServerQuery** do TeamSpeak 6, separada do cliente de áudio. Configure no ambiente do servidor:

```env
TS_QUERY_HOST=teamspeak-server
TS_QUERY_PROTOCOL=ssh
TS_QUERY_PORT=10022
TS_QUERY_SERVER_ID=1
TS_QUERY_USER=usuario_query
TS_QUERY_PASSWORD=senha_query
TS_QUERY_HOST_FINGERPRINT=
```

O usuário ServerQuery precisa poder executar `clientlist -uid`, `channellist` e selecionar o servidor virtual com `use sid=...`. No TS6, habilite `TSSERVER_QUERY_SSH_ENABLED` no servidor e configure a senha administrativa com `TSSERVER_QUERY_ADMIN_PASSWORD` ou use um usuário Query autorizado. A porta Query deve ser acessível **somente pela rede interna** entre os containers. Não publique essa porta na internet. Para conferir a identidade do servidor SSH, defina `TS_QUERY_HOST_FINGERPRINT` com o valor `SHA256:...` da chave pública do servidor. Sem uma conexão administrativa funcional, o status passa a `ERROR` e o motivo aparece no dashboard.

Para rodar o backend diretamente no Mac, `TS_QUERY_HOST` precisa ser um host alcançável pelo Mac; nomes de container só são resolvidos dentro da rede Docker. Use `TS_QUERY_PROTOCOL=ssh` com a porta 10022 para o TS6. O modo `raw` na porta 10011 existe apenas para servidores antigos compatíveis; o TS6 não oferece essa interface.

Valores padrão: gerenciamento ativo, 300 segundos de canal vazio, 30 segundos antes de reconectar, polling a cada 5 segundos, desconexão quando vazio e seleção do canal com mais usuários. Os defaults tipados em `config/defaults/teamspeak.defaults.ts` definem a primeira inicialização. Variáveis `AUTO_CHANNEL_*` antigas são importadas uma vez como fallback; alterações pela API persistem no SQLite. Uma desconexão manual suspende a reconexão por presença até uma conexão manual ou reativação do gerenciamento nas configurações.

A fila pendente é salva na tabela `settings`, chave `music_queue`, e restaurada após reiniciar. Ela fica pausada após uma reconexão automática, salvo quando `resumePlaybackOnReconnect` estiver ativo. Uma nova solicitação de reprodução ou conexão manual libera a fila. O áudio em execução é interrompido ao desconectar; FFmpeg e yt-dlp são encerrados.

## Diagnóstico de ciclos de conexão

Use `docker compose logs --since=10m teamspeak-soundbot-server` e procure eventos `bot.connected`, `bot.disconnected`, `bot.subscribe.warning`, `auto_channel.target_selected`, `auto_channel.error` e `auto_channel.disconnected`. Falha de inscrição nos canais gera aviso e mantém o cliente de voz conectado; falha ao mover para um canal ocupado também mantém a conexão e mostra o motivo. O arquivo `apps/server/data/identity/bot.json` identifica o bot no servidor: se o Mac e o Raspberry usam arquivos diferentes, as permissões atribuídas aos dois bots também podem ser diferentes. As configurações salvas no SQLite prevalecem sobre qualquer valor legado. Não use `AUTO_CHANNEL_*` em novas instalações; use a API de settings.
