# Pentelho Soundbar — Voice Engine Refactoring

## 1. Objetivo geral

Realizar uma refatoração completa do ecossistema de voz do Pentelho Soundbar, transformando a implementação atual em uma Voice Engine modular, extensível, independente de providers específicos, com alta confiabilidade e adequada para execução em dispositivos ARM64.

O resultado deverá permitir a substituição independente das tecnologias de:

- Captura de áudio;
- Processamento de áudio;
- Voice Activity Detection (VAD);
- Keyword Spotting (KWS);
- Speech to Text (STT);
- Text to Speech (TTS);
- Gerenciamento de modelos;
- Gerenciamento de sessões;
- Interpretação de comandos;
- Execução de ações;
- Reprodução de áudio.

A arquitetura deverá permitir adicionar novas engines e modelos sem modificar as regras de negócio existentes.

O ambiente principal de desenvolvimento é macOS. O ambiente de produção é um Raspberry Pi 5 com 16 GB de RAM, Linux ARM64, Docker e TeamSpeak 6.

O escopo aprovado contempla 201 itens distribuídos em 20 áreas.

---

## 2. Instruções obrigatórias antes de iniciar

Antes de realizar qualquer alteração:

1. Leia integralmente o `AGENTS.MD` e demais instruções aplicáveis ao workspace.
2. Consulte o ai-memory para recuperar decisões arquiteturais, implementações anteriores, problemas conhecidos e restrições.
3. Analise a branch `main`, a branch atual e as alterações locais.
4. Identifique trabalhos de outros agentes que possam estar em andamento.
5. Preserve alterações existentes.
6. Analise o código real, não apenas a documentação.
7. Verifique as versões efetivamente utilizadas no `Cargo.lock`, Dockerfile e demais manifests.
8. Consulte documentação oficial e código-fonte das bibliotecas candidatas.
9. Não presuma que uma biblioteca suporta português brasileiro ou Raspberry Pi apenas porque suporta ARM64.
10. Não reverta melhorias recentes de observabilidade, estabilidade, compatibilidade ARM64 ou isolamento de falhas.

Crie uma branch dedicada para a refatoração, respeitando as convenções existentes no projeto.

Não execute push, merge, deploy, publicação de bibliotecas ou alterações na infraestrutura de produção sem minha autorização.

---

## 3. Princípios arquiteturais

A refatoração deverá respeitar os seguintes princípios:

- SOLID;
- Dependency Inversion;
- Separation of Concerns;
- Explicit State Machines;
- Dependency Injection;
- Ports and Adapters;
- Composition Root;
- Structured Concurrency;
- Fail-safe defaults;
- Backpressure;
- Bounded resource consumption;
- Deterministic command execution.

Utilize um monólito modular.

Não transforme o projeto em uma arquitetura de microsserviços.

Subprocessos supervisionados são permitidos para isolamento de bibliotecas nativas, mas não devem introduzir serviços de rede desnecessários.

O domínio não deverá depender diretamente de:

- TeamSpeak;
- Axum;
- SQLite;
- Whisper;
- Vosk;
- Piper;
- ONNX Runtime;
- FFmpeg;
- Engines específicas de VAD;
- Engines específicas de KWS;
- Providers comerciais;
- Processos externos.

As dependências concretas deverão permanecer na infraestrutura e ser injetadas através de contratos.

Não introduza abstrações genéricas sem necessidade real.

Não crie diretórios, traits ou adapters vazios apenas para simular extensibilidade.

---

## 4. Controle de execução do projeto

Crie um documento versionado de acompanhamento:

`docs/refactoring/VOICE_ENGINE_REFACTORING.md`

Adapte o caminho caso exista uma convenção documental diferente no projeto.

O documento deverá conter os 201 itens aprovados, organizados por identificadores estáveis e etapas de implementação.

Cada item deverá possuir um dos seguintes estados:

- Pending;
- In Progress;
- Implemented;
- Validated;
- Blocked;
- Evaluation Completed.

Não marque um item como Validated apenas porque o código compila.

Itens de avaliação deverão conter:

- Tecnologia analisada;
- Versão;
- Licença;
- Compatibilidade;
- Evidências;
- Custos;
- Limitações;
- Decisão;
- Justificativa.

Itens de implementação deverão possuir código funcional, integração e testes.

Caso uma dependência técnica adicional seja necessária para cumprir um item aprovado, documente sua necessidade.

Caso represente uma funcionalidade nova ou uma mudança significativa fora do escopo, solicite autorização.

Execute as etapas sequencialmente, respeitando suas dependências.

Ao final de cada etapa:

1. Execute as validações aplicáveis.
2. Atualize o documento de acompanhamento.
3. Registre as decisões no ai-memory.
4. Informe problemas e limitações.
5. Crie commits locais pequenos e coerentes, quando apropriado.
6. Não avance com falhas críticas não resolvidas.

Não interrompa o trabalho para solicitar aprovação de decisões rotineiras já contempladas pelo escopo.

Interrompa quando houver necessidade de credenciais comerciais, acesso ao Raspberry Pi, alteração destrutiva, mudança de escopo ou decisão arquitetural incompatível com os requisitos.

---

# ETAPA 0 — Auditoria, inventário e baseline

## 0.1. Auditoria do código

Mapeie toda a arquitetura de voz existente na main.

Investigue:

- Captura de áudio TeamSpeak;
- Decodificação Opus;
- Conversão PCM;
- Resampling;
- Segmentação;
- Earshot;
- Vosk;
- Whisper;
- Piper;
- eSpeak NG;
- Trigger Engine;
- Action Dispatcher;
- Gerenciamento de sessões;
- Configurações;
- Banco de dados;
- REST;
- WebSocket;
- Frontend;
- Gerenciamento de modelos;
- Docker;
- CI/CD.

Identifique:

- Responsabilidades duplicadas;
- Acoplamento excessivo;
- Dependências circulares;
- Código legado;
- Estado compartilhado desnecessário;
- Operações bloqueantes;
- Erros descartados;
- Problemas de concorrência;
- Complexidade ciclomática;
- Complexidade cognitiva;
- Violações de boundaries.

Produza um mapa do fluxo atual com referências aos arquivos e funções responsáveis por cada etapa.

## 0.2. Inventário de dependências

Inventarie todas as dependências relacionadas ao motor de voz:

- Crates Rust diretas;
- Crates transitivas relevantes;
- Bibliotecas C/C++;
- Bibliotecas dinâmicas;
- Executáveis externos;
- Dependências Python;
- Virtualenvs;
- Modelos;
- Runtimes de inferência;
- Dependências utilizadas somente durante build;
- Dependências utilizadas em produção;
- Dependências utilizadas somente durante treinamento.

Para cada dependência, documente:

- Nome;
- Versão declarada;
- Versão resolvida;
- Responsabilidade;
- Licença;
- Arquiteturas suportadas;
- Necessidade de Python;
- Dependências nativas;
- Consumo estimado ou medido de recursos;
- Possibilidade de substituição;
- Decisão de manutenção ou remoção.

Utilize `cargo tree`, `cargo metadata`, manifests e inspeção das imagens Docker.

Não atualize dependências não relacionadas à refatoração sem justificativa.

## 0.3. Baseline funcional

Antes de modificar o comportamento existente, registre:

- Voz Piper atualmente utilizada;
- Modelo;
- Configuração;
- Velocidade;
- Volume;
- Idioma;
- Templates de resposta;
- Resposta de ativação;
- Comandos existentes;
- Configurações personalizadas;
- Providers disponíveis;
- Comportamento das filas;
- Histórico;
- Eventos REST e WebSocket.

Crie testes de regressão que preservem o comportamento atual do TTS.

## 0.4. Baseline de desempenho

Colete, quando possível:

- CPU em repouso;
- CPU durante reconhecimento;
- CPU durante síntese;
- RAM em repouso;
- RAM com modelos carregados;
- Pico de memória;
- Latência da wake word;
- Latência do STT;
- Latência do TTS;
- Latência total até execução;
- Pacotes descartados;
- Ocupação das filas;
- Tamanho do executável;
- Tamanho da imagem Docker;
- Espaço ocupado pelos modelos.

Diferencie medições macOS, Docker ARM64 e Raspberry Pi real.

Não invente resultados para ambientes indisponíveis.

### Critério de conclusão

A arquitetura atual deverá estar documentada, as dependências identificadas e o comportamento do TTS protegido por testes de regressão antes das alterações estruturais.

---

# ETAPA 1 — Fundação arquitetural da Voice Engine

## 1.1. Separação de camadas

Organize o motor de voz em:

- Domain;
- Application;
- Infrastructure;
- Interfaces;
- Composition Root.

Utilize como referência:

```text
apps/server-rust/src/
├── domain/
│   └── voice/
│       ├── session/
│       ├── events/
│       ├── policies/
│       ├── models/
│       └── errors/
├── application/
│   └── voice/
│       ├── orchestrator/
│       ├── ports/
│       ├── use_cases/
│       └── model_manager/
├── infrastructure/
│   └── voice/
│       ├── vad/
│       ├── kws/
│       ├── stt/
│       ├── tts/
│       ├── models/
│       └── runtime/
└── interfaces/
    ├── teamspeak/
    ├── http/
    └── websocket/
```

Essa estrutura é uma referência, não uma obrigação de criar exatamente esses diretórios.

Adapte à arquitetura existente e evite duplicação de componentes.

## 1.2. Contratos

Crie contratos independentes para:

- `AudioInputPort`;
- `AudioOutputPort`;
- `VadProvider`;
- `WakeWordDetector`;
- `SttProvider`;
- `TtsProvider`;
- Repositórios de configuração e modelos;
- Supervisão de runtimes.

Defina tipos explícitos para:

- AudioFrame;
- AudioFormat;
- AudioSource;
- VoiceSession;
- VoiceEvent;
- WakeWordDetection;
- TranscriptionRequest;
- TranscriptionResult;
- SynthesisRequest;
- SynthesisResult;
- ModelManifest;
- ProviderCapabilities;
- ProviderHealth;
- Erros recuperáveis e não recuperáveis.

Os contratos deverão representar capacidades reais das engines.

Não force todas as engines a suportarem exatamente as mesmas funcionalidades.

## 1.3. Provider Registry

Implemente um registro central de providers.

O registro deverá permitir:

- Identificação de providers disponíveis;
- Seleção por configuração;
- Consulta de capacidades;
- Inicialização;
- Validação;
- Health status;
- Gerenciamento de ciclo de vida;
- Desativação;
- Substituição segura;
- Identificação de indisponibilidade.

Separe:

- Provider registrado;
- Provider configurado;
- Provider inicializado;
- Provider operacional;
- Provider indisponível;
- Provider em recuperação.

Não apresente um provider como disponível apenas porque seu código foi compilado.

## 1.4. Injeção de dependências

Centralize a composição das implementações no bootstrap existente ou em um composition root apropriado.

Remova dependências concretas do domínio.

Preserve o Trigger Engine e Action Dispatcher existentes.

Não replique suas regras de negócio.

Adicione testes arquiteturais que impeçam novas violações de boundaries e dependências circulares.

### Critério de conclusão

O motor de voz deverá permitir a substituição de uma implementação por um adapter de teste sem modificar suas regras de negócio.

---

# ETAPA 2 — Captura e processamento de áudio

## 2.1. Desacoplamento do TeamSpeak

Transforme o TeamSpeak em um adapter de entrada e saída.

O motor de voz não deverá depender de uma conexão TeamSpeak ativa para inicializar ou executar funcionalidades independentes.

Preserve:

- Recebimento de áudio;
- Identificação de usuários;
- Identificação de canais;
- Reprodução de áudio;
- Conexão existente;
- Proteção dos ACKs do protocolo.

## 2.2. Processamento multimídia

Mantenha Streamforge-rs como responsável pelo processamento multimídia genérico.

Não mova regras de negócio do Pentelho Soundbar para Streamforge-rs.

Padronize a representação interna do áudio.

Utilize PCM mono a 16 kHz como formato canônico para reconhecimento de voz quando adequado.

Permita conversões explícitas para engines que exigem formatos diferentes.

Preserve a qualidade necessária para reprodução TTS e áudio TeamSpeak.

## 2.3. Concorrência e backpressure

Separe:

- Recebimento de pacotes;
- Decodificação;
- Resampling;
- Segmentação;
- KWS;
- Inferência STT;
- Síntese TTS;
- Reprodução;
- Execução de comandos.

O recebimento de áudio não deverá aguardar operações pesadas de inferência, síntese ou execução de comandos.

Implemente filas limitadas e políticas explícitas de backpressure.

Preserve:

- Ordenação por usuário;
- Isolamento entre sessões;
- Controle de memória;
- Proteção do protocolo;
- Cancelamento;
- Identificação de pacotes atrasados.

Associe timestamps de captura aos frames e segmentos.

Impeça que áudio antigo seja interpretado como comando de uma sessão nova.

Não resolva gargalos simplesmente aumentando filas ou timeouts.

### Critério de conclusão

Uma inferência lenta ou uma reprodução TTS não deverá bloquear indefinidamente o recebimento de áudio dos demais usuários.

---

# ETAPA 3 — VAD: Voice Activity Detection

## 3.1. Earshot

Mantenha Earshot 2.x como provider padrão.

Implemente sua integração através de `VadProvider`.

Caso ainda exista uma estrutura chamada `WebRtcVadSegmenter` que utilize Earshot, renomeie-a para refletir sua responsabilidade real.

Não altere a tecnologia silenciosamente durante uma simples renomeação.

## 3.2. Segmentação

Revise:

- Threshold de atividade vocal;
- Duração mínima de fala;
- Duração máxima de segmento;
- Pre-roll;
- Post-roll;
- Silêncio;
- Histerese;
- Frames incompletos;
- Ruído;
- Descontinuidades;
- Perda de pacotes.

Permita configuração validada desses parâmetros.

Não permita configurações que produzam buffers ilimitados ou sessões permanentemente abertas.

## 3.3. Silero VAD

Implemente Silero VAD como provider alternativo.

Priorize execução nativa via runtime ONNX compatível com Rust.

Verifique:

- Versão do modelo;
- Licença;
- Formato;
- Sample rate;
- Tamanho dos frames;
- Estados internos;
- Compatibilidade macOS;
- Compatibilidade ARM64;
- CPU;
- RAM;
- Latência.

Compare Earshot e Silero no Raspberry Pi.

O provider padrão deverá continuar sendo Earshot até que uma mudança seja explicitamente justificada e aprovada.

### Critério de conclusão

O VAD deverá ser substituível independentemente do KWS, STT e TTS.

---

# ETAPA 4 — KWS: Keyword Spotting

## 4.1. Correção da implementação existente

Investigue as causas das ativações involuntárias da wake word Pentelho.

Revise especificamente:

- Gramática restrita do Vosk;
- Palavra desconhecida `[unk]`;
- Confiança artificial de 100%;
- Threshold de sensibilidade;
- Reconhecimento de palavras semelhantes;
- Aceitação da wake word no meio de frases;
- Sessões anteriores ainda abertas;
- Áudio atrasado;
- Áudio reproduzido pelo próprio bot;
- Concorrência entre usuários.

Caso exista fallback que atribui confiança máxima quando o reconhecedor não retorna score, remova esse comportamento.

Confiança desconhecida não deverá ser considerada confiança máxima.

Mantenha Vosk corrigido temporariamente como referência de comparação.

## 4.2. Detector especializado

Separe completamente KWS de STT.

Implemente `WakeWordDetector`.

O detector deverá:

