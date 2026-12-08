-- Configurable TTS response spoken when wake word is active and a command is not recognized.
ALTER TABLE voice_settings
    ADD COLUMN unrecognized_response_tts TEXT NOT NULL DEFAULT 'não entendi';
