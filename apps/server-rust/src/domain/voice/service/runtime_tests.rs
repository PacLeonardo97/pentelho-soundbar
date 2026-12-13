use super::*;
#[test]
fn inactive_speakers_are_evicted_without_growing_vad_memory() {
    let directory = tempfile::tempdir().unwrap();
    let voice = VoiceTriggerService::new(
        crate::infrastructure::db::Database::open_in_memory().unwrap(),
        directory.path(),
    );
    for speaker in 0..32 {
        voice.segment_pcm_samples(speaker, &[0; 320]);
    }
    {
        let mut runtime = voice.runtime.lock().unwrap();
        assert_eq!(runtime.vad_by_speaker.len(), 32);
        for slot in runtime.vad_by_speaker.values_mut() {
            slot.last_seen = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        }
    }
    voice.segment_pcm_samples(33, &[0; 320]);
    let runtime = voice.runtime.lock().unwrap();
    assert_eq!(runtime.vad_by_speaker.len(), 1);
    assert!(runtime.vad_by_speaker.contains_key(&33));
}