- Processar frames continuamente enquanto estiver em Idle;
- Manter o modelo residente em memória;
- Identificar a wake word configurada;
- Retornar score e metadados de detecção;
- Permitir reset de estado;
- Suportar isolamento por origem de áudio;
- Permitir cancelamento;
- Expor capacidades e health status.

Não execute Whisper continuamente para detectar a wake word.

Não execute um subprocesso Python para cada segmento de áudio.

O VAD poderá auxiliar o KWS, mas não deverá cortar partes essenciais da palavra de ativação.

## 4.3. Rustpotter

Implemente Rustpotter como provider funcional.

Investigue:

- Versão atual;
- Manutenção do projeto;
- Licença;
- Formatos de modelo;
- Treinamento por referências de áudio;
- Compatibilidade com Rust;
- Compatibilidade macOS;
- Compatibilidade ARM64;
- Consumo de recursos.

Permita importar modelos ou referências de áudio compatíveis.

Crie testes para a palavra Pentelho.

## 4.4. openWakeWord

Implemente openWakeWord através de um runtime Rust compatível.

Avalie implementações existentes e alternativas como:

- `oww-rs`;
- Tract;
- ONNX Runtime;
- Outros runtimes Rust tecnicamente adequados.

Não introduza múltiplos runtimes ONNX desnecessariamente.

Verifique toda a cadeia de processamento exigida pelo modelo, incluindo:

- Extração de características;
- Embeddings;
- Classificador;
- Normalização;
- Tamanho dos frames;
- Contexto temporal.

Não considere suficiente apenas conseguir carregar o arquivo ONNX.

Valide a equivalência da inferência com a implementação de referência.

## 4.5. sherpa-onnx KWS

Implemente sherpa-onnx como provider KWS.

Utilize integração Rust/C++ nativa.

Verifique a existência de modelos adequados à pronúncia em português brasileiro.

Não declare suporte à palavra Pentelho sem validar o modelo, tokenizer, vocabulário e demais arquivos exigidos.

Caso não exista um modelo adequado, documente o bloqueio e mantenha o provider indisponível para essa configuração.

## 4.6. Porcupine

Avalie Porcupine como provider comercial opcional.

Documente:

- SDK Rust;
- Compatibilidade Raspberry Pi;
- Suporte a português brasileiro;
- Modelos personalizados;
- Necessidade de AccessKey;
- Licenciamento;
- Restrições de distribuição;
- Dependências;
- Consumo de recursos;
- Possibilidade de execução offline.

Não adquira licenças, crie contas ou contrate serviços.

A avaliação não obriga a implementação do provider.

## 4.7. Modelo personalizado Pentelho

Crie ou treine um modelo específico para a wake word Pentelho utilizando os providers que permitam essa operação.

Separe treinamento de inferência.

Python poderá ser utilizado em ambiente de treinamento separado, mas não deverá ser obrigatório no runtime de voz.

Utilize conjuntos distintos de treinamento, validação e teste.

Inclua:

- Diferentes locutores;
- Sotaques brasileiros;
- Velocidades de fala;
- Distâncias do microfone;
- Ruídos;
- Compressão Opus;
- Conversas naturais;
- Palavras foneticamente semelhantes;
- Exemplos negativos difíceis.

Utilize somente gravações autorizadas e datasets com licenças compatíveis.

Caso não existam dados suficientes, entregue o pipeline de treinamento e documente a necessidade de gravações adicionais.

Não apresente um modelo sem validação como pronto para produção.

## 4.8. Política de ativação

Implemente uma política de ativação isolada como comportamento padrão.

A wake word deverá iniciar uma sessão válida antes de qualquer reconhecimento de comando.

Permita configurar:

- Ativação isolada;
- Wake word seguida de comando na mesma frase;
- Threshold;
- Cooldown;
- Tempo máximo de ativação;
- Modelo;
- Provider.

A ativação isolada deverá considerar posição temporal da palavra, contexto de fala e limites da expressão, conforme capacidades do detector.

Não presuma que um score KWS identifica a intenção humana de chamar o bot.

Impeça ativações pelo próprio áudio do bot através de identificação da origem, controle de reprodução e políticas de supressão apropriadas.

Não introduza cancelamento acústico complexo sem demonstrar sua necessidade.

## 4.9. Remoção do Vosk da wake word

Somente remova o Vosk como provider de wake word após comprovar que existe pelo menos um substituto funcional para Pentelho.

A substituição deverá considerar:

- Falsos positivos;
- Falsos negativos;
- Latência;
- CPU;
- RAM;
- Estabilidade;
- Compatibilidade ARM64.

Não escolha o provider padrão apenas por popularidade.

### Critério de conclusão

O bot deverá permanecer em Idle durante conversas comuns e iniciar sessões somente após detecções válidas, respeitando a política configurada.

A taxa de falsos positivos deverá ser medida e comparada com a baseline.

---

# ETAPA 5 — Voice Session Orchestrator

## 5.1. Máquina de estados

Substitua o controle baseado principalmente em janelas temporais por uma máquina de estados explícita.

Estados mínimos:

```text
Idle
WakeDetected
Acknowledging
ListeningCommand
Transcribing
Executing
Cooldown
```

Modele falhas, cancelamentos e timeouts como eventos e transições explícitas.

Fluxo padrão:

```text
Idle
  -> WakeDetected
  -> Acknowledging
  -> ListeningCommand
  -> Transcribing
  -> Executing
  -> Cooldown
  -> Idle
```

## 5.2. Fluxo padrão de interação

O comportamento esperado é:

1. O usuário fala Pentelho.
2. O KWS confirma a wake word.
3. Uma sessão é criada.
4. O bot responde Como posso ajudar?
5. A resposta termina de ser reproduzida.
6. A janela de captura do comando é aberta.
7. O usuário fala o comando.
8. O VAD identifica o final da fala.
9. O STT transcreve.
10. O Trigger Engine interpreta.
11. As permissões são verificadas.
12. O bot anuncia a ação.
13. O Action Dispatcher executa.
14. A sessão é encerrada.
15. O bot retorna ao estado Idle.

Não utilize sleeps arbitrários para simular conclusão de reprodução.

Utilize eventos reais de conclusão ou contratos explícitos de reprodução.

## 5.3. Sessões

Cada sessão deverá possuir:

- Identificador único;
- Correlation ID;
- Origem;
- Identidade do usuário;
- Canal, quando aplicável;
- Estado;
- Timestamp de criação;
- Timestamp de captura;
- Deadline;
- Token de cancelamento;
- Provider selecionado;
- Identificador da solicitação;
- Motivo de encerramento.

Implemente isolamento entre usuários e origens.

A sessão de um usuário não deverá autorizar comandos de outro.

## 5.4. Ciclo de vida

Implemente:

- Um comando por ativação;
- Encerramento após execução;
- Encerramento após erro;
- Encerramento após timeout;
- Encerramento após cancelamento;
- Limpeza após desconexão;
- Limpeza após reconexão;
- Invalidação de áudio antigo;
- Prevenção de execução duplicada;
- Cooldown;
- Limites de sessões simultâneas.

Caso o usuário fale uma frase sem comando válido, a sessão deverá ser encerrada corretamente.

Uma falha de TTS, STT ou KWS não poderá deixar a sessão permanentemente aberta.

## 5.5. Comando na mesma frase

Implemente suporte configurável ao fluxo:

Pentelho, toca música do Queen.

Esse modo deverá ser separado do fluxo padrão de ativação isolada.

Somente áudio associado temporalmente à detecção válida poderá ser utilizado como comando.

Não execute STT antes da confirmação da wake word.

Preserve a confirmação falada da ação antes da execução.

Documente como cada provider delimita a wake word e o áudio restante.

### Critério de conclusão

Todas as transições deverão ser testáveis deterministicamente, inclusive erros, cancelamentos, concorrência e áudio atrasado.

---

# ETAPA 6 — STT: Speech to Text

## 6.1. Contrato

Implemente `SttProvider`.

Separe:

- Inicialização;
- Carregamento de modelo;
- Transcrição;
- Cancelamento;
- Timeout;
- Gerenciamento de recursos;
- Health status;
- Capacidades.

O orquestrador não deverá importar diretamente Whisper, Vosk ou sherpa-onnx.

## 6.2. Whisper

Mantenha Whisper-rs como provider principal.

Preserve melhorias anteriores de:

- Compatibilidade ARM64;
- Carregamento persistente;
- Supervisão;
- Logs;
- Isolamento de falhas;
- Configuração de threads;
- Cancelamento.

Garanta suporte aos modelos existentes, incluindo:

- Tiny;
- Base;
- Small;
- Modelos quantizados;
- Modelos multilíngues.

Não adicione modelos excessivamente grandes como padrão para o Raspberry Pi.

Permita seleção independente de engine e modelo.

## 6.3. Inferência

O Whisper deverá ser executado somente:

- Após ativação válida em uma sessão de voz;
- Em solicitações explícitas de transcrição via API ou interface de teste.

Não execute Whisper em conversas comuns enquanto o bot estiver em Idle.

Mantenha modelos residentes em memória quando configurados e utilizados.

Controle:

- Threads;
- Concorrência;
- Tamanho do áudio;
- Duração máxima;
- Timeout;
- Cancelamento;
- Troca de modelos;
- Liberação de recursos.

## 6.4. Prompts e alucinações

Revise os prompts iniciais utilizados pelo Whisper.

Evite prompts que induzam artificialmente a transcrição de Pentelho ou comandos conhecidos.

Avalie:

- Transcrições vazias;
- Silêncio;
- Ruído;
- Repetições;
- No-speech probability;
- Scores disponíveis;
- Idioma;
- Segmentos inválidos.

Não converta métricas diferentes em uma confiança universal artificial.

Documente as limitações de cada engine.

## 6.5. STT alternativo

Avalie sherpa-onnx como provider alternativo de STT.

Avalie bindings nativos do Vosk sem Python.

Compare:

- Qualidade em português brasileiro;
- Modelos disponíveis;
- Streaming;
- Inferência offline;
- CPU;
- RAM;
- Latência;
- Compatibilidade ARM64;
- Licenciamento.

A avaliação não obriga a implementação de todas as alternativas.

Caso uma delas seja necessária para preservar o STT existente sem Python, implemente o adapter compatível após validar a viabilidade.

### Critério de conclusão

O STT deverá ser independente da wake word, substituível por provider e incapaz de iniciar comandos sem uma sessão autorizada.

---

# ETAPA 7 — TTS: preservação e extensibilidade

Esta etapa é crítica.

O TTS atual está funcionando corretamente e não deverá sofrer regressões.

## 7.1. Contrato TTS

Implemente `TtsProvider`.

Separe:

- Engine;
- Runtime;
- Modelo;
- Voz;
- Speaker ID;
- Idioma;
- Velocidade;
- Volume;
- Configurações específicas;
- Síntese;
- Reprodução.

O contrato deverá aceitar solicitações de síntese e retornar áudio em um formato explícito.

Não acople o resultado da síntese diretamente ao TeamSpeak.

## 7.2. Preservação do Piper

Preserve:

- Modelo atual;
- Voz atual;
- Idioma;
- Velocidade;
- Volume;
- Configurações;
- Templates;
- Respostas de ativação;
- Respostas de erro;
- Confirmações de ações;
- Comportamento das filas.

Crie testes de regressão antes de substituir o runtime atual.

Não exija igualdade binária de áudio entre runtimes diferentes quando isso não for tecnicamente adequado.

Valide duração, inteligibilidade, parâmetros, identidade da voz e comportamento funcional.

## 7.3. Piper nativo

Migre Piper para uma execução sem Python no runtime de voz.

Avalie:

- Executável nativo;
- Integração Rust;
- sherpa-onnx;
- ONNX Runtime;
- Bibliotecas C/C++;
- Compatibilidade dos modelos existentes;
- Phonemizer;
- eSpeak NG;
- Arquivos de configuração.

A migração deverá preservar a voz atualmente instalada.

Não substitua o modelo atual por uma voz diferente apenas para facilitar a integração.

Caso não exista compatibilidade completa, mantenha temporariamente o provider anterior, documente o bloqueio e não remova suas dependências prematuramente.

## 7.4. eSpeak NG

Mantenha eSpeak NG como provider alternativo e fallback configurável.

O fallback não deverá ocorrer silenciosamente.

Registre:

- Provider original;
- Motivo da falha;
- Provider utilizado como fallback;
- Resultado.

Permita desabilitar fallback quando desejado.

## 7.5. Funcionalidades de síntese

Implemente:

- Múltiplas vozes instaladas;
- Seleção de voz padrão;
- Seleção de voz por comando;
- Seleção de voz por evento;
- Preview sem alterar a configuração ativa;
- Teste de síntese independente;
- Configurações específicas por provider;
- Cache limitado;
- Pré-geração da resposta de ativação.

O cache deverá considerar:

- Provider;
- Versão do modelo;
- Voz;
- Idioma;
- Texto;
- Velocidade;
- Demais parâmetros relevantes.

Implemente limites de memória e disco, invalidação e política de descarte.

Não persista textos sensíveis de forma indiscriminada.

## 7.6. Confirmação de ações

Preserve a confirmação falada antes da execução de comandos.

Utilize os dados da ação preparada para gerar a confirmação.

Não realize pesquisas duplicadas apenas para produzir a resposta TTS.

Não anuncie uma ação que ainda não foi validada ou autorizada.

Diferencie anúncio de execução e confirmação de sucesso.

### Critério de conclusão

O TTS existente deverá continuar funcional, e uma nova implementação de `TtsProvider` deverá poder ser adicionada sem alterar o orquestrador ou o Action Dispatcher.

---

# ETAPA 8 — Novos providers de TTS

## 8.1. sherpa-onnx TTS

Implemente sherpa-onnx como provider TTS nativo.

Valide:

- Rust;
- C/C++;
- ONNX Runtime;
- macOS;
- Linux ARM64;
- Threads;
- Modelos;
- Tokenização;
- Phonemização;
- Vozes;
- Idiomas;
- Sample rates.

Evite carregar modelos desnecessariamente durante a inicialização geral do backend.

## 8.2. VITS

Adicione suporte a modelos VITS compatíveis com as engines implementadas.

Permita importar modelos e seus arquivos auxiliares.

Não presuma que todos os modelos VITS são intercambiáveis.

Valide arquitetura, tokenizer, configuração, speaker IDs e formato de saída.

## 8.3. Kokoro ONNX

Implemente suporte a modelos Kokoro ONNX compatíveis.

Verifique:

- Versão;
- Licença;
- Arquivos de voz;
- Tokenizer;
- Idiomas;
- Pronúncia em português;
- Compatibilidade ARM64;
- CPU;
- RAM;
- Latência.

Não declare suporte a português brasileiro sem testes.

## 8.4. Matcha TTS

Avalie Matcha TTS.

Documente:

- Modelos disponíveis;
- Compatibilidade;
- Runtime;
- Dependências;
- Licenciamento;
- Necessidade de vocoder;
- Desempenho;
- Qualidade em português.

Não implemente automaticamente se a avaliação demonstrar inviabilidade ou necessidade de trabalho fora do escopo.

## 8.5. Supertonic TTS

Avalie Supertonic TTS utilizando os modelos e runtimes efetivamente disponíveis.

Documente:

- Compatibilidade ONNX;
- Idiomas;
- Licença;
- Arquivos necessários;
- Integração Rust;
- Consumo de recursos;
- Adequação ao Raspberry Pi.

## 8.6. Coqui XTTS v2

Avalie Coqui XTTS v2 como provider opcional.

Considere:

- Dependência de Python;
- Licenciamento;
- Restrições comerciais;
- CPU;
- RAM;
- Latência;
- Necessidade de GPU;
- Compatibilidade ARM64.

