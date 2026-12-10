# Custom Wake Word Guide — `"Pentelho"` (KWS)

## 1. Current Production Default (`vosk_kws`)

- Uses `vosk-model-small-pt-0.3` with restricted grammar `["pentelho", "[unk]"]`.
- **Hardened against false positives**:
  - Artificial 100% confidence fallback (`conf = 1.0 if text else 0.0`) has been permanently removed.
  - Missing/unknown word scores (`None` / `0.0`) are rejected.
  - `ActivationPolicy::Isolated` (default) only accepts `"pentelho"` spoken cleanly as an isolated utterance, preventing casual mid-sentence activations (e.g., `"eu falei pentelho ontem"` or phonetically similar words like `"papinho"`, `"pente"`, `"telhado"`).
  - `ActivationPolicy::SinglePhrase` (optional in `/voice-triggers`) accepts leading-prefix commands (`"Pentelho tocar música Queen"`) while still rejecting middle/end occurrences.

## 2. Testing KWS Without TeamSpeak

Use the **Laboratório do Voice Engine** on `/voice-triggers` or call the REST API directly:

```bash
POST /api/voice-triggers/engine/kws/test
{
  "audioBase64": "<base64-encoded PCM 16-bit WAV>",
  "wakeWord": "Pentelho",
  "sensitivity": 0.7,
  "activationPolicy": "isolated"
}
```

## 3. Preparing a Custom Native KWS Model (`.rpw` / `openWakeWord`)

When migrating away from transitional Python Vosk KWS to a dedicated acoustic wake-word model:

1. **Collect Positive Samples** (minimum 15–30 clean WAV recordings at 16 kHz mono, 16-bit PCM):
   - Vary distance, tone, volume, and speaking speed for `"Pentelho"`.
   - Record with the actual TeamSpeak microphone profile when possible.
2. **Collect Negative Samples** (minimum 30–50 WAV recordings):
   - Casual Portuguese conversation without the wake word.
   - Phonetically similar words: `"papinho"`, `"pente"`, `"telhado"`, `"penteado"`, `"espelho"`, `"joelho"`.
   - Background music, keyboard clicks, and mic hiss.
3. **Build / Validate**:
   - Note on `rustpotter` crate (`3.0.2`): direct Cargo integration is currently blocked upstream because `candle-core 0.2.2` fails to compile against `half 2.7.1` (`rand_distr 0.4` vs `0.5` trait mismatch). Once upstream updates `candle-core`, `.rpw` models built with `rustpotter-cli` can be loaded natively with zero Python.
   - Validate every candidate model against the negative sample corpus before enabling in production, targeting **< 1 false activation per 8 hours** of casual channel speech.
