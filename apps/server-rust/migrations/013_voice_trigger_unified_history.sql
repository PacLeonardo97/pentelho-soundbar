-- Mirror privacy-safe voice_trigger_history metadata into the unified history_entries table
-- (created in 006_history.sql) so Voice Triggers appear in GET /api/history and the /history page.
-- Never stores raw audio or full conversations.

CREATE TRIGGER IF NOT EXISTS history_voice_insert
AFTER INSERT ON voice_trigger_history
BEGIN
    INSERT OR IGNORE INTO history_entries (
        category,
        reference,
        legacy_id,
        title,
        requested_by,
        requested_name,
        source,
        status,
        error_message,
        played_at,
        metadata_json
    ) VALUES (
        'voice',
        'voice:' || NEW.id,
        NULL,
        NEW.trigger_name,
        CASE WHEN NEW.status = 'simulated' THEN 'voice-simulator' ELSE 'voice' END,
        CASE WHEN NEW.status = 'simulated' THEN 'Simulador de voz' ELSE 'Voice Trigger' END,
        CASE WHEN NEW.status = 'simulated' THEN 'web' ELSE 'voice' END,
        NEW.status,
        NEW.error,
        NEW.executed_at,
        json_object(
            'trigger_id', NEW.trigger_id,
            'phrase_matched', NEW.phrase_matched,
            'action', NEW.action,
            'confidence', NEW.confidence,
            'latency_ms', NEW.latency_ms
        )
    );
END;

INSERT OR IGNORE INTO history_entries (
    category,
    reference,
    legacy_id,
    title,
    requested_by,
    requested_name,
    source,
    status,
    error_message,
    played_at,
    metadata_json
)
SELECT
    'voice',
    'voice:' || NEW.id,
    NULL,
    NEW.trigger_name,
    CASE WHEN NEW.status = 'simulated' THEN 'voice-simulator' ELSE 'voice' END,
    CASE WHEN NEW.status = 'simulated' THEN 'Simulador de voz' ELSE 'Voice Trigger' END,
    CASE WHEN NEW.status = 'simulated' THEN 'web' ELSE 'voice' END,
    NEW.status,
    NEW.error,
    NEW.executed_at,
    json_object(
        'trigger_id', NEW.trigger_id,
        'phrase_matched', NEW.phrase_matched,
        'action', NEW.action,
        'confidence', NEW.confidence,
        'latency_ms', NEW.latency_ms
    )
FROM voice_trigger_history AS NEW;