Não introduza Python novamente como dependência obrigatória da Voice Engine.

Caso uma futura integração seja viável somente através de um serviço separado, documente essa alternativa.

Não implemente clonagem de voz ou outras funcionalidades não aprovadas.

## 8.7. ElevenLabs

Implemente provider ElevenLabs via API.

Suporte:

- Configuração segura de credenciais;
- Seleção de modelo;
- Seleção de voz;
- Idioma;
- Síntese;
- Timeout;
- Cancelamento;
- Tratamento de erros;
- Rate limiting;
- Respostas inválidas;
- Health status.

Não execute chamadas comerciais reais sem autorização e credenciais fornecidas.

Utilize mocks e testes de contrato.

## 8.8. Azure Speech

Implemente provider Azure Speech via API.

Suporte:

- Configuração de região ou endpoint válido;
- Credenciais;
- Voz;
- Idioma;
- Síntese;
- Timeout;
- Cancelamento;
- Tratamento de erros.

Utilize mecanismos oficiais de autenticação.

Não implemente protocolos proprietários de maneira improvisada.

## 8.9. Amazon Polly

Implemente provider Amazon Polly via API.

Suporte:

- Região;
- Credenciais;
- Engine;
- Voice ID;
- Idioma;
- Síntese;
- Timeout;
- Cancelamento;
- Tratamento de erros.

Utilize autenticação oficial AWS.

Não registre credenciais em logs ou banco de dados em texto puro.

## 8.10. Provider remoto personalizado

Crie um contrato extensível para integração de serviços TTS remotos personalizados.

Documente como implementar um adapter adicional.

Não permita que configurações arbitrárias de URL exponham o backend a SSRF ou acesso indevido à rede interna.

Não implemente execução arbitrária de comandos, scripts ou plugins enviados por usuários.

## 8.11. Política de providers comerciais

Providers comerciais deverão ser opcionais e desativados por padrão.

Não envie texto ou áudio para serviços externos sem configuração explícita.

Não faça fallback automático de um provider local para um provider comercial sem autorização configurada.

Não adquira créditos, licenças ou assinaturas.

### Critério de conclusão

Os providers cuja implementação foi aprovada deverão possuir adapters funcionais e testes.

A inclusão de um novo provider não deverá exigir alterações nas regras de negócio, na máquina de estados ou no Action Dispatcher.

Os providers comerciais deverão permanecer desativados até que sejam explicitamente configurados.

Os providers que dependem de credenciais externas deverão possuir testes de contrato utilizando mocks, diferenciando claramente validação local de validação real com o serviço.

As tecnologias selecionadas apenas para avaliação deverão possuir parecer técnico documentado, sem introduzir dependências desnecessárias no ambiente de produção.

---

# ETAPA 9 — Model Manager: gerenciamento centralizado de modelos

## 9.1. Objetivo

Centralize o gerenciamento de todos os modelos utilizados pela Voice Engine.

O Model Manager deverá ser independente das interfaces TeamSpeak, REST, WebSocket e frontend.

Deverá suportar modelos das seguintes categorias:

- VAD;
- KWS;
- STT;
- TTS.

Não mantenha implementações duplicadas de download, instalação, validação e remoção para cada engine.

Utilize contratos compartilhados, respeitando as particularidades de cada arquitetura.

## 9.2. Catálogo de modelos

Implemente um catálogo centralizado que permita identificar:

- Modelos disponíveis;
- Modelos instalados;
- Modelos em download;
- Modelos em validação;
- Modelos incompatíveis;
- Modelos corrompidos;
- Modelos ativos;
- Modelos em uso;
- Modelos indisponíveis;
- Modelos com falha de inicialização.

Diferencie a existência de um arquivo no disco da disponibilidade operacional do modelo.

Um modelo instalado não deverá ser considerado operacional antes da validação de sua compatibilidade com o provider.

## 9.3. Model Manifest

Crie um manifesto versionado de metadados para cada modelo.

Considere os seguintes campos:

- ID;
- Nome;
- Descrição;
- Categoria;
- Provider compatível;
- Arquitetura do modelo;
- Versão;
- Formato;
- Idiomas;
- Sample rate;
- Quantidade de canais;
- Quantização;
- Speaker IDs;
- Vozes disponíveis;
- Arquivos obrigatórios;
- Arquivos opcionais;
- Checksums;
- Tamanho em disco;
- Estimativa de memória;
- Origem;
- Autor;
- Licença;
- Restrições de uso comercial;
- Compatibilidade de runtime;
- Arquiteturas de CPU suportadas;
- Data de instalação;
- Versão mínima do provider.

Utilize campos opcionais e estruturas específicas por categoria quando necessário.

Não force modelos diferentes a possuir metadados que não fazem sentido para suas arquiteturas.

Não apresente estimativas de memória como medições reais.

## 9.4. Importação de modelos personalizados

Implemente importação de modelos:

- Gratuitos;
- Open source;
- Comerciais;
- Adquiridos pelo usuário;
- Treinados externamente;
- Desenvolvidos especificamente para Pentelho.

Permita importar tanto arquivos individuais quanto pacotes contendo múltiplos arquivos.

Exemplos de arquivos:

```text
model.onnx
model.onnx.json
model.ggml
tokens.txt
voices.bin
config.json
metadata.json
lexicon.txt
```

Esses nomes são exemplos e não representam um formato universal.

Cada provider deverá declarar os arquivos obrigatórios e opcionais para suas arquiteturas suportadas.

Não considere um arquivo ONNX automaticamente compatível com qualquer engine ONNX.

O usuário deverá conseguir importar novas vozes compatíveis sem modificar o código-fonte do projeto.

Uma arquitetura de modelo ainda não suportada deverá exigir um novo adapter, não uma tentativa de execução genérica e insegura.

## 9.5. Validação

Implemente validações de:

- Formato;
- Integridade;
- Checksum;
- Tamanho;
- Arquivos obrigatórios;
- Arquitetura;
- Compatibilidade com provider;
- Compatibilidade de runtime;
- Compatibilidade de CPU;
- Permissões;
- Metadados;
- Limites de recursos.

Quando possível, realize uma inicialização controlada e uma inferência de teste antes de disponibilizar o modelo.

Execute validações de bibliotecas nativas em ambiente isolado quando houver risco de encerramento do processo principal.

Não permita que um modelo inválido derrube o backend.

## 9.6. Download

Implemente um mecanismo compartilhado de download com:

- Progresso;
- Quantidade de bytes recebidos;
- Tamanho total, quando conhecido;
- Cancelamento;
- Timeout;
- Validação de integridade;
- Limites de armazenamento;
- Tratamento de interrupções;
- Limpeza de arquivos temporários;
- Instalação atômica.

Não disponibilize modelos parcialmente baixados.

Não substitua um modelo funcional por um download incompleto.

Valide URLs, redirecionamentos e destinos para impedir SSRF.

## 9.7. Troca de modelos

Implemente troca segura de modelos.

Fluxo esperado:

1. Solicitar alteração.
2. Validar a configuração.
3. Verificar recursos disponíveis.
4. Inicializar o novo modelo de forma controlada.
5. Executar teste de funcionamento.
6. Confirmar disponibilidade.
7. Aplicar a nova configuração.
8. Liberar o modelo anterior quando não estiver mais em uso.

Caso o novo modelo falhe, preserve ou restaure a configuração funcional anterior.

Considere que carregar dois modelos simultaneamente pode exceder os limites de memória do dispositivo.

Quando a troca simultânea não for possível, implemente uma estratégia controlada de descarregamento e rollback.

Não permita que a troca de modelo comprometa a disponibilidade das demais funcionalidades do backend.

## 9.8. Gerenciamento de armazenamento

Permita consultar:

- Espaço ocupado por modelo;
- Espaço ocupado por categoria;
- Espaço total utilizado;
- Espaço disponível;
- Estimativa de RAM;
- Estado de utilização.

Impeça a exclusão de modelos:

- Ativos;
- Em uso por uma sessão;
- Referenciados por configurações obrigatórias;
- Em processo de instalação;
- Em processo de troca.

Utilize os volumes persistentes existentes.

Não apague modelos previamente instalados durante a migração.

### Critério de conclusão

Todos os providers deverão utilizar o Model Manager para operações compartilhadas de gerenciamento de modelos.

O usuário deverá conseguir instalar, importar, validar, selecionar, testar e remover modelos compatíveis sem modificar o código-fonte.

Modelos inválidos, incompatíveis ou corrompidos não poderão ser ativados nem comprometer a disponibilidade do backend.

---

# ETAPA 10 — Remoção de Python do runtime de voz

## 10.1. Inventário definitivo

Identifique todos os pontos que utilizam Python no projeto.

Classifique cada utilização como:

- Runtime de voz;
- Runtime multimídia;
- Build;
- Testes;
- Treinamento;
- Desenvolvimento;
- Ferramentas auxiliares;
- CI/CD.

Diferencie dependências obrigatórias de dependências opcionais.

## 10.2. Wake word

Elimine a execução de subprocessos Python para cada segmento de áudio.

Substitua a implementação por providers nativos previamente validados.

Priorize:

- Rustpotter;
- openWakeWord executado através de runtime Rust;
- sherpa-onnx.

Mantenha Vosk temporariamente apenas enquanto necessário para comparação e preservação de funcionalidades.

Remova sua dependência Python da wake word após a validação de um substituto.

## 10.3. STT

Mantenha Whisper-rs como implementação nativa principal.

Caso Vosk continue disponível como STT alternativo, utilize uma integração nativa compatível, sem Python obrigatório.

Caso essa integração não seja tecnicamente viável, documente a limitação e apresente alternativas.

Não remova funcionalidades existentes silenciosamente.

## 10.4. TTS

Conclua a migração do Piper para execução nativa.

Garanta que os modelos atualmente instalados permaneçam utilizáveis.

Valide:

- Voz;
- Idioma;
- Velocidade;
- Volume;
- Speaker ID;
- Phonemização;
- Qualidade;
- Latência;
- Reprodução no TeamSpeak.

Remova o virtualenv de voz somente quando nenhum provider ativo depender dele.

## 10.5. Gerenciamento de modelos

Migre para Rust as operações de gerenciamento de modelos que atualmente dependam de scripts Python.

Inclua:

- Download;
- Validação;
- Importação;
- Instalação;
- Remoção;
- Leitura de metadados;
- Verificação de integridade.

## 10.6. Treinamento

Separe ferramentas de treinamento do ambiente de produção.

Python poderá continuar sendo utilizado para:

- Treinamento de modelos KWS;
- Preparação de datasets;
- Conversão de modelos;
- Exportação ONNX;
- Avaliação offline;
- Ferramentas de desenvolvimento.

Essas dependências não deverão ser instaladas no runtime de voz do Raspberry Pi sem necessidade.

## 10.7. yt-dlp

Preserve integralmente a funcionalidade de reprodução de mídia que utiliza yt-dlp.

A remoção de Python do motor de voz não autoriza a remoção de Python necessário ao yt-dlp.

Não refatore a arquitetura de reprodução de músicas ou vídeos para eliminar essa dependência.

Documente claramente por que Python poderá continuar presente na imagem Docker mesmo após a migração completa da Voice Engine.

## 10.8. Validação de independência

Crie uma validação automatizada que demonstre que o pipeline de voz não depende do interpretador Python.

Sempre que possível, execute os testes de voz em um ambiente sem Python disponível no PATH.

Valide:

- VAD;
- Wake word;
- STT;
- TTS;
- Gerenciamento de modelos;
- Sessões;
- Execução de comandos.

### Critério de conclusão

O pipeline principal de voz deverá funcionar sem Python durante a inferência e a síntese.

Dependências Python remanescentes deverão estar documentadas, justificadas e isoladas das funcionalidades de voz.

Caso algum provider legado precise permanecer temporariamente, registre o bloqueio e não declare a migração como concluída.

---

# ETAPA 11 — Isolamento de falhas e gerenciamento de workers

## 11.1. Objetivo

Uma falha em qualquer engine de voz não deverá comprometer o funcionamento geral do Pentelho Soundbar.

Preserve as melhorias de estabilidade e observabilidade já implementadas.

Investigue o estado atual da supervisão de workers antes de introduzir uma nova implementação.

Não duplique mecanismos existentes.

## 11.2. Supervisão de tarefas

Implemente supervisão das tarefas assíncronas relacionadas a:

- Recebimento de áudio;
- Processamento;
- VAD;
- KWS;
- STT;
- TTS;
- Reprodução;
- Gerenciamento de modelos;
- Sessões.

Garanta tratamento explícito de:

- JoinError;
- Panic;
- Cancelamento;
- Timeout;
- Encerramento inesperado;
- Falha de inicialização;
- Falha de comunicação;
- Indisponibilidade de provider.

Não descarte erros silenciosamente.

## 11.3. Isolamento de bibliotecas nativas

Avalie o isolamento de engines nativas em subprocessos persistentes e supervisionados.

Priorize o isolamento de:

- Whisper.cpp;
- GGML;
- ONNX Runtime;
- Engines que utilizam bibliotecas C/C++;
- Providers com histórico de falhas nativas.

Considere:

- SIGILL;
- SIGSEGV;
- SIGABRT;
- SIGKILL;
- OOM;
- Deadlocks;
- Corrupção de memória;
- Falhas de inicialização.

Panic hooks e `catch_unwind` não são suficientes para proteger o processo principal contra falhas nativas.

Não tente continuar executando um processo cujo estado de memória possa estar corrompido.

## 11.4. Workers persistentes

Quando necessário, implemente workers persistentes que mantenham modelos residentes em memória.

Não inicialize um novo processo para cada frame, segmento ou inferência.

A comunicação entre backend e workers deverá possuir:

- Protocolo explícito;
- Versionamento;
- Identificadores de requisição;
- Mensagens tipadas;
- Limites de tamanho;
- Timeout;
- Cancelamento;
- Health status;
- Tratamento de desconexão;
- Validação de mensagens;
- Encerramento controlado.

Avalie IPC local apropriado, como:

- Unix domain sockets;
- Pipes;
- Outros mecanismos locais compatíveis com macOS e Linux.

Não exponha portas de rede adicionais sem necessidade.

Não introduza microsserviços ou containers independentes apenas para isolar uma biblioteca.

## 11.5. Recuperação

Implemente:

- Restart supervisionado;
- Backoff;
- Limite de tentativas;
- Cooldown após falhas consecutivas;
- Detecção de crash loops;
- Estado degradado;
- Recuperação manual ou automática controlada;
- Logs de exit code;
- Logs de sinais de encerramento.

Caso um provider falhe repetidamente, desabilite temporariamente sua utilização em vez de reiniciar indefinidamente.

## 11.6. Controle de recursos

Implemente limites para:

- Threads;
- Inferências simultâneas;
- Sessões simultâneas;
- Memória de buffers;
- Quantidade de modelos residentes;
- Tamanho das filas;
- Tamanho das mensagens IPC;
- Duração das operações.

Evite oversubscription entre Tokio, Whisper, ONNX Runtime e demais bibliotecas.

Considere os quatro núcleos físicos do Raspberry Pi 5 e a execução simultânea de:

- TeamSpeak;
- Reprodução de músicas;
- Reprodução de vídeos;
- Torrents;
- TTS;
- Reconhecimento de voz;
- REST;
- WebSocket.

Não utilize todos os recursos disponíveis apenas porque o dispositivo possui 16 GB de RAM.

## 11.7. Disponibilidade do backend

Garanta que as seguintes funcionalidades permaneçam operacionais quando um provider de voz falhar:

