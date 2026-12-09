-- Update default pre-action spoken confirmation templates for the 11 seeded voice triggers.
-- Only updates rows whose response_tts still matches the original migration 012 default,
-- strictly preserving any user customizations, enabled flags, priorities, permissions, and cooldowns.

UPDATE voice_triggers
SET response_tts = 'Tocando no {provider} a música {query}.'
WHERE id = 'seed-voice-music-play'
  AND response_tts IN ('', 'Tocando {query}');

UPDATE voice_triggers
SET response_tts = 'Pausando a música.'
WHERE id = 'seed-voice-music-pause'
  AND response_tts IN ('', 'Música pausada');

UPDATE voice_triggers
SET response_tts = 'Retomando a reprodução.'
WHERE id = 'seed-voice-music-resume'
  AND response_tts IN ('', 'Retomando reprodução');

UPDATE voice_triggers
SET response_tts = 'Pulando para a próxima música.'
WHERE id = 'seed-voice-music-skip'
  AND response_tts IN ('', 'Pulando faixa');

UPDATE voice_triggers
SET response_tts = 'Parando a reprodução.'
WHERE id = 'seed-voice-playback-stop'
  AND response_tts IN ('', 'Reprodução parada');

UPDATE voice_triggers
SET response_tts = 'Ajustando o volume para {volume} por cento.'
WHERE id = 'seed-voice-playback-volume'
  AND response_tts IN ('', 'Volume ajustado para {volume} por cento');

UPDATE voice_triggers
SET response_tts = 'Reproduzindo o vídeo {query}.'
WHERE id = 'seed-voice-video-play'
  AND response_tts IN ('', 'Abrindo vídeo {query}');

UPDATE voice_triggers
SET response_tts = 'Parando a reprodução do vídeo.'
WHERE id = 'seed-voice-video-stop'
  AND response_tts IN ('', 'Vídeo parado');

UPDATE voice_triggers
SET response_tts = 'Claro, vou falar.'
WHERE id = 'seed-voice-tts-speak'
  AND response_tts = '';

UPDATE voice_triggers
SET response_tts = 'Reproduzindo o som {soundName}.'
WHERE id = 'seed-voice-sound-play'
  AND response_tts = '';

UPDATE voice_triggers
SET response_tts = 'Movendo para o canal {channelName}.'
WHERE id = 'seed-voice-bot-move'
  AND response_tts IN ('', 'Movendo de canal');
