-- Separate Wake Word provider/model from Command STT (Vosk or Whisper) and persist Whisper thread budget.
-- Existing installations keep stt_provider = 'vosk' and never enable Whisper automatically.

ALTER TABLE voice_settings
    ADD COLUMN wake_word_provider TEXT NOT NULL DEFAULT 'vosk';

ALTER TABLE voice_settings
    ADD COLUMN wake_word_model TEXT NOT NULL DEFAULT 'vosk-model-small-pt-0.3';

ALTER TABLE voice_settings
    ADD COLUMN whisper_threads INTEGER NOT NULL DEFAULT 2;