- REST;
- WebSocket;
- Conexão TeamSpeak;
- Soundboard;
- Reprodução de músicas;
- Reprodução de vídeos;
- Gerenciamento de torrents;
- Configurações;
- Histórico.

Diferencie healthcheck geral da aplicação e health status individual dos providers.

A indisponibilidade do STT não deverá tornar todo o backend indisponível.

### Critério de conclusão

Simule falhas de workers e bibliotecas nativas.

Comprove que o backend permanece operacional e que o provider afetado entra em estado de recuperação ou indisponibilidade controlada.

Não considere a funcionalidade validada apenas porque existe um mecanismo de restart.

---

# ETAPA 12 — Trigger Engine e Action Dispatcher

## 12.1. Preservação das regras de negócio

Mantenha o Trigger Engine e Action Dispatcher existentes como responsáveis pela interpretação e execução dos comandos.

Não utilize LLM.

Não introduza:

- APIs de LLM;
- Agentes de IA para interpretação;
- Classificação generativa de intenções;
- Serviços externos de interpretação de comandos.

O reconhecimento deverá continuar determinístico e baseado em regras.

## 12.2. Separação de responsabilidades

Separe explicitamente:

1. Detecção da wake word.
2. Captura do comando.
3. Transcrição.
4. Normalização do texto.
5. Identificação da intenção.
6. Extração de parâmetros.
7. Validação.
8. Verificação de permissões.
9. Preparação da ação.
10. Confirmação falada.
11. Execução.
12. Registro do resultado.

O STT não deverá executar comandos diretamente.

O KWS não deverá possuir conhecimento das regras de negócio.

O TTS não deverá decidir qual ação será executada.

## 12.3. Comandos dinâmicos

Revise a extração de parâmetros dos comandos existentes.

Preserve funcionalidades como:

- Reprodução de músicas;
- Seleção de provider musical;
- Pausar;
- Continuar;
- Pular;
- Parar;
- Alterar volume;
- Reproduzir vídeos;
- Reproduzir sons;
- Síntese de voz;
- Movimentação do bot.

Preserve templates personalizados e configurações existentes.

Não crie novos comandos fora do escopo aprovado.

## 12.4. Permissões

Valide permissões antes de preparar ou executar uma ação.

Considere:

- Usuário;
- Origem;
- Canal;
- Sessão;
- Permissões existentes;
- Restrições administrativas.

Não permita que uma interface alternativa, como navegador ou REST, contorne as permissões existentes.

## 12.5. Idempotência

Garanta que uma mesma solicitação não execute uma ação mais de uma vez.

Utilize identificadores de sessão, solicitação e correlação.

Considere:

- Retries;
- Eventos duplicados;
- Reconexões;
- Timeouts;
- Respostas atrasadas;
- Falhas após execução parcial.

Não repita automaticamente ações não idempotentes quando o resultado anterior for desconhecido.

## 12.6. Eventos e resultados

Padronize os resultados das ações.

Diferencie:

- Wake word rejeitada;
- Falha de captura;
- Falha de transcrição;
- Comando não reconhecido;
- Comando inválido;
- Permissão negada;
- Provider indisponível;
- Falha de preparação;
- Falha de confirmação TTS;
- Falha de execução;
- Execução concluída.

Preserve a integração com o histórico existente.

### Critério de conclusão

Uma transcrição válida deverá produzir o mesmo resultado de negócio independentemente do provider STT ou da interface utilizada.

A execução deverá continuar determinística, autorizada e protegida contra duplicação.

---

# ETAPA 13 — Banco de dados e configurações

Esta etapa deverá ser iniciada quando os contratos de domínio estiverem definidos e evoluir junto com as etapas que necessitarem de persistência.

Não deixe todas as migrações para o final da refatoração.

## 13.1. Auditoria do schema

Analise o schema atual relacionado a:

- Configurações de voz;
- Voice triggers;
- Modelos;
- Providers;
- Histórico;
- Configurações TTS;
- Configurações STT;
- Configurações de wake word.

Preserve a arquitetura de banco de dados consolidada anteriormente.

Não recrie tabelas duplicadas nem reintroduza históricos paralelos.

## 13.2. Separação de configurações

Separe conceitualmente as configurações de:

- VAD;
- KWS;
- STT;
- TTS;
- Sessões;
- Providers;
- Modelos;
- Workers.

Cada categoria deverá possuir validação independente.

Evite uma estrutura única excessivamente grande que contenha campos específicos de todas as engines.

Utilize configurações tipadas e versionadas.

Não transforme configurações em JSON arbitrário sem validação.

## 13.3. Persistência de providers e modelos

Permita persistir:

- Provider VAD ativo;
- Provider KWS ativo;
- Modelo KWS ativo;
- Provider STT ativo;
- Modelo STT ativo;
- Provider TTS ativo;
- Modelo TTS ativo;
- Voz padrão;
- Configurações específicas;
- Fallback configurado;
- Catálogo de modelos;
- Catálogo de vozes;
- Metadados de instalação.

Não persista estados transitórios de sessão como se fossem configurações permanentes.

Após reinicialização, sessões antigas não deverão voltar automaticamente ao estado ListeningCommand.

## 13.4. Migração

Crie migrações compatíveis com o banco de dados atualmente utilizado.

Preserve:

- Usuários;
- Permissões;
- Comandos;
- Voice triggers;
- Configurações personalizadas;
- Templates TTS;
- Histórico;
- Modelos;
- Vozes;
- Preferências existentes.

Não apague o banco de dados.

Não solicite ao usuário que exclua o SQLite para iniciar uma nova baseline.

Não apague volumes.

Não modifique retroativamente migrações já aplicadas de forma que comprometa instalações existentes.

Utilize transações quando apropriado.

Documente:

- Backup;
- Migração;
- Validação;
- Rollback;
- Compatibilidade entre versões;
- Procedimento de recuperação.

Teste tanto instalações novas quanto bancos existentes.

## 13.5. Aplicação de configurações

Implemente validação antes de aplicar novas configurações.

Uma configuração inválida não deverá substituir a última configuração funcional.

Considere:

- Provider inexistente;
- Modelo ausente;
- Modelo incompatível;
- Credencial inválida;
- Configuração fora dos limites;
- Recursos insuficientes;
- Falha de inicialização.

A alteração deverá ser atômica do ponto de vista da aplicação.

## 13.6. Credenciais

Proteja credenciais de providers comerciais.

Utilize mecanismos seguros compatíveis com a infraestrutura existente.

Não registre:

- API keys;
- Access tokens;
- AWS credentials;
- Azure credentials;
- ElevenLabs credentials;
- Senhas.

Não exponha valores secretos em respostas REST, eventos WebSocket ou logs.

A interface deverá informar se uma credencial está configurada sem retornar seu valor.

### Critério de conclusão

O backend deverá migrar instalações existentes sem perda de dados e preservar as configurações após reinicialização.

Falhas de configuração deverão manter o último estado funcional ou produzir um estado degradado explícito e recuperável.

---

# ETAPA 14 — REST, WebSocket e interfaces independentes

## 14.1. Objetivo

Disponibilize a Voice Engine independentemente do TeamSpeak.

O motor deverá poder ser utilizado através de:

- TeamSpeak;
- REST;
- WebSocket;
- Navegador.

Não duplique regras de negócio entre essas interfaces.

Todas deverão utilizar os mesmos casos de uso e contratos de aplicação.

## 14.2. REST

Implemente ou adapte endpoints para:

- Consultar providers;
- Consultar capacidades;
- Consultar health status;
- Consultar configurações;
- Alterar configurações;
- Listar modelos;
- Importar modelos;
- Baixar modelos;
- Cancelar downloads;
- Validar modelos;
- Ativar modelos;
- Remover modelos;
- Listar vozes;
- Testar TTS;
- Executar síntese TTS;
- Testar STT;
- Transcrever arquivos de áudio;
- Testar wake word;
- Consultar estado das sessões.

Utilize as convenções REST existentes.

Como referência, considere:

```text
GET    /api/voice/providers
GET    /api/voice/providers/{id}/health

GET    /api/voice/settings
PUT    /api/voice/settings

GET    /api/voice/models
POST   /api/voice/models/import
POST   /api/voice/models/download
POST   /api/voice/models/{id}/validate
POST   /api/voice/models/{id}/activate
DELETE /api/voice/models/{id}

GET    /api/voice/voices

POST   /api/voice/tts/synthesize
POST   /api/voice/stt/transcribe
POST   /api/voice/kws/detect

GET    /api/voice/sessions
```

Esses endpoints são sugestões de organização.

Não crie rotas duplicadas caso já existam endpoints equivalentes.

Preserve compatibilidade com consumidores existentes quando possível.

## 14.3. TTS independente

Permita sintetizar texto sem conexão TeamSpeak.

O resultado deverá poder ser:

- Retornado como áudio;
- Reproduzido pelo navegador;
- Encaminhado ao adapter TeamSpeak quando solicitado.

A síntese não deverá implicar automaticamente reprodução.

Preserve a separação entre `TtsProvider` e `AudioOutputPort`.

## 14.4. STT por upload

Permita enviar um arquivo de áudio para transcrição.

Valide:

- Formato;
- Tamanho;
- Duração;
- Sample rate;
- Quantidade de canais;
- Limites de processamento.

Utilize Streamforge-rs para normalização quando apropriado.

Uma transcrição solicitada pela API não deverá executar automaticamente um comando.

## 14.5. KWS por upload

Permita testar um arquivo de áudio utilizando o provider KWS selecionado.

Retorne informações como:

- Palavra detectada;
- Modelo utilizado;
- Provider;
- Score;
- Threshold;
- Timestamp da detecção, quando disponível;
- Latência;
- Motivo de rejeição.

O teste não deverá abrir uma sessão real de voz nem executar ações.

## 14.6. WebSocket

Publique eventos relacionados a:

- Alterações de estado de sessão;
- Detecção de wake word;
- Início de captura;
- Final de captura;
- Início de transcrição;
- Final de transcrição;
- Início de síntese;
- Final de síntese;
- Execução;
- Falhas;
- Progresso de downloads;
- Alterações de health status.

Utilize correlation IDs.

Evite publicar eventos de alta frequência desnecessários.

Não envie áudio bruto, conversas ou transcrições completas em eventos globais por padrão.

Respeite autenticação e autorização por sessão.

## 14.7. Captura pelo navegador

Implemente captura de áudio através das APIs disponíveis no navegador.

Avalie:

- MediaDevices;
- Web Audio API;
- AudioWorklet;
- MediaRecorder;
- WebSocket;
- WebRTC, quando tecnicamente justificado.

Não introduza WebRTC adicional se os contratos existentes e WebSocket forem suficientes para o fluxo aprovado.

Considere:

- Permissão de microfone;
- Contexto seguro HTTPS ou localhost;
- Cancelamento;
- Desconexão;
- Latência;
- Backpressure;
- Isolamento por usuário;
- Formato de áudio;
- Compatibilidade entre navegadores.

O navegador deverá utilizar o mesmo motor de voz do TeamSpeak.

## 14.8. OpenAPI

Atualize a documentação OpenAPI.

Documente:

- Requests;
- Responses;
- Erros;
- Autenticação;
- Permissões;
- Limites;
- Uploads;
- Formatos de áudio;
- Providers;
- Capacidades;
- Estados.

Não exponha informações internas ou credenciais na documentação.

### Critério de conclusão

O backend deverá inicializar e permitir testes de VAD, KWS, STT e TTS mesmo sem uma conexão TeamSpeak ativa.

As interfaces deverão compartilhar os mesmos casos de uso, sem duplicação de regras de negócio.

---

# ETAPA 15 — Frontend e experiência de configuração

## 15.1. Objetivo

Reestruture a interface de configuração de voz para refletir a nova arquitetura.

O usuário deverá compreender claramente a diferença entre:

- Detecção de fala;
- Wake word;
- Reconhecimento de comandos;
- Síntese de voz;
- Modelos;
- Providers;
- Sessões.

Não concentre todas as configurações em um formulário único e excessivamente grande.

Preserve a identidade visual e os componentes existentes.

## 15.2. Organização

Separe a interface em áreas como:

```text
Voice Engine
├── Overview
├── Voice Activity Detection
├── Wake Word
├── Speech to Text
├── Text to Speech
├── Models
├── Voice Sessions
└── Diagnostics
```

Adapte a navegação à estrutura atual do frontend.

Não introduza páginas redundantes.

## 15.3. Overview

Exiba:

- Estado geral da Voice Engine;
- Provider VAD ativo;
- Provider KWS ativo;
- Provider STT ativo;
- Provider TTS ativo;
- Modelos selecionados;
- Estado operacional;
- Disponibilidade;
- Falhas recentes relevantes;
- Estado das sessões.

Diferencie provider instalado, configurado e operacional.

## 15.4. VAD

Permita configurar:

- Provider;
- Modelo, quando aplicável;
- Threshold;
- Duração mínima de fala;
- Duração máxima;
- Pre-roll;
- Silêncio;
- Parâmetros suportados.

Exiba somente opções disponíveis para o provider selecionado.

## 15.5. Wake Word

Permita configurar:

- Provider KWS;
- Modelo;
- Palavra de ativação;
- Sensibilidade;
- Threshold;
- Política de ativação;
- Cooldown;
- Ativação isolada;
- Comando na mesma frase;
- Timeout de sessão.

Não utilize um slider universal de sensibilidade sem respeitar as diferenças entre os scores dos providers.

Exiba descrições que expliquem o comportamento de cada configuração.

Disponibilize teste isolado da wake word.

O teste deverá permitir observar detecções e rejeições sem executar comandos reais.

## 15.6. STT

Permita configurar:

- Provider;
- Modelo;
- Idioma;
- Threads;
- Timeout;
- Parâmetros de inferência;
- Configurações suportadas.

Disponibilize teste através de:

- Upload de áudio;
- Captura pelo microfone.

Exiba:

- Transcrição;
- Provider utilizado;
- Modelo;
- Latência;
- Resultado;
- Erros.

Não execute ações automaticamente durante testes de STT.

## 15.7. TTS

Permita configurar:

- Engine;
- Modelo;
- Voz;
- Speaker ID;
- Idioma;
- Velocidade;
- Volume;
- Fallback;
- Configurações específicas.

Preserve as configurações atuais.

Permita testar uma voz sem modificar a configuração ativa.

Disponibilize:

- Campo de texto para síntese;
- Reprodução do resultado;
- Seleção de voz;
- Preview;
- Seleção de voz por comando;
- Seleção de voz por evento;
- Indicação de provider local ou comercial.

Não envie texto para providers externos durante previews sem configuração explícita.

## 15.8. Gerenciamento de modelos

Implemente uma interface centralizada para:

- Listar modelos;
- Filtrar por categoria;
- Filtrar por provider;
- Consultar compatibilidade;
- Baixar;
- Importar;
- Validar;
- Ativar;
- Desativar;
- Remover;
- Consultar licença;
- Consultar tamanho;
- Consultar estimativa de memória;
- Acompanhar downloads;
- Cancelar operações.

Permita importação de modelos comerciais e personalizados.

O formulário deverá solicitar os arquivos exigidos pela arquitetura selecionada.

Não permita selecionar modelos incompatíveis como se estivessem disponíveis.

## 15.9. Sessões de voz

Exiba o estado atual das sessões.

Considere:

- Idle;
- WakeDetected;
- Acknowledging;
- ListeningCommand;
- Transcribing;
- Executing;
- Cooldown.

Exiba informações operacionais sem expor conteúdo privado das conversas.

Permita visualizar erros e motivos de encerramento conforme as permissões existentes.

## 15.10. Providers comerciais

Exiba configurações específicas para:

