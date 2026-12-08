-- Idempotent seed covering all 11 supported Voice Trigger actions.
-- Uses priority 50 so user-created triggers (default priority 100) always take precedence.
-- Server-specific triggers (sound.play, bot.move) start disabled until the user selects a sound/channel.

INSERT OR IGNORE INTO voice_triggers (
    id, name, description, phrases_json, match_type, action, parameters_json,
    priority, cooldown_seconds, min_confidence, require_wake_word, permissions_json,
    response_tts, enabled
) VALUES
(
    'seed-voice-music-play',
    'Tocar música',
    'Pesquisa e coloca uma música da biblioteca na fila.',
    '["toca a música {query}","tocar música {query}","pesquisa {query}"]',
    'pattern',
    'music.play',
    '{"query":"{query}"}',
    50, 3, 0.75, 1, '["todos"]',
    'Tocando {query}',
    1
),
(
    'seed-voice-music-pause',
    'Pausar música',
    'Pausa a reprodução de áudio atual no TeamSpeak.',
    '["pausa a música","pausar música","pausar"]',
    'contains',
    'music.pause',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Música pausada',
    1
),
(
    'seed-voice-music-resume',
    'Retomar música',
    'Retoma a reprodução de áudio pausada.',
    '["continua a música","retoma a música","retomar"]',
    'contains',
    'music.resume',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Retomando reprodução',
    1
),
(
    'seed-voice-music-skip',
    'Pular música',
    'Avança para o próximo item da fila de reprodução.',
    '["pula a música","próxima música","pular"]',
    'contains',
    'music.skip',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Pulando faixa',
    1
),
(
    'seed-voice-playback-stop',
    'Parar reprodução',
    'Interrompe imediatamente a reprodução atual de áudio.',
    '["para tudo","parar reprodução","cala a boca"]',
    'contains',
    'playback.stop',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Reprodução parada',
    1
),
(
    'seed-voice-playback-volume',
    'Ajustar volume',
    'Altera o volume do soundboard/player (0 a 100%).',
    '["volume {volume}","coloca o volume em {volume}","muda o volume para {volume}"]',
    'pattern',
    'playback.volume',
    '{"volume":50}',
    50, 2, 0.75, 1, '["todos"]',
    'Volume ajustado para {volume} por cento',
    1
),
(
    'seed-voice-video-play',
    'Tocar vídeo',
    'Localiza um vídeo cadastrado na biblioteca pelo nome.',
    '["abre o vídeo {query}","toca o vídeo {query}"]',
    'pattern',
    'video.play',
    '{"query":"{query}"}',
    50, 3, 0.75, 1, '["todos"]',
    'Abrindo vídeo {query}',
    1
),
(
    'seed-voice-video-stop',
    'Parar vídeo',
    'Interrompe a transmissão de vídeo atual.',
    '["para o vídeo","fecha o vídeo","parar vídeo"]',
    'contains',
    'video.stop',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Vídeo parado',
    1
),
(
    'seed-voice-tts-speak',
    'Falar texto (TTS)',
    'Lê em voz alta uma frase usando o TTS local offline.',
    '["fala {text}","diz {text}"]',
    'pattern',
    'tts.speak',
    '{"text":"{text}"}',
    50, 3, 0.75, 1, '["todos"]',
    '',
    1
),
(
    'seed-voice-sound-play',
    'Tocar som do Soundboard (exemplo)',
    'Exemplo para disparar um efeito do Soundboard. Selecione o som e habilite.',
    '["toca a buzina","toca o efeito"]',
    'exact',
    'sound.play',
    '{"soundId":1}',
    50, 5, 0.75, 1, '["todos"]',
    '',
    0
),
(
    'seed-voice-bot-move',
    'Mover bot para canal (exemplo)',
    'Exemplo para mover o bot para um canal do TeamSpeak. Escolha o canal e habilite.',
    '["vem para cá","mover bot"]',
    'contains',
    'bot.move',
    '{"channelId":"1"}',
    50, 5, 0.75, 1, '["admin"]',
    'Movendo de canal',
    0
);
