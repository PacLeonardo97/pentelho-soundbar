# Implementação de gerenciamento automático de canais — TeamSpeak 6

Quero adicionar ao bot existente um sistema de gerenciamento automático de presença nos canais do TeamSpeak 6, baseado na presença de usuários conectados.

Analise a implementação atual e reutilize os serviços, eventos e métodos existentes da biblioteca de comunicação com o TeamSpeak.

## 1. Monitoramento de canais

O bot deverá monitorar continuamente:

- Canal atual do bot.
- Usuários conectados ao servidor.
- Usuários presentes em cada canal.
- Entrada de usuários.
- Saída de usuários.
- Movimentação de usuários entre canais.
- Conexão e desconexão de usuários.

Desconsidere o próprio bot e clientes do tipo ServerQuery na contagem de usuários.

## 2. Canal vazio por 5 minutos

Quando o último usuário sair do canal em que o bot está conectado:

1. Inicie um temporizador de 5 minutos.
2. Caso algum usuário retorne ao canal durante esse período, cancele o temporizador.
3. Após 5 minutos consecutivos sem usuários, verifique novamente todos os canais do servidor.
4. Caso exista algum canal com usuários conectados, mova o bot para esse canal.
5. Caso existam vários canais ocupados, priorize aquele com a maior quantidade de usuários.
6. Caso não exista nenhum usuário conectado em nenhum canal, desconecte o bot do TeamSpeak.

O bot não deverá trocar de canal automaticamente enquanto houver pelo menos um usuário no seu canal atual.

## 3. Reconexão automática após 30 segundos

Quando o bot estiver desconectado e algum usuário entrar no servidor ou em um canal:

1. Inicie um temporizador de 30 segundos.
2. Após esse período, verifique se o usuário continua conectado.
3. Caso continue conectado, conecte o bot ao TeamSpeak e mova-o para o canal atual desse usuário.
4. Caso o usuário tenha mudado de canal, utilize o novo canal.
5. Caso o usuário tenha desconectado, verifique se existem outros usuários conectados.
6. Caso não exista nenhum usuário, mantenha o bot desconectado.

Se vários usuários entrarem durante os 30 segundos, priorize o canal com a maior quantidade de usuários.

Não crie múltiplos temporizadores ou tentativas simultâneas de conexão.

## 4. Monitoramento enquanto o bot estiver desconectado

Como o cliente de voz não consegue receber eventos do TeamSpeak enquanto estiver desconectado, implemente uma conexão administrativa independente utilizando ServerQuery, caso seja suportada pela versão instalada do TeamSpeak 6.

Essa conexão deverá permanecer ativa mesmo quando o bot de áudio estiver desconectado.

Utilize ServerQuery exclusivamente para monitoramento de usuários, canais e eventos.

Caso a interface não disponibilize os eventos necessários, implemente polling configurável como alternativa.

Não mantenha o cliente de voz conectado apenas para monitorar o servidor.

A desconexão automática por ausência de usuários não deverá acionar o mecanismo existente de reconexão imediata após falhas de rede.

Diferencie:

- Desconexão automática por inatividade.
- Desconexão manual.
- Desconexão inesperada.
- Reconexão automática por presença de usuários.

Uma desconexão manual deverá suspender a reconexão por presença até que o gerenciamento automático seja reativado.

## 5. Configurações

Adicione uma seção chamada **Gerenciamento automático de canais** na página de configurações do frontend.

Permita configurar:

- Ativar ou desativar o gerenciamento automático.
- Tempo máximo em canal vazio.
- Tempo de espera para reconexão.
- Intervalo de monitoramento.
- Desconectar quando o servidor estiver vazio.
- Priorizar canais com mais usuários.
- Ignorar determinados canais.
- Ignorar determinados bots e usuários pelo UID.

Utilize os seguintes valores padrão:

```env
AUTO_CHANNEL_MANAGEMENT_ENABLED=true
AUTO_CHANNEL_IDLE_TIMEOUT_SECONDS=300
AUTO_CHANNEL_JOIN_DELAY_SECONDS=30
AUTO_CHANNEL_POLL_INTERVAL_SECONDS=5
AUTO_CHANNEL_DISCONNECT_WHEN_EMPTY=true
AUTO_CHANNEL_SELECTION_STRATEGY=most_users
```