- ElevenLabs;
- Azure Speech;
- Amazon Polly.

Proteja credenciais.

Não retorne secrets já configurados.

Exiba indicação clara de que esses providers utilizam serviços externos e podem gerar custos.

Não habilite providers comerciais automaticamente.

## 15.11. Formulários

Utilize TanStack Form.

Não utilize React Hook Form.

Preserve os padrões existentes de validação e integração com a API.

Evite:

- Duplicação de estado;
- Sincronização manual desnecessária;
- Excesso de `useState`;
- Uso inadequado de `useEffect`;
- Flicker;
- Re-renderizações desnecessárias;
- Requisições duplicadas;
- Atualizações otimistas inseguras.

Separe estado de formulário, estado de servidor e estado transitório de interface.

Utilize a infraestrutura de gerenciamento de dados existente no projeto.

## 15.12. Capacidades dinâmicas

O frontend deverá consultar as capacidades declaradas pelos providers.

Não mantenha listas duplicadas e desatualizadas de funcionalidades no frontend.

Não apresente configurações que o provider não suporta.

Uma nova voz compatível deverá aparecer no catálogo após instalação e validação, sem exigir alterações no código React.

### Critério de conclusão

O usuário deverá conseguir configurar e testar independentemente VAD, KWS, STT e TTS, instalar modelos personalizados e identificar claramente quais providers estão operacionais.

A interface deverá preservar as funcionalidades existentes e não introduzir flicker ou regressões de usabilidade.

---

# ETAPA 16 — Observabilidade, segurança e privacidade

Esta etapa é transversal e deverá acompanhar toda a implementação.

Não deixe a instrumentação para depois da conclusão das funcionalidades.

## 16.1. Preservação da observabilidade existente

Preserve todas as melhorias anteriores de logging, diagnóstico e tratamento de erros.

Utilize:

- `tracing`;
- `tracing-subscriber`;
- Logs estruturados;
- Formato JSON em produção;
- Configuração granular de níveis.

Não introduza uma segunda infraestrutura de logging sem justificativa.

## 16.2. Correlation IDs

Associe correlation IDs a:

- Sessões;
- Detecções;
- Transcrições;
- Sínteses;
- Execuções;
- Downloads;
- Trocas de modelos;
- Operações de workers.

Permita acompanhar uma interação completa através dos logs.

## 16.3. Logs de wake word

Registre informações relevantes como:

- Provider;
- Modelo;
- Score;
- Threshold;
- Resultado;
- Motivo de rejeição;
- Duração do processamento;
- Identificador da origem;
- Estado da sessão;
- Supressão por cooldown;
- Supressão por reprodução do bot;
- Descontinuidade de áudio.

Não registre áudio bruto por padrão.

Não registre o conteúdo integral das conversas.

Não registre individualmente cada frame em produção.

## 16.4. Logs da máquina de estados

Registre:

- Estado anterior;
- Próximo estado;
- Evento;
- Correlation ID;
- Motivo da transição;
- Duração no estado;
- Timeout;
- Cancelamento;
- Resultado.

Garanta que seja possível identificar por que uma sessão foi aberta e por que foi encerrada.

## 16.5. Métricas

Instrumente:

- Latência de VAD;
- Latência de KWS;
- Latência de STT;
- Latência de TTS;
- Latência total;
- Ocupação de filas;
- Pacotes recebidos;
- Pacotes descartados;
- Falhas de decodificação;
- Inferências simultâneas;
- Workers ativos;
- Restarts;
- Timeouts;
- Consumo de memória, quando mensurável;
- Consumo de CPU, quando mensurável.

Utilize agregação e rate limiting.

Não introduza Prometheus, Grafana ou infraestrutura externa de monitoramento sem autorização.

## 16.6. Segurança de uploads

Valide uploads de modelos e áudio.

Implemente proteção contra:

- Path traversal;
- Arquivos excessivamente grandes;
- Arquivos compactados maliciosos;
- Zip bombs;
- Symlinks indevidos;
- Sobrescrita de arquivos;
- Formatos incompatíveis;
- Arquivos parcialmente enviados;
- Esgotamento de disco;
- Esgotamento de memória.

Não execute scripts ou código arbitrário incluído em pacotes de modelos.

Trate modelos externos como conteúdo não confiável.

## 16.7. Segurança de serviços remotos

Valide endpoints e configurações de providers remotos.

Proteja contra:

- SSRF;
- Redirecionamentos indevidos;
- Exposição de credenciais;
- Timeouts indefinidos;
- Respostas excessivamente grandes;
- Respostas inválidas;
- Requisições duplicadas com cobrança.

Não permita que um provider remoto configurável acesse arbitrariamente serviços internos ou endpoints de metadados.

## 16.8. Privacidade

Por padrão, não armazene:

- Áudio bruto;
- Conversas;
- Gravações de usuários;
- Transcrições completas de conversas;
- Credenciais;
- Conteúdo sensível utilizado em síntese.

Preserve somente os dados necessários para funcionamento, histórico autorizado e diagnóstico operacional.

Não envie áudio ou texto para serviços externos sem configuração explícita.

A utilização de TTS comercial deverá ser claramente identificada como processamento externo.

## 16.9. Health status

Disponibilize health status individual de:

- VAD;
- KWS;
- STT;
- TTS;
- Model Manager;
- Workers.

Diferencie:

- Healthy;
- Initializing;
- Degraded;
- Unavailable;
- Recovering;
- Disabled.

Adapte os nomes aos padrões existentes.

Não considere uma engine saudável apenas porque seu processo está ativo.

## 16.10. Diagnóstico

Atualize os scripts de diagnóstico existentes.

Inclua informações sobre:

- Providers;
- Modelos;
- Sessões;
- Workers;
- Restarts;
- Exit codes;
- Arquitetura;
- Extensões de CPU;
- Limites do container;
- Recursos;
- Filas;
- Erros recentes.

Não exporte secrets ou conversas.

Os scripts deverão ser somente leitura por padrão.

### Critério de conclusão

Deverá ser possível identificar, através dos logs e informações de diagnóstico, por que uma wake word foi aceita, rejeitada ou seguida de uma falha.

A instrumentação não deverá comprometer significativamente a latência, o consumo de recursos ou a privacidade.

---

# ETAPA 17 — Testes e benchmarks

Os testes deverão acompanhar todas as etapas.

Esta etapa consolida a validação funcional, arquitetural e de desempenho.

## 17.1. Testes unitários

Crie testes para:

- Contratos VAD;
- Contratos KWS;
- Contratos STT;
- Contratos TTS;
- Provider Registry;
- Model Manager;
- Máquina de estados;
- Políticas de ativação;
- Cancelamento;
- Timeouts;
- Validação de configurações;
- Extração de parâmetros;
- Permissões;
- Idempotência;
- Cache TTS;
- Backpressure.

Utilize mocks e relógios controlados quando apropriado.

Evite testes dependentes de sleeps arbitrários.

## 17.2. Testes de integração

Crie testes com modelos reais.

Inclua:

- Earshot;
- Silero VAD;
- Rustpotter;
- openWakeWord;
- sherpa-onnx KWS;
- Whisper;
- Piper nativo;
- sherpa-onnx TTS;
- VITS compatível;
- Kokoro ONNX;
- eSpeak NG.

Teste providers comerciais através de mocks e testes de contrato.

Não realize chamadas comerciais reais sem autorização.

Diferencie claramente testes simulados de testes reais de inferência.

## 17.3. Dataset de wake word

Crie um conjunto de avaliação específico para Pentelho.

Inclua exemplos positivos:

- Pentelho falado isoladamente;
- Diferentes locutores;
- Diferentes sotaques brasileiros;
- Diferentes velocidades;
- Diferentes volumes;
- Diferentes microfones;
- Ruído ambiente;
- Compressão Opus;
- Wake word seguida de comando.

Inclua exemplos negativos:

- Conversas normais;
- Conversas prolongadas;
- Palavras foneticamente semelhantes;
- Música;
- Filmes;
- Ruídos;
- Silêncio;
- Áudio do próprio bot;
- Menções à palavra Pentelho em contextos não autorizados pela política de ativação.

Diferencie uma detecção acústica correta de uma ativação contextual incorreta.

Uma menção real à palavra Pentelho no meio de uma conversa pode ser detectada corretamente pelo KWS, mas rejeitada pela política de ativação.

## 17.4. Separação de datasets

Mantenha conjuntos separados para:

- Treinamento;
- Validação;
- Calibração de thresholds;
- Teste final.

Evite utilizar gravações do mesmo locutor ou variantes da mesma amostra em conjuntos que deveriam ser independentes.

Não utilize o dataset final para ajustar thresholds repetidamente.

Documente:

- Origem;
- Licença;
- Quantidade de amostras;
- Quantidade de locutores;
- Duração total;
- Distribuição dos exemplos;
- Limitações.

## 17.5. Métricas de KWS

Meça:

- True Positives;
- False Positives;
- True Negatives;
- False Negatives;
- Precision;
- Recall;
- False Acceptance Rate;
- False Rejection Rate;
- False activations per hour;
- Detection latency.

Defina explicitamente o denominador de cada métrica.

Não compare scores internos de engines diferentes como se fossem equivalentes.

Produza curvas de desempenho para diferentes thresholds quando possível.

Escolha thresholds utilizando o conjunto de validação e avalie o resultado no conjunto de teste independente.

## 17.6. Benchmarks de providers

Compare:

### VAD

- Earshot;
- Silero VAD.

### KWS

- Vosk corrigido;
- Rustpotter;
- openWakeWord;
- sherpa-onnx.

Inclua Porcupine somente se houver condições autorizadas para realizar testes reais.

### STT

- Whisper Tiny;
- Whisper Base;
- Whisper Small;
- Modelos quantizados compatíveis;
- Alternativas efetivamente disponíveis.

### TTS

- Piper atual como baseline;
- Piper nativo;
- sherpa-onnx;
- VITS;
- Kokoro;
- eSpeak NG.

Inclua outros providers somente quando houver modelos compatíveis e autorização necessária.

## 17.7. Métricas de desempenho

Colete:

- CPU em repouso;
- CPU durante inferência;
- CPU durante síntese;
- RAM em repouso;
- RAM com modelo carregado;
- Pico de RAM;
- Tempo de carregamento;
- Latência de detecção;
- Latência de transcrição;
- Latência de síntese;
- Tempo até início da reprodução;
- Real-time factor;
- Tamanho do modelo;
- Tamanho do executável;
- Tamanho da imagem Docker;
- Ocupação das filas;
- Pacotes descartados.

Quando houver quantidade suficiente de amostras, apresente:

- Média;
- Mediana;
- P95;
- P99;
- Mínimo;
- Máximo.

Informe quantidade de execuções e condições do teste.

Não apresente percentis sem quantidade adequada de amostras.

## 17.8. Ambientes

Execute validações em:

- macOS;
- Linux ARM64 em Docker;
- Raspberry Pi 5 real.

Não trate Docker ARM64 executado no macOS como equivalente ao Raspberry Pi 5.

O Cortex-A76 possui características de desempenho e extensões de CPU próprias.

Caso não exista acesso ao Raspberry Pi, prepare scripts reproduzíveis para execução manual.

Não invente resultados.

## 17.9. Testes de concorrência

Valide:

- Dois ou mais usuários falando;
- Sessões simultâneas;
- Usuários em canais diferentes;
- Áudio atrasado;
- Pacotes fora de ordem;
- Desconexão;
- Reconexão;
- Cancelamento;
- Saturação de filas;
- Inferência lenta;
- TTS simultâneo;
- Reprodução de música durante reconhecimento;
- Reprodução de vídeo durante reconhecimento;
- Troca de modelo durante atividade.

Garanta isolamento entre sessões.

## 17.10. Testes de falhas

Simule:

- Modelo ausente;
- Modelo inválido;
- Modelo corrompido;
- Falha de inicialização;
- Falha de inferência;
- Timeout;
- Worker encerrado;
- SIGILL em subprocesso de teste;
- SIGSEGV em subprocesso de teste;
- Falha de comunicação IPC;
- Provider remoto indisponível;
- Credencial inválida;
- Rate limiting;
- Falha de reprodução;
- Falha de persistência;
- Espaço insuficiente;
- Cancelamento de download.

Execute testes de falhas nativas em ambientes controlados, nunca provocando crashes intencionais no backend de produção.

Garanta recuperação controlada e disponibilidade das funcionalidades não afetadas.

## 17.11. Regressão TTS

Compare o comportamento antes e depois da refatoração.

Valide:

- Voz atual;
- Idioma;
- Velocidade;
- Volume;
- Resposta de ativação;
- Templates;
- Respostas de erro;
- Confirmações dinâmicas;
- Reprodução TeamSpeak;
- Preview;
- Fallback;
- Cancelamento;
- Cache.

Não considere o TTS preservado apenas porque a engine produz algum áudio.

## 17.12. Regressão de comandos

Valide todos os comandos existentes.

Inclua:

- Comandos válidos;
- Comandos inválidos;
- Permissões;
- Parâmetros dinâmicos;
- Providers musicais;
- Templates personalizados;
- Execução única;
- Histórico;
- Falhas;
- Confirmação TTS antes da execução.

## 17.13. Testes arquiteturais

Valide:

- Ausência de dependências concretas no domínio;
- Ausência de ciclos;
- Separação entre interfaces e aplicação;
- Independência do TeamSpeak;
- Independência dos providers;
- Preservação dos boundaries de Streamforge-rs;
- Ausência de duplicação de regras de negócio;
- Ausência de dependência obrigatória de Python no pipeline de voz.

Utilize as ferramentas e scripts arquiteturais existentes.

Não enfraqueça regras para fazer os testes passarem.

## 17.14. Critérios de aceitação quantitativos

Estabeleça critérios de aceitação a partir da baseline registrada na Etapa 0.

Priorize:

- Redução de ativações involuntárias;
- Manutenção de boa taxa de reconhecimento legítimo;
- Redução da latência de ativação;
- Redução do descarte de pacotes;
- Ausência de reinicializações do backend causadas por falhas isoláveis de voz;
- Preservação do TTS;
- Consumo controlado de CPU e RAM;
- Estabilidade durante execução prolongada.

Não invente metas numéricas arbitrárias sem baseline.

Apresente os resultados obtidos e proponha limites objetivos de aceitação.

Caso não seja possível determinar um provider vencedor, documente os trade-offs e mantenha as alternativas disponíveis.

### Critério de conclusão

A Voice Engine deverá possuir cobertura funcional, arquitetural e de regressão suficiente para comprovar os requisitos implementados.

O provider KWS recomendado deverá ser escolhido com base em evidências reais, especialmente falsos positivos por hora, falsos negativos, latência e consumo de recursos no Raspberry Pi.

---

# ETAPA 18 — Docker, CI/CD e compatibilidade ARM64

## 18.1. Dockerfile

Revise o Dockerfile do backend Rust.

Separe:

- Dependências de build;
- Dependências de runtime;
- Bibliotecas nativas;
- Workers;
- Modelos;
- Ferramentas de diagnóstico;
- Dependências opcionais.

Utilize multi-stage build.

Não inclua compiladores e ferramentas de treinamento na imagem final sem necessidade.

Não inclua todos os modelos disponíveis dentro da imagem Docker.

Preserve modelos em volumes persistentes.

## 18.2. Compatibilidade Cortex-A76

Garanta compatibilidade com o Raspberry Pi 5.

Investigue flags de compilação de:

- Rust;
- C;
- C++;
- CMake;
- Whisper.cpp;
- GGML;
- ONNX Runtime;
- sherpa-onnx;
- Outras bibliotecas nativas introduzidas.

