# Histórico de atividades

O módulo `modules/history` é independente dos players. `HistoryService.record` recebe categoria livre, título, responsável, origem, estado e metadados públicos; `update` altera o resultado e publica `history.updated`. Novos domínios podem registrar atividades sem criar outra tabela ou depender dos players.

## Consulta autenticada

`GET /api/history?page=1&limit=20&kind=video`

- `kind` é opcional: filtra uma categoria, como `sound`, `music`, `video` ou outro identificador em letras minúsculas, números, `_` e `-` (até 50 caracteres, iniciando com letra).
- Paginação padrão do projeto: `page >= 1`, `1 <= limit <= 100`, inválidos retornam 400; página excedente retorna `data: []`, mantendo o total filtrado.
- Resposta: `{ data: ActivityHistoryEntry[], meta: PaginationMeta }`.
- `entry_id`: identificador global da atividade. `id` preserva o identificador numérico legado de soundboard/música; novos registros usam o identificador global. Use `entry_id` como chave no frontend.
- Campos comuns: `kind`, `title`, `requested_by`, `requested_name`, `source`, `status`, `played_at`, `error_message`, `metadata`.
- `played_at` é UTC; timestamps SQLite sem sufixo também devem ser interpretados como UTC. A UI mostra data e hora no fuso do navegador.
- Campos de compatibilidade permanecem: `sound_id`, `track_id`, `sound_name`, `artist`, `command_name`. Metadados adicionais também permanecem disponíveis no nível superior para os consumidores existentes.
- Vídeos incluem o snapshot público `video` nos metadados, com título, descrição, provider, duração, qualidade, tamanho e URL pública de origem. Não incluem caminhos internos ou fontes temporárias assinadas.
- UI: responsável exibido como `admin`; TeamSpeak: UID em `requested_by`, nome em `requested_name`, comando quando aplicável. Registros legados sem nome conservam o UID disponível.

O frontend organiza os itens por Soundboard, Música, Vídeo e outras categorias, com filtros e paginação no servidor. A ordenação é por data decrescente, identificador legado/global decrescente, categoria e identificador global como desempate. Eventos `history.updated` invalidam todas as páginas afetadas, sem refazer leituras de páginas inativas.

## Persistência e compatibilidade

Migration versionada `006_history.sql`, aplicada em transação: cria `history_entries`, copia registros existentes e instala adaptadores SQL para `playback_history`, `music_history` e `video_history`. As tabelas antigas continuam disponíveis para suas APIs específicas. O marcador de migration impede reaplicação; nenhum histórico antigo é apagado.

Os adaptadores preservam snapshots mesmo após edição ou exclusão da mídia. Soundboard e música registram a solicitação, transitam de `queued` para `playing` e depois para o resultado, mantendo a data original. Vídeo registra cada tentativa de publicação, sucesso, término, parada e erro; itens apenas enfileirados não são apresentados como reproduzidos. A fila de vídeo persiste o responsável separadamente do snapshot público.

Reinicialização marca reproduções antigas ainda abertas como interrompidas/paradas. Erros, identificação do solicitante e metadados permanecem consultáveis. Novos domínios usam diretamente o serviço genérico, sem novos adaptadores legados. Grave somente metadados públicos, sem credenciais ou arquivos locais.