Persista as configurações no SQLite3, reutilizando a estrutura de configurações existente.

As alterações realizadas pela interface web deverão ser aplicadas em runtime, sem necessidade de reiniciar os containers.

## 6. Dashboard

Adicione informações ao dashboard existente:

- Status do gerenciamento automático.
- Canal atual do bot.
- Quantidade de usuários no canal atual.
- Quantidade de usuários no servidor.
- Tempo restante para mudança de canal.
- Tempo restante para desconexão.
- Tempo restante para reconexão.
- Próximo canal de destino.
- Motivo da última movimentação ou desconexão.

Utilize o WebSocket existente para atualizar essas informações em tempo real.

## 7. Controle de estados

Implemente uma máquina de estados para evitar condições de corrida e comportamentos inconsistentes.

Estados sugeridos:

```text
DISABLED
CONNECTED
WAITING_IDLE_TIMEOUT
MOVING_CHANNEL
DISCONNECTING
WAITING_FOR_USERS
WAITING_JOIN_DELAY
CONNECTING
MANUALLY_DISCONNECTED
ERROR
```

Garanta que:

- Apenas um temporizador de inatividade esteja ativo.
- Apenas um temporizador de reconexão esteja ativo.
- Não existam conexões simultâneas duplicadas.
- O estado dos canais seja revalidado antes de qualquer movimentação.
- O bot não fique alternando repetidamente entre canais.
- Temporizadores sejam cancelados corretamente.
- Falhas de conexão utilizem retry com backoff.
- Canais inacessíveis, protegidos ou sem permissões sejam tratados corretamente.
- Em caso de empate entre canais, utilize um critério determinístico.

## 8. Integração com reprodução de áudio

Caso uma música ou efeito sonoro esteja sendo reproduzido quando o canal ficar vazio:

- Mantenha a reprodução durante o período de espera de 5 minutos.
- Caso o bot precise mudar de canal, preserve a fila e tente continuar a reprodução.
- Caso o servidor esteja vazio e o bot precise desconectar, interrompa a transmissão e libere os processos FFmpeg e yt-dlp.
- Preserve a fila de músicas no SQLite3.
- Não retome automaticamente a reprodução ao reconectar, salvo quando essa opção estiver habilitada nas configurações.

## 9. Logs e eventos

Adicione logs estruturados e eventos WebSocket para:

```text
auto_channel.idle_started
auto_channel.idle_cancelled
auto_channel.idle_expired
auto_channel.target_selected
auto_channel.channel_changed
auto_channel.disconnected
auto_channel.user_detected
auto_channel.join_scheduled
auto_channel.join_cancelled
auto_channel.reconnected
auto_channel.error
```

Registre os motivos de cada ação, canal de origem, canal de destino e quantidade de usuários.

## 10. Restrições

- Não recrie o projeto.
- Preserve todas as funcionalidades existentes.
- Não substitua a biblioteca de comunicação com o TeamSpeak.
- Não altere a rede Docker existente.
- Preserve `TS_HOST=teamspeak-server` e `TS_PORT=9987`.
- Não exponha portas administrativas publicamente.
- Preserve os dados existentes no SQLite3.
- Mantenha compatibilidade com Raspberry Pi ARM64.
- Não invente métodos ou eventos inexistentes na biblioteca.
- Documente eventuais credenciais e permissões necessárias para o ServerQuery.

## 11. Testes

Implemente testes utilizando temporizadores simulados para validar:

- Usuário saindo do canal.
- Usuário retornando antes de 5 minutos.
- Canal vazio durante 5 minutos.
- Movimentação para outro canal ocupado.
- Desconexão quando o servidor estiver vazio.
- Reconexão após 30 segundos.
- Usuário desconectando antes dos 30 segundos.
- Usuário mudando de canal durante a espera.
- Entrada simultânea de vários usuários.
- Desconexão manual.
- Falhas de rede.
- Cancelamento de temporizadores.
- Alteração de configurações em runtime.

Implemente efetivamente as funcionalidades no projeto existente, execute os testes, lint, typecheck e build.

Ao finalizar, informe os arquivos modificados, novas configurações, dependências, permissões necessárias e limitações encontradas.