Verifique utilização de:

- NEON;
- Dot Product;
- I8MM;
- SVE;
- SVE2;
- Extensões ARM específicas.

Não presuma que todas as extensões disponíveis no runner ARM64 do GitHub Actions existem no Raspberry Pi.

Evite `-march=native` e configurações equivalentes em builds destinados a distribuição, salvo quando houver justificativa e garantia de compatibilidade.

Preserve otimizações suportadas pelo Cortex-A76.

Não desabilite indiscriminadamente otimizações ARM64.

Valide o binário e as bibliotecas produzidas no ambiente de destino.

## 18.3. Versionamento

Fixe versões das bibliotecas nativas e runtimes introduzidos.

Preserve:

- Cargo.lock;
- Lockfiles do frontend;
- Versões das imagens base;
- Versões de dependências externas;
- Checksums quando disponíveis.

Não utilize `latest` indiscriminadamente para dependências críticas.

Garanta builds reproduzíveis.

## 18.4. Toolchains

Respeite a política existente de Mise.

Mantenha Mise como referência central das versões do projeto.

Permita utilização de ferramentas nativas quando suas versões forem compatíveis.

Não introduza uma segunda estratégia de gerenciamento de toolchains.

Não exija Mise no runtime de produção sem necessidade.

Preserve:

- Makefile;
- Turborepo;
- Scripts existentes;
- Fluxo de desenvolvimento local;
- Fluxo de CI.

## 18.5. Imagem final

Meça:

- Tamanho da imagem anterior;
- Tamanho da imagem nova;
- Tamanho do executável Rust;
- Tamanho dos workers;
- Tamanho das bibliotecas nativas;
- Tamanho dos modelos;
- Dependências remanescentes.

Diferencie:

- Tamanho do executável;
- Tamanho do diretório `target`;
- Tamanho da imagem Docker;
- Tamanho dos volumes persistentes.

Não reduza desempenho de inferência apenas para obter um executável menor.

Priorize estabilidade e desempenho no Raspberry Pi.

## 18.6. Docker Compose

Preserve:

- Volumes;
- Banco de dados;
- Modelos;
- Configurações;
- Redes;
- Portas;
- Healthchecks;
- Políticas de restart;
- Serviços existentes.

Não altere:

- ZeroTier;
- Firewall;
- Exposição pública;
- Configuração TeamSpeak;
- Infraestrutura de produção.

Adapte healthchecks somente quando necessário para refletir corretamente a disponibilidade do backend.

A falha de um provider opcional não deverá provocar reinicialização desnecessária do container.

## 18.7. CI

Adapte os workflows existentes para validar as novas dependências e arquiteturas.

Inclua, quando aplicável:

- Build Linux ARM64;
- Testes Rust;
- Testes frontend;
- Testes arquiteturais;
- Testes de providers;
- Testes de modelos reais;
- Build Docker;
- Validação de dependências nativas;
- Verificação de compatibilidade.

Separe testes rápidos de testes pesados que exigem modelos maiores.

Não remova testes existentes para reduzir o tempo de CI.

Não marque testes críticos como ignorados apenas porque são difíceis de executar.

Documente claramente testes que exigem hardware específico ou credenciais.

## 18.8. Segurança de dependências

Analise as novas dependências introduzidas.

Verifique:

- Vulnerabilidades conhecidas;
- Licenças;
- Manutenção;
- Dependências transitivas;
- Dependências duplicadas;
- Bibliotecas nativas;
- Código executado durante build.

Respeite a política de auditoria de segurança definida no `AGENTS.MD`.

Não introduza forks, patches ou dependências Git sem justificativa técnica.

Não enfraqueça verificações existentes.

### Critério de conclusão

A imagem Docker deverá ser reproduzível, compatível com Linux ARM64 e preparada para execução no Cortex-A76.

A refatoração não deverá alterar a infraestrutura de produção nem comprometer volumes, configurações ou funcionalidades existentes.

A validação definitiva no Raspberry Pi deverá ser registrada separadamente da validação em runners ARM64.

---

# ETAPA 19 — Documentação, validação consolidada e entrega

## 19.1. Documentação arquitetural

Documente a arquitetura final da Voice Engine.

Inclua:

- Diagrama de componentes;
- Diagrama de dependências;
- Fluxo de áudio;
- Fluxo de wake word;
- Fluxo de reconhecimento;
- Fluxo de síntese;
- Fluxo de execução de comandos;
- Máquina de estados;
- Ciclo de vida das sessões;
- Ciclo de vida dos providers;
- Ciclo de vida dos modelos;
- Comunicação entre backend e workers;
- Estratégia de isolamento de falhas;
- Estratégia de recuperação;
- Estratégia de persistência;
- Boundaries entre domínio, aplicação, infraestrutura e interfaces.

Utilize Mermaid para os diagramas, respeitando os padrões de documentação existentes.

Documente as responsabilidades de cada módulo e as direções permitidas de dependência.

A documentação deverá representar a arquitetura efetivamente implementada, não apenas a arquitetura inicialmente planejada.

## 19.2. Documentação do fluxo de voz

Documente detalhadamente o fluxo completo:

```text
Audio Input
    ↓
Audio Decoding
    ↓
Audio Normalization
    ↓
VAD / KWS
    ↓
Wake Word Validation
    ↓
Voice Session
    ↓
TTS Acknowledgement
    ↓
Command Capture
    ↓
STT
    ↓
Trigger Engine
    ↓
Permission Validation
    ↓
Prepared Action
    ↓
TTS Confirmation
    ↓
Action Dispatcher
    ↓
Execution Result
    ↓
Cooldown
    ↓
Idle
```

O diagrama representa o fluxo padrão de ativação isolada.

Documente separadamente o fluxo que permite wake word e comando na mesma frase.

Explique:

- Quando cada engine é executada;
- Quais modelos permanecem carregados;
- Quando o áudio é descartado;
- Quando uma sessão é criada;
- Quando uma sessão é encerrada;
- Como a identidade do usuário é preservada;
- Como falsos positivos são tratados;
- Como o áudio do próprio bot é ignorado;
- Como timeouts e cancelamentos funcionam;
- Como falhas são recuperadas;
- Como comandos duplicados são evitados.

## 19.3. Documentação das dependências

Crie uma tabela consolidada de todas as dependências relacionadas à Voice Engine.

Para cada dependência, informe:

- Nome;
- Versão;
- Categoria;
- Responsabilidade;
- Linguagem de implementação;
- Licença;
- Runtime necessário;
- Dependências nativas;
- Compatibilidade macOS;
- Compatibilidade Linux ARM64;
- Compatibilidade Raspberry Pi 5;
- Necessidade de Python;
- Obrigatória ou opcional;
- Consumo de recursos, quando medido.

Organize as dependências por categoria:

- Audio Processing;
- VAD;
- KWS;
- STT;
- TTS;
- ONNX Runtime;
- Model Management;
- Worker Supervision;
- IPC;
- Observability;
- Persistence;
- External Providers.

Produza também uma comparação entre as dependências anteriores e posteriores à refatoração.

Identifique:

- Dependências mantidas;
- Dependências adicionadas;
- Dependências removidas;
- Dependências substituídas;
- Dependências temporariamente preservadas;
- Dependências que ainda exigem Python.

Justifique cada nova dependência introduzida.

## 19.4. Documentação dos providers

Crie uma matriz de capacidades dos providers implementados.

Para cada provider, documente:

- Categoria;
- Engine;
- Runtime;
- Modelos compatíveis;
- Idiomas suportados;
- Suporte comprovado a português brasileiro;
- Execução local ou remota;
- Necessidade de internet;
- Necessidade de credenciais;
- Necessidade de licença comercial;
- Suporte a modelos personalizados;
- Suporte a streaming;
- Suporte a cancelamento;
- Suporte a múltiplas sessões;
- Compatibilidade ARM64;
- Consumo de CPU;
- Consumo de RAM;
- Latência;
- Limitações conhecidas;
- Estado de validação.

Diferencie funcionalidades suportadas pela biblioteca original das funcionalidades efetivamente implementadas e testadas no Pentelho Soundbar.

Não declare suporte a uma funcionalidade apenas porque ela existe na documentação do provider.

## 19.5. Guia de implementação de novos providers

Documente como um desenvolvedor poderá adicionar um novo provider de:

- VAD;
- KWS;
- STT;
- TTS.

O guia deverá explicar:

1. Qual contrato implementar.
2. Onde adicionar o adapter.
3. Como declarar capacidades.
4. Como definir configurações específicas.
5. Como registrar o provider.
6. Como integrar o Model Manager.
7. Como implementar inicialização.
8. Como implementar health status.
9. Como implementar timeout.
10. Como implementar cancelamento.
11. Como tratar erros.
12. Como controlar recursos.
13. Como integrar workers, quando necessário.
14. Como disponibilizar o provider na API.
15. Como disponibilizar configurações no frontend.
16. Como criar testes unitários.
17. Como criar testes de integração.
18. Como validar compatibilidade ARM64.
19. Como documentar dependências e licenças.

Utilize exemplos baseados nos adapters efetivamente implementados.

Não introduza frameworks adicionais apenas para permitir extensibilidade.

Não crie um sistema de carregamento dinâmico de plugins executáveis, pois essa funcionalidade não faz parte do escopo aprovado.

## 19.6. Guia de importação de modelos personalizados

Documente como importar modelos gratuitos, comerciais ou treinados externamente.

Inclua procedimentos para:

- Modelos VAD;
- Modelos KWS;
- Modelos Whisper;
- Modelos Piper;
- Modelos VITS compatíveis;
- Modelos Kokoro ONNX;
- Modelos sherpa-onnx;
- Outras arquiteturas efetivamente suportadas.

Explique:

- Como identificar a arquitetura do modelo;
- Como selecionar o provider correto;
- Quais arquivos são necessários;
- Como verificar a licença;
- Como verificar a integridade;
- Como importar arquivos;
- Como validar compatibilidade;
- Como testar o modelo;
- Como ativar o modelo;
- Como retornar ao modelo anterior;
- Como remover modelos não utilizados.

Deixe explícito que o formato ONNX não garante compatibilidade universal entre engines.

Diferencie:

- Importação de uma nova voz para uma arquitetura suportada;
- Importação de um novo modelo para uma engine suportada;
- Implementação de suporte a uma arquitetura ainda não suportada.

O usuário deverá conseguir realizar as duas primeiras operações sem modificar o código-fonte, desde que os arquivos sejam compatíveis.

## 19.7. Guia de treinamento da wake word Pentelho

Documente o procedimento utilizado para criar ou treinar o modelo personalizado.

Inclua:

- Provider utilizado;
- Ferramentas necessárias;
- Ambiente de treinamento;
- Dependências;
- Formato das gravações;
- Preparação do dataset;
- Exemplos positivos;
- Exemplos negativos;
- Separação dos conjuntos de treinamento, validação e teste;
- Treinamento;
- Exportação;
- Conversão;
- Validação;
- Calibração de thresholds;
- Importação no Pentelho Soundbar;
- Ativação;
- Benchmark.

Explique como adicionar novas gravações para melhorar o reconhecimento.

Documente como identificar e corrigir:

- Falsos positivos;
- Falsos negativos;
- Sensibilidade excessiva;
- Sensibilidade insuficiente;
- Problemas com sotaques;
- Problemas com ruído;
- Problemas com compressão Opus.

Separe completamente o ambiente de treinamento do ambiente de produção.

Caso Python seja necessário para treinamento, documente sua instalação em um ambiente isolado.

Não instale dependências de treinamento no Raspberry Pi de produção sem necessidade.

## 19.8. Guia de configuração

Documente todas as configurações disponibilizadas pela Voice Engine.

Para cada configuração, informe:

- Nome;
- Responsabilidade;
- Tipo;
- Valor padrão;
- Valores permitidos;
- Provider aplicável;
- Impacto no desempenho;
- Impacto na precisão;
- Necessidade de reinicialização;
- Possibilidade de alteração em runtime.

Explique especialmente:

- Threshold de VAD;
- Threshold de KWS;
- Sensibilidade;
- Pre-roll;
- Post-roll;
- Duração mínima de fala;
- Duração máxima de fala;
- Timeout de sessão;
- Cooldown;
- Threads;
- Limites de concorrência;
- Seleção de modelo;
- Seleção de voz;
- Fallback;
- Cache TTS.

Não recomende valores universais para providers que utilizam escalas diferentes.

Documente configurações recomendadas para o Raspberry Pi 5 com base nos benchmarks realizados.

## 19.9. Guia de troubleshooting

Crie um guia de diagnóstico para problemas relacionados à Voice Engine.

Inclua os seguintes cenários:

### Wake word

- O bot é ativado sem ouvir Pentelho.
- O bot não reconhece Pentelho.
- O bot reconhece palavras semelhantes.
- O bot é ativado durante reprodução de música.
- O bot é ativado pelo próprio TTS.
- O bot reconhece a wake word, mas não abre uma sessão.

### STT

- O bot não reconhece comandos.
- O Whisper retorna uma transcrição incorreta.
- O Whisper retorna texto durante silêncio.
- O modelo não inicializa.
- A transcrição excede o timeout.
- A inferência utiliza CPU excessivamente.

### TTS

- O bot não reproduz áudio.
- A voz instalada não funciona.
- A voz está diferente da configuração anterior.
- A síntese apresenta latência elevada.
- O provider comercial está indisponível.
- O fallback não funciona.
- O modelo importado é incompatível.

### Workers

- O worker encerra inesperadamente.
- O worker entra em crash loop.
- O worker apresenta SIGILL.
- O worker apresenta SIGSEGV.
- O worker excede os limites de memória.
- O worker deixa de responder.
- O backend reinicia durante reconhecimento de voz.

### Model Manager

- Download interrompido.
- Checksum inválido.
- Arquivo obrigatório ausente.
- Modelo incompatível.
- Espaço insuficiente.
- Falha durante troca de modelo.
- Modelo indisponível após reinicialização.

Para cada cenário, documente:

- Sintomas;
- Possíveis causas;
- Logs relevantes;
- Comandos de diagnóstico;
- Procedimento de investigação;
- Procedimento de recuperação;
- Critérios para confirmar a resolução.

Priorize procedimentos não destrutivos.

Não recomende excluir banco de dados, volumes ou modelos como primeira tentativa de resolução.

## 19.10. Documentação operacional

Documente os procedimentos de:

- Inicialização local;
- Inicialização em Docker;
- Configuração inicial;
- Instalação de modelos;
- Atualização de modelos;
- Configuração de providers;
- Configuração de credenciais comerciais;
- Diagnóstico;
- Backup;
- Migração;
- Rollback;
- Recuperação de workers;
- Execução de benchmarks;
- Execução de testes;
- Validação no Raspberry Pi.

Preserve o fluxo de desenvolvimento existente com:

- Mise;
- Makefile;
- Turborepo;
- Rust;
- React;
- Docker.

Não introduza procedimentos redundantes ou ferramentas adicionais sem necessidade.

## 19.11. Relatório de benchmarks

Produza um relatório consolidado comparando a implementação anterior com a nova implementação.

Utilize uma estrutura semelhante a:

| Métrica                      | Antes | Depois | Diferença | Ambiente |
| ---------------------------- | ----- | ------ | --------- | -------- |
| CPU em repouso               |       |        |           |          |
| CPU durante KWS              |       |        |           |          |
| CPU durante STT              |       |        |           |          |
| CPU durante TTS              |       |        |           |          |
| RAM em repouso               |       |        |           |          |
| Pico de RAM                  |       |        |           |          |
| Falsas ativações por hora    |       |        |           |          |
| Taxa de falsos negativos     |       |        |           |          |
| Latência KWS                 |       |        |           |          |
| Latência STT                 |       |        |           |          |
| Latência TTS                 |       |        |           |          |
| Latência total               |       |        |           |          |
| Tamanho do executável        |       |        |           |          |
| Tamanho da imagem Docker     |       |        |           |          |
| Espaço ocupado pelos modelos |       |        |           |          |
| Reinicializações do backend  |       |        |           |          |

