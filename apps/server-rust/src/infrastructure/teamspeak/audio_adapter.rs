//! `TeamSpeak` audio output adapter implementing the platform-agnostic [`AudioOutputAdapter`].

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::domain::media::AudioOutputAdapter;
use crate::infrastructure::teamspeak::client::TeamSpeakManager;

pub struct TeamSpeakAudioAdapter {
    teamspeak: TeamSpeakManager,
}

impl TeamSpeakAudioAdapter {
    #[must_use]
    pub const fn new(teamspeak: TeamSpeakManager) -> Self {
        Self { teamspeak }
    }
}

impl AudioOutputAdapter for TeamSpeakAudioAdapter {
    fn name(&self) -> &'static str {
        "teamspeak"
    }

    fn is_available(&self) -> bool {
        self.teamspeak.status().connected
    }

    fn send_opus_frame<'a>(
        &'a self,
        frame: Arc<[u8]>,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            self.teamspeak
                .send_voice_opus(frame.to_vec())
                .await
                .map_err(|err| err.to_string())
        })
    }
}