Produza tabelas individuais para os providers VAD, KWS, STT e TTS.

Não preencha valores com estimativas apresentadas como resultados reais.

Utilize `Not Measured` quando uma métrica não tiver sido medida.

Utilize `Blocked` quando houver impedimento técnico.

Identifique claramente resultados obtidos em:

- macOS;
- Docker Linux ARM64;
- GitHub Actions ARM64;
- Raspberry Pi 5 real.

Apresente recomendações fundamentadas para os providers padrão.

## 19.12. Relatório de qualidade arquitetural

Compare a arquitetura anterior e posterior à refatoração.

Avalie:

- Complexidade ciclomática;
- Complexidade cognitiva;
- Acoplamento entre módulos;
- Coesão;
- Dependências circulares;
- Duplicação de código;
- Violações de boundaries;
- Dependências concretas no domínio;
- Responsabilidades concentradas;
- Facilidade de substituição de providers;
- Facilidade de implementação de novos adapters;
- Facilidade de testes;
- Isolamento de falhas.

Utilize ferramentas de análise estática compatíveis com o projeto.

Não invente métricas de complexidade ou cobertura.

Quando não for possível obter uma métrica automatizada, apresente uma avaliação qualitativa explicitamente identificada como tal.

Não utilize quantidade de arquivos ou linhas de código como único indicador de qualidade arquitetural.

## 19.13. Validação consolidada do backend

Execute todas as validações oficiais do projeto.

Consulte os comandos definidos no `AGENTS.MD`, Makefile, manifests e workflows existentes.

Como referência, considere:

```bash
cargo fmt --all -- --check

cargo clippy \
  --locked \
  --workspace \
  --all-targets \
  --all-features \
  -- -D warnings

cargo check \
  --locked \
  --workspace \
  --all-targets \
  --all-features

cargo test \
  --locked \
  --workspace \
  --all-features \
  --no-fail-fast

cargo build \
  --locked \
  --release
```

Adapte os comandos à estrutura efetiva do workspace.

Execute também:

- Testes arquiteturais;
- Testes de boundaries;
- Testes de integração;
- Testes de regressão;
- Testes de migração;
- Testes de workers;
- Testes de providers;
- Testes de concorrência;
- Testes de cancelamento;
- Testes de recuperação;
- Testes de execução sem TeamSpeak;
- Testes de execução da Voice Engine sem Python.

Respeite a política existente de auditoria de segurança quando houver alterações no grafo de dependências.

Não desabilite lints.

Não reduza a cobertura de testes.

Não utilize `allow` indiscriminadamente para esconder warnings.

Não aumente timeouts apenas para mascarar problemas de concorrência ou desempenho.

## 19.14. Validação consolidada do frontend

Execute os comandos oficiais de:

- Lint;
- Formatting;
- Typecheck;
- Testes unitários;
- Testes de integração;
- Build de produção.

Valide:

- Configurações existentes;
- Seleção de providers;
- Seleção de modelos;
- Importação de modelos;
- Download;
- Cancelamento;
- Preview TTS;
- Teste STT;
- Teste KWS;
- Estados de sessão;
- Health status;
- Formulários TanStack Form;
- Eventos WebSocket;
- Tratamento de erros;
- Persistência de configurações;
- Ausência de flicker;
- Ausência de requisições duplicadas desnecessárias.

Não substitua TanStack Form por React Hook Form.

Não altere funcionalidades do frontend que não estejam relacionadas ao escopo aprovado.

## 19.15. Validação consolidada do Docker

Realize build das imagens necessárias.

Valide:

- Inicialização do backend;
- Inicialização do frontend;
- Comunicação entre serviços;
- Healthchecks;
- Volumes;
- Persistência;
- Bibliotecas nativas;
- Workers;
- Providers;
- Modelos;
- Compatibilidade Linux ARM64;
- Funcionamento do yt-dlp;
- Funcionamento do Streamforge-rs;
- Funcionamento das funcionalidades multimídia existentes.

Teste reinicialização dos containers em ambiente controlado.

Verifique que configurações e modelos permanecem disponíveis após reinicialização.

Não utilize os volumes de produção para testes destrutivos.

Não execute Docker prune, remoção de volumes ou limpeza de dados de produção.

## 19.16. Validação no Raspberry Pi 5

Prepare um procedimento reproduzível para validação no Raspberry Pi 5.

Inclua:

1. Verificação da arquitetura.
2. Verificação das extensões de CPU.
3. Verificação das bibliotecas nativas.
4. Verificação dos modelos.
5. Inicialização do backend.
6. Validação dos healthchecks.
7. Teste da wake word Pentelho.
8. Teste de conversas sem wake word.
9. Teste de comandos.
10. Teste de TTS.
11. Teste de concorrência.
12. Teste de reprodução simultânea de música.
13. Teste de reprodução simultânea de vídeo.
14. Teste de falhas de workers.
15. Monitoramento de CPU.
16. Monitoramento de RAM.
17. Monitoramento de temperatura.
18. Monitoramento de reinicializações.
19. Teste de execução prolongada.
20. Coleta de logs.

Não execute deploy no Raspberry Pi sem autorização.

Caso não exista acesso autorizado ao dispositivo, entregue os scripts e instruções necessários para que eu execute os testes manualmente.

Mantenha a validação em hardware real como pendente até que os resultados sejam obtidos.

Não considere o projeto completamente validado para produção apenas porque o build ARM64 foi concluído.

## 19.17. Atualização do AGENTS.MD

Atualize o `AGENTS.MD` respeitando todas as regras existentes.

Adicione instruções relacionadas a:

- Arquitetura da Voice Engine;
- Boundaries;
- Contratos de providers;
- Gerenciamento de modelos;
- Isolamento de workers;
- Compatibilidade ARM64;
- Uso de Python;
- Segurança de modelos;
- Privacidade;
- Testes de regressão;
- Benchmark de novos providers;
- Política de dependências;
- Preservação do TTS;
- Preservação da execução determinística de comandos.

Estabeleça que novas engines não deverão introduzir dependências concretas no domínio.

Estabeleça que novos providers deverão possuir testes e documentação de capacidades.

Estabeleça que alterações no KWS deverão ser avaliadas quanto a falsos positivos e falsos negativos.

Estabeleça que mudanças em bibliotecas nativas deverão considerar a compatibilidade com Cortex-A76.

Não remova regras anteriores sem justificativa.

## 19.18. Atualização do ai-memory

Registre no ai-memory:

- Arquitetura anterior;
- Arquitetura final;
- Decisões técnicas;
- Providers implementados;
- Providers avaliados;
- Providers rejeitados;
- Motivos das decisões;
- Dependências removidas;
- Dependências adicionadas;
- Problemas encontrados;
- Soluções implementadas;
- Resultados dos benchmarks;
- Limitações;
- Bloqueios;
- Pendências;
- Procedimentos de diagnóstico;
- Configurações recomendadas;
- Estratégias de recuperação;
- Requisitos para futuras implementações.

Atualize o ai-memory durante todas as etapas, não apenas no encerramento.

Garanta que outro agente consiga assumir o projeto sem precisar repetir toda a investigação.

Não registre credenciais, tokens ou informações sensíveis.

## 19.19. Limpeza final

Após validar as substituições, identifique código legado que deixou de ser utilizado.

Remova, quando comprovadamente seguro:

- Implementações substituídas;
- Adapters obsoletos;
- Imports não utilizados;
- Dependências não utilizadas;
- Scripts Python de voz obsoletos;
- Virtualenvs de voz desnecessários;
- Configurações duplicadas;
- Flags temporárias de migração;
- Código morto;
- Comentários desatualizados;
- Documentação incompatível com a implementação final.

Não remova mecanismos de rollback necessários.

Não remova providers legados enquanto forem necessários para preservar funcionalidades.

Não apague modelos, bancos de dados ou volumes do usuário.

Não realize refatorações adicionais fora do escopo aprovado apenas porque encontrou oportunidades de melhoria.

Registre essas oportunidades separadamente como sugestões futuras.

## 19.20. Controle de versão

Respeite a política Git existente.

Utilize:

- Conventional Commits 1.0.0;
- Mensagens em inglês;
- Commits assinados;
- Commits pequenos e coerentes;
- Mensagens no imperativo;
- Mensagens sem pontuação final.

Exemplos:

```text
refactor(voice): introduce provider contracts

refactor(voice): decouple audio input from teamspeak

feat(vad): add silero provider

fix(kws): reject detections with unknown confidence

feat(kws): integrate rustpotter wake word detection

feat(kws): add native openwakeword runtime

feat(kws): integrate sherpa onnx keyword spotting

refactor(voice): introduce explicit session state machine

refactor(stt): isolate whisper inference workers

feat(tts): introduce extensible synthesis providers

refactor(tts): migrate piper to native runtime

feat(tts): add sherpa onnx synthesis provider

feat(tts): integrate commercial speech providers

feat(models): add unified voice model management

fix(voice): prevent duplicate command execution

feat(voice): expose provider health status

refactor(web): reorganize voice configuration

test(voice): add wake word regression coverage

docs(voice): document provider integration

build(docker): update native voice runtime dependencies
```

Os exemplos são referências.

Crie mensagens que representem as alterações efetivamente realizadas.

Não crie commits vazios.

Não misture alterações não relacionadas.

Não inclua arquivos de outros agentes sem autorização.

Não reescreva o histórico da main.

Não execute:

- Push;
- Force push;
- Merge;
- Publicação de release;
- Publicação no crates.io;
- Deploy;
- Alterações na infraestrutura de produção.

---

# ETAPA 20 — Auditoria final dos 201 requisitos

## 20.1. Rastreabilidade

Retorne ao documento:

`docs/refactoring/VOICE_ENGINE_REFACTORING.md`

Revise individualmente todos os 201 requisitos aprovados.

Para cada requisito, registre:

- Identificador;
- Descrição;
- Etapa;
- Status;
- Arquivos relacionados;
- Commits relacionados;
- Testes relacionados;
- Evidências;
- Limitações;
- Pendências.

Não marque requisitos como concluídos apenas porque fazem parte de uma etapa concluída.

Cada requisito deverá possuir evidência individual de implementação, avaliação ou validação.

## 20.2. Consolidação de status

Apresente uma tabela final:

| Status               | Quantidade |
| -------------------- | ---------: |
| Pending              |            |
| In Progress          |            |
| Implemented          |            |
| Validated            |            |
| Blocked              |            |
| Evaluation Completed |            |
| Total                |        201 |

Os estados deverão ser mutuamente exclusivos para fins de contagem.

A soma deverá corresponder aos 201 requisitos originais.

Não contabilize subtarefas técnicas como requisitos adicionais aprovados.

Não altere a descrição dos requisitos para facilitar sua conclusão.

## 20.3. Matriz de funcionalidades

Apresente uma matriz final comparando o comportamento anterior e posterior.

Inclua:

| Funcionalidade                   | Antes | Depois | Status | Evidência |
| -------------------------------- | ----- | ------ | ------ | --------- |
| VAD Earshot                      |       |        |        |           |
| VAD Silero                       |       |        |        |           |
| Wake word Vosk                   |       |        |        |           |
| Wake word Rustpotter             |       |        |        |           |
| Wake word openWakeWord           |       |        |        |           |
| Wake word sherpa-onnx            |       |        |        |           |
| Modelo personalizado Pentelho    |       |        |        |           |
| Máquina de estados               |       |        |        |           |
| STT Whisper                      |       |        |        |           |
| STT alternativo                  |       |        |        |           |
| TTS Piper                        |       |        |        |           |
| TTS Piper nativo                 |       |        |        |           |
| TTS eSpeak NG                    |       |        |        |           |
| TTS sherpa-onnx                  |       |        |        |           |
| TTS VITS                         |       |        |        |           |
| TTS Kokoro                       |       |        |        |           |
| TTS ElevenLabs                   |       |        |        |           |
| TTS Azure Speech                 |       |        |        |           |
| TTS Amazon Polly                 |       |        |        |           |
| Model Manager                    |       |        |        |           |
| Importação de modelos comerciais |       |        |        |           |
| Isolamento de workers            |       |        |        |           |
| Recuperação de falhas            |       |        |        |           |
| Independência do TeamSpeak       |       |        |        |           |
| Captura pelo navegador           |       |        |        |           |
| REST                             |       |        |        |           |
| WebSocket                        |       |        |        |           |
| Runtime de voz sem Python        |       |        |        |           |
| Compatibilidade Raspberry Pi     |       |        |        |           |

Adicione outras funcionalidades necessárias para representar os requisitos aprovados.

## 20.4. Tecnologias avaliadas

Apresente separadamente os resultados das avaliações de:

- Porcupine;
- sherpa-onnx STT;
- Vosk nativo;
- Matcha TTS;
- Supertonic TTS;
- Coqui XTTS v2.

Para cada tecnologia, informe:

- Viabilidade;
- Compatibilidade;
- Licença;
- Dependências;
- Necessidade de Python;
- Qualidade;
- Desempenho;
- Limitações;
- Recomendação;
- Motivo da decisão.

Uma avaliação concluída não significa que a tecnologia foi implementada.

Não apresente providers avaliados como disponíveis no frontend.

## 20.5. Comparação final da stack

Apresente a stack anterior e a stack final.

Utilize uma tabela semelhante a:

| Responsabilidade   | Antes | Depois | Motivo |
| ------------------ | ----- | ------ | ------ |
| Audio Input        |       |        |        |
| Audio Processing   |       |        |        |
| VAD                |       |        |        |
| KWS                |       |        |        |
| STT                |       |        |        |
| TTS                |       |        |        |
| Model Manager      |       |        |        |
| Session Management |       |        |        |
| Worker Supervision |       |        |        |
| Native Runtime     |       |        |        |
| Persistence        |       |        |        |
| Observability      |       |        |        |
| Trigger Engine     |       |        |        |
| Action Dispatcher  |       |        |        |
| Python             |       |        |        |

Preencha a tabela com as tecnologias efetivamente utilizadas.

Não utilize tecnologias propostas como se já estivessem implementadas.

## 20.6. Configuração recomendada

Apresente uma configuração recomendada para o Raspberry Pi 5 com 16 GB de RAM.

Informe:

- Provider VAD recomendado;
- Modelo VAD;
- Provider KWS recomendado;
- Modelo KWS;
- Threshold KWS;
- Política de ativação;
- Provider STT recomendado;
- Modelo STT;
- Quantização;
- Quantidade de threads;
- Provider TTS recomendado;
- Modelo TTS;
- Voz;
- Fallback;
- Limite de sessões simultâneas;
- Limite de inferências simultâneas;
- Timeout;
- Cooldown;
- Consumo estimado ou medido de CPU;
- Consumo estimado ou medido de RAM;
- Espaço necessário em disco.

Fundamente as recomendações nos resultados dos benchmarks.

Não altere automaticamente configurações de produção.

Caso os benchmarks no Raspberry Pi ainda estejam pendentes, identifique a configuração como provisória.

## 20.7. Relatório de bloqueios

Documente todos os requisitos que não puderam ser concluídos.

Para cada bloqueio, informe:

- Requisito;
- Motivo;
- Evidência;
- Impacto;
- Alternativas investigadas;
- Dependências externas;
- Ação necessária;
- Necessidade de intervenção do usuário.

Exemplos de bloqueios legítimos:

- Ausência de modelo adequado em português brasileiro;
- Necessidade de gravações adicionais da wake word Pentelho;
- Necessidade de credenciais comerciais;
- Necessidade de licença;
- Incompatibilidade de biblioteca nativa;
- Ausência de acesso ao Raspberry Pi;
- Limitações de hardware;
- Incompatibilidade com modelos Piper existentes.

Não esconda bloqueios.

Não simule funcionalidades para marcar requisitos como concluídos.

## 20.8. Relatório de alterações

Apresente um resumo contendo:

- Branch utilizada;
- Commit base;
- Commits criados;
- Arquivos adicionados;
- Arquivos modificados;
- Arquivos removidos;
- Dependências adicionadas;
- Dependências removidas;
- Migrações adicionadas;
- Endpoints adicionados ou modificados;
- Componentes frontend adicionados ou modificados;
- Testes adicionados;
- Documentação adicionada;
- Alterações no Docker;
- Alterações no CI;
- Alterações no AGENTS.MD;
- Registros realizados no ai-memory.

Inclua o resultado de `git status` ao final.

Identifique alterações locais que não pertencem à refatoração.

## 20.9. Relatório de validação

Apresente uma tabela com o resultado de todas as verificações.

| Validação                       | Resultado | Observações |
| ------------------------------- | --------- | ----------- |
| Rust formatting                 |           |             |
| Rust Clippy                     |           |             |
| Rust check                      |           |             |
| Rust unit tests                 |           |             |
| Rust integration tests          |           |             |
| Rust regression tests           |           |             |
| Architecture tests              |           |             |
| Streamforge boundaries          |           |             |
| Security audit                  |           |             |
| Release build                   |           |             |
| Frontend lint                   |           |             |
| Frontend typecheck              |           |             |
| Frontend tests                  |           |             |
| Frontend build                  |           |             |
| Docker build                    |           |             |
| Linux ARM64 validation          |           |             |
| Raspberry Pi validation         |           |             |
| Database migration              |           |             |
| TTS regression                  |           |             |
| KWS benchmarks                  |           |             |
| Worker recovery                 |           |             |
| Voice runtime without Python    |           |             |
| TeamSpeak-independent operation |           |             |

Utilize estados explícitos:

- Passed;
- Failed;
- Blocked;
- Not Executed;
- Not Applicable.

Não apresente verificações não executadas como aprovadas.

---

# 21. Critérios globais de aceitação

A refatoração somente poderá ser considerada completamente concluída quando os requisitos aplicáveis abaixo estiverem comprovados.

## 21.1. Arquitetura

- [ ] VAD, KWS, STT e TTS possuem contratos independentes.
- [ ] Providers concretos não estão acoplados ao domínio.
- [ ] O orquestrador não depende diretamente de engines específicas.
- [ ] O TeamSpeak funciona como adapter de entrada e saída.
- [ ] Não existem novas dependências circulares.
- [ ] O Trigger Engine e Action Dispatcher foram preservados.
- [ ] Streamforge-rs continua responsável pelo processamento multimídia genérico.
- [ ] Novos providers podem ser implementados sem modificar regras de negócio.

## 21.2. Wake word

- [ ] A wake word possui detector especializado.
- [ ] A palavra Pentelho possui modelo ou configuração validada.
- [ ] O bot não executa STT continuamente enquanto está em Idle.
- [ ] Uma ativação válida é obrigatória antes da captura de comandos.
- [ ] Scores desconhecidos não são tratados como confiança máxima.
- [ ] Conversas comuns são utilizadas nos testes negativos.
- [ ] Palavras foneticamente semelhantes são utilizadas nos testes negativos.
- [ ] O áudio do próprio bot não inicia novas sessões indevidas.
- [ ] Falsos positivos e falsos negativos foram medidos.
- [ ] A escolha do provider padrão é fundamentada em evidências.

## 21.3. Sessões

- [ ] Existe máquina de estados explícita.
- [ ] A resposta de ativação precede a abertura da janela de comando no modo isolado.
- [ ] Sessões são vinculadas ao usuário e à origem.
- [ ] Áudio antigo não é reutilizado indevidamente.
- [ ] Cada ativação permite somente um comando.
- [ ] Erros encerram sessões corretamente.
- [ ] Timeouts encerram sessões corretamente.
- [ ] Cancelamentos encerram sessões corretamente.
- [ ] Desconexões encerram sessões corretamente.
- [ ] Comandos não são executados em duplicidade.

## 21.4. STT

- [ ] Whisper permanece funcional.
- [ ] Whisper é independente do KWS.
- [ ] Modelos multilíngues permanecem suportados.
- [ ] Modelos quantizados permanecem suportados.
- [ ] Modelos são gerenciados centralmente.
- [ ] Inferência possui limites de recursos.
- [ ] Timeout e cancelamento são tratados.
- [ ] Falhas nativas são isoladas do processo principal.
- [ ] Transcrições de teste não executam ações automaticamente.

## 21.5. TTS

- [ ] O comportamento atual do Piper foi preservado.
- [ ] A voz atual permanece utilizável.
- [ ] Velocidade, volume e idioma foram preservados.
- [ ] Templates existentes foram preservados.
- [ ] Confirmações faladas antes das ações foram preservadas.
- [ ] Síntese está desacoplada da reprodução.
- [ ] Múltiplas vozes podem ser instaladas.
- [ ] Modelos personalizados compatíveis podem ser importados.
- [ ] Modelos comerciais compatíveis podem ser importados.
- [ ] Novos providers podem ser adicionados.
- [ ] Providers comerciais estão desativados por padrão.
- [ ] Fallback é configurável e observável.
- [ ] Cache possui limites explícitos.
- [ ] Preview não altera a configuração ativa.

## 21.6. Model Manager

- [ ] Existe catálogo centralizado.
- [ ] Modelos possuem metadados versionados.
- [ ] Downloads possuem progresso e cancelamento.
- [ ] Arquivos são validados.
- [ ] Modelos incompatíveis não são ativados.
- [ ] Trocas de modelo possuem rollback.
- [ ] Modelos ativos não podem ser removidos indevidamente.
- [ ] Modelos existentes foram preservados.
- [ ] Modelos permanecem disponíveis após reinicialização.

## 21.7. Python

- [ ] Não existem subprocessos Python por segmento de áudio.
- [ ] A wake word possui runtime nativo validado.
- [ ] Whisper permanece nativo.
- [ ] Piper possui runtime nativo validado.
- [ ] O gerenciamento de modelos é realizado em Rust.
- [ ] Ferramentas de treinamento estão separadas do runtime.
- [ ] Virtualenvs de voz obsoletos foram removidos quando seguro.
- [ ] yt-dlp permanece funcional.
- [ ] Dependências Python remanescentes estão documentadas.

## 21.8. Estabilidade

- [ ] Falhas de KWS não derrubam o backend.
- [ ] Falhas de STT não derrubam o backend.
- [ ] Falhas de TTS não derrubam o backend.
- [ ] Falhas nativas de workers são tratadas.
- [ ] Existe recuperação controlada.
- [ ] Existem limites de tentativas.
- [ ] Existem limites de concorrência.
- [ ] Existem limites de memória e filas.
- [ ] REST permanece operacional durante falhas de voz.
- [ ] WebSocket permanece operacional durante falhas de voz.
- [ ] TeamSpeak permanece operacional durante falhas de voz.
- [ ] Funcionalidades multimídia permanecem operacionais.

## 21.9. Frontend e interfaces

- [ ] VAD, KWS, STT e TTS possuem configurações independentes.
- [ ] Providers e modelos podem ser selecionados.
- [ ] Capacidades são consultadas dinamicamente.
- [ ] Modelos podem ser gerenciados pelo frontend.
- [ ] TTS pode ser testado independentemente.
- [ ] STT pode ser testado independentemente.
- [ ] KWS pode ser testado independentemente.
- [ ] Sessões possuem estado observável.
- [ ] Providers possuem health status.
- [ ] Formulários utilizam TanStack Form.
- [ ] REST está documentado.
- [ ] WebSocket está documentado.
- [ ] O navegador pode capturar áudio.
- [ ] O navegador pode reproduzir TTS.
- [ ] A Voice Engine funciona sem conexão TeamSpeak.

## 21.10. Persistência e segurança

- [ ] O banco de dados existente foi preservado.
- [ ] Migrações foram testadas.
- [ ] Rollback está documentado.
- [ ] Configurações existentes foram preservadas.
- [ ] Histórico existente foi preservado.
- [ ] Comandos existentes foram preservados.
- [ ] Volumes existentes foram preservados.
- [ ] Uploads são validados.
- [ ] Credenciais são protegidas.
- [ ] Áudio bruto não é registrado por padrão.
- [ ] Conversas não são registradas por padrão.
- [ ] Serviços externos exigem configuração explícita.

## 21.11. Qualidade e entrega

- [ ] Lint aprovado.
- [ ] Formatting aprovado.
- [ ] Typecheck aprovado.
- [ ] Testes unitários aprovados.
- [ ] Testes de integração aprovados.
- [ ] Testes de regressão aprovados.
- [ ] Testes arquiteturais aprovados.
- [ ] Build de produção aprovado.
- [ ] Build Docker aprovado.
- [ ] Compatibilidade Linux ARM64 validada.
- [ ] Compatibilidade Raspberry Pi 5 validada.
- [ ] Benchmarks documentados.
- [ ] Documentação atualizada.
- [ ] AGENTS.MD atualizado.
- [ ] ai-memory atualizado.
- [ ] Commits assinados.
- [ ] Os 201 requisitos foram revisados individualmente.
- [ ] Nenhuma alteração não autorizada foi publicada.

Essa checklist global complementa os 201 requisitos originais e não representa ampliação do escopo.

Itens bloqueados deverão permanecer desmarcados e possuir justificativa.

---

# 22. Restrições inegociáveis

Durante toda a execução:

1. Não introduza LLM para reconhecimento de intenções ou execução de comandos.
2. Não transforme o projeto em microsserviços.
3. Não comprometa o TTS atualmente funcional.
4. Não substitua a voz atual sem autorização.
5. Não remova modelos existentes.
6. Não apague o banco de dados.
7. Não apague volumes.
8. Não altere configurações de produção.
9. Não altere firewall ou ZeroTier.
10. Não comprometa a reprodução de músicas.
11. Não comprometa a reprodução de vídeos.
12. Não comprometa o gerenciamento de torrents.
13. Não comprometa o soundboard.
14. Não remova funcionalidades existentes silenciosamente.
15. Não introduza Python como dependência obrigatória de novos providers de voz.
16. Não remova Python necessário ao yt-dlp.
17. Não utilize React Hook Form.
18. Não introduza dependências desnecessárias.
19. Não duplique funcionalidades existentes no Streamforge-rs.
20. Não mova regras de negócio para o Streamforge-rs.
21. Não altere o Streamforge-rs sem autorização específica.
22. Não reduza cobertura de testes.
23. Não desabilite lints para aprovar código.
24. Não esconda warnings.
25. Não invente resultados de benchmarks.
26. Não simule providers funcionais.
27. Não atribua confiança artificial de 100%.
28. Não envie áudio ou texto para serviços externos sem configuração explícita.
29. Não adquira serviços, créditos ou licenças.
30. Não exponha credenciais.
31. Não registre conversas ou áudio bruto por padrão.
32. Não realize alterações destrutivas.
33. Não sobrescreva alterações de outros agentes.
34. Não reescreva o histórico da main.
35. Não execute push.
36. Não execute merge.
37. Não execute deploy.
38. Não publique releases.
39. Não publique crates.
40. Não amplie o escopo sem autorização.

---

# 23. Entregáveis finais

Ao finalizar, entregue:

1. Código-fonte refatorado.
2. Branch dedicada.
3. Commits locais assinados.
4. Checklist dos 201 requisitos.
5. Documentação arquitetural.
6. Diagramas de fluxo.
7. Documentação dos contratos.
8. Inventário de dependências.
9. Matriz de providers.
10. Guia de implementação de novos providers.
11. Guia de importação de modelos.
12. Guia de treinamento da wake word Pentelho.
13. Guia de configuração.
14. Guia de troubleshooting.
15. Documentação REST e WebSocket.
16. Migrações de banco de dados.
17. Procedimentos de backup e rollback.
18. Testes unitários.
19. Testes de integração.
20. Testes de regressão.
21. Testes arquiteturais.
22. Scripts de benchmark.
23. Scripts de validação Raspberry Pi.
24. Relatório de benchmarks.
25. Relatório de qualidade arquitetural.
26. Comparação da stack anterior e posterior.
27. Comparação de consumo de CPU e RAM.
28. Comparação de tamanho do executável e imagem Docker.
29. Configuração recomendada para Raspberry Pi.
30. Relatório de bloqueios.
31. Relatório de validação.
32. Relatório de alterações.
33. AGENTS.MD atualizado.
34. ai-memory atualizado.
35. Instruções para validação manual e futuro deploy autorizado.

Caso algum entregável dependa de acesso, credenciais, hardware ou dados indisponíveis, entregue a parte possível e documente explicitamente o bloqueio.

---

# 24. Instrução final de execução

Inicie pela Etapa 0.

Antes de modificar a arquitetura, compreenda completamente a implementação existente e registre a baseline.

Utilize o documento de acompanhamento como fonte de verdade para o progresso da refatoração.

Execute as etapas respeitando suas dependências técnicas.

As atividades de persistência, observabilidade, segurança e testes deverão acompanhar a implementação desde o início, mesmo que possuam etapas específicas de consolidação.

Priorize inicialmente:

1. Preservação do TTS.
2. Estabilidade do backend.
3. Isolamento de falhas nativas.
4. Correção das ativações involuntárias.
5. Máquina de estados.
6. Separação de responsabilidades.
7. Extensibilidade dos providers.
8. Remoção de Python do runtime de voz.
9. Gerenciamento de modelos.
10. Novas interfaces.
11. Validação no Raspberry Pi.

Não substitua uma implementação funcional antes de validar sua substituta.

Não remova mecanismos de compatibilidade prematuramente.

Não introduza funcionalidades que não façam parte dos 201 requisitos aprovados.

Caso encontre uma oportunidade de melhoria fora do escopo, registre-a separadamente, sem implementá-la.

Caso encontre um bloqueio que não impeça outras atividades independentes, registre o bloqueio e continue as atividades que possam ser realizadas com segurança.

Caso encontre um bloqueio que comprometa a integridade dos dados, a estabilidade do backend ou a preservação das funcionalidades existentes, interrompa a etapa afetada e solicite orientação.

Não encerre a refatoração apenas porque o código compila.

O objetivo final é entregar uma Voice Engine modular, extensível, estável, observável, testável e adequada ao Raspberry Pi 5, preservando integralmente as funcionalidades existentes.

A experiência padrão esperada deverá ser:

```text
Usuário: Pentelho

Bot: Como posso ajudar?

Usuário: Toca uma música do Queen no YouTube Music

Bot: Tocando no YouTube Music a música Queen

[Action Dispatcher executa a ação]

[Voice Session é encerrada]

[Bot retorna ao estado Idle]
```

A implementação deverá garantir que uma conversa comum não autorize a execução de comandos sem uma ativação válida.

A seleção de novos modelos de voz, engines de TTS, providers de reconhecimento e detectores de wake word deverá ocorrer através dos contratos e configurações da nova arquitetura, sem exigir uma nova refatoração estrutural.

Ao concluir, apresente o relatório final e aguarde minha autorização antes de executar qualquer push, merge ou deploy.
