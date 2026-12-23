//! Consumer policy binding. Streamforge owns RTCP classification and adaptation math.
use crate::config::constants::VIDEO_DEFAULT_BITRATE_KBPS;
use crate::infrastructure::media::webrtc_publisher::MAX_WEBRTC_VIEWERS;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use streamforge_rs::{
    Event, Events, QualityChangeEvent,
    webrtc::{
        Track,
        adaptation::{Action, Config, Policy},
        feedback::{FeedbackEvent, FeedbackKind},
    },
};
use tokio::sync::mpsc;

pub(super) const REPLACEMENT_INTERVAL: Duration = Duration::from_secs(5);
const QUALITY_EVENT_CAPACITY: usize = 16;

pub(super) fn policy() -> streamforge_rs::Result<Policy> {
    Policy::new(Config {
        min_bitrate: 128_000,
        max_bitrate: VIDEO_DEFAULT_BITRATE_KBPS * 1000,
        decrease_percent: 20,
        increase_percent: 10,
        high_loss: 26,
        low_loss: 5,
        healthy_reports: 3,
        min_interval: REPLACEMENT_INTERVAL,
        keyframe_interval: REPLACEMENT_INTERVAL,
        report_ttl: Duration::from_secs(15),
        max_viewers: MAX_WEBRTC_VIEWERS,
    })
}

/// Reject replayed receiver-report sequence checkpoints. No RTT/bandwidth inference.
pub(super) struct Adaptation {
    policy: Policy,
    reports: HashMap<u64, u32>,
    events: Events,
    event_rx: mpsc::Receiver<Event>,
}
impl Adaptation {
    pub fn new() -> streamforge_rs::Result<Self> {
        let (events, event_rx) = Events::channel(QUALITY_EVENT_CAPACITY)?;
        Ok(Self {
            policy: policy()?,
            reports: HashMap::new(),
            events,
            event_rx,
        })
    }
    pub fn observe(
        &mut self,
        event: &FeedbackEvent,
        now: Instant,
        bitrate: u32,
        active: &[u64],
    ) -> streamforge_rs::Result<Option<Action>> {
        self.reports.retain(|id, _| active.contains(id));
        if event.track != Track::Video || !active.contains(&event.viewer_id) {
            return Ok(None);
        }
        if let FeedbackKind::ReceiverReport {
            extended_highest_sequence: sequence,
            ..
        } = event.kind
        {
            if self.reports.get(&event.viewer_id).is_some_and(|old| {
                sequence.wrapping_sub(*old) == 0 || sequence.wrapping_sub(*old) > 0x7fff_ffff
            }) {
                return Ok(None);
            }
            if active.len() > MAX_WEBRTC_VIEWERS {
                return Err(streamforge_rs::Error::Exhausted("adaptation viewers"));
            }
            self.reports.insert(event.viewer_id, sequence);
        }
        self.policy
            .observe_with_events(event, now, bitrate, active, &self.events)
    }

    pub fn drain_quality_events(&mut self) -> Vec<QualityChangeEvent> {
        let mut drained = Vec::new();
        while let Ok(event) = self.event_rx.try_recv() {
            if let Event::QualityChanged(change) = event {
                drained.push(change);
            }
        }
        drained
    }

    pub fn dropped_quality_events(&self) -> u64 {
        self.events.dropped_non_terminal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(id: u64, kind: FeedbackKind) -> FeedbackEvent {
        FeedbackEvent {
            viewer_id: id,
            track: Track::Video,
            kind,
        }
    }
    fn report(id: u64, loss: u8, sequence: u32) -> FeedbackEvent {
        event(
            id,
            FeedbackKind::ReceiverReport {
                media_ssrc: 1,
                fraction_lost: loss,
                cumulative_lost: 0,
                jitter_ticks: 900,
                extended_highest_sequence: sequence,
                last_sender_report: 0,
                delay_since_sender_report: 0,
            },
        )
    }
    #[test]
    fn worst_viewer_caps_shared_encoder_and_nack_does_not_estimate_bandwidth() {
        let mut adaptation = Adaptation::new().unwrap();
        let now = Instant::now();
        assert_eq!(
            adaptation
                .observe(
                    &event(1, FeedbackKind::Nack { lost_packets: 10 }),
                    now,
                    1_500_000,
                    &[1, 2]
                )
                .unwrap(),
            None
        );
        assert_eq!(
            adaptation
                .observe(
                    &event(
                        2,
                        FeedbackKind::Remb {
                            bits_per_second: 300_000
                        }
                    ),
                    now,
                    1_500_000,
                    &[1, 2]
                )
                .unwrap(),
            Some(Action::Bitrate(300_000))
        );
        assert_eq!(
            adaptation
                .observe(&report(1, 80, 1), now, 300_000, &[1, 2])
                .unwrap(),
            None
        );
        assert_eq!(
            adaptation
                .observe(
                    &report(1, 80, 2),
                    now + REPLACEMENT_INTERVAL,
                    300_000,
                    &[1, 2]
                )
                .unwrap(),
            Some(Action::Bitrate(240_000))
        );
    }
    #[test]
    fn repeats_late_reports_inactive_viewers_and_audio_do_not_trigger_replacement() {
        let mut a = Adaptation::new().unwrap();
        let now = Instant::now();
        assert!(
            a.observe(&report(1, 80, 10), now, 1_000_000, &[1])
                .unwrap()
                .is_some()
        );
        assert_eq!(
            a.observe(
                &report(1, 80, 10),
                now + REPLACEMENT_INTERVAL,
                800_000,
                &[1]
            )
            .unwrap(),
            None
        );
        assert_eq!(
            a.observe(&report(1, 80, 9), now + REPLACEMENT_INTERVAL, 800_000, &[1])
                .unwrap(),
            None
        );
        assert_eq!(
            a.observe(
                &report(2, 80, 99),
                now + REPLACEMENT_INTERVAL,
                800_000,
                &[1]
            )
            .unwrap(),
            None
        );
        let mut audio = event(1, FeedbackKind::Pli);
        audio.track = Track::Audio;
        assert_eq!(
            a.observe(&audio, now + REPLACEMENT_INTERVAL, 800_000, &[1])
                .unwrap(),
            None
        );
        assert!(
            a.observe(
                &event(1, FeedbackKind::Remb { bits_per_second: 0 }),
                now + REPLACEMENT_INTERVAL,
                800_000,
                &[1]
            )
            .is_err()
        );
    }
    #[test]
    fn pli_and_fir_share_cooldown_and_bitrate_stays_within_limits() {
        let mut a = Adaptation::new().unwrap();
        let now = Instant::now();
        assert_eq!(
            a.observe(&event(1, FeedbackKind::Pli), now, 1_500_000, &[1])
                .unwrap(),
            Some(Action::Keyframe)
        );
        assert_eq!(
            a.observe(&event(1, FeedbackKind::Fir), now, 1_500_000, &[1])
                .unwrap(),
            None
        );
        assert_eq!(
            a.observe(
                &event(1, FeedbackKind::Fir),
                now + REPLACEMENT_INTERVAL,
                1_500_000,
                &[1]
            )
            .unwrap(),
            Some(Action::Keyframe)
        );
        assert_eq!(
            a.observe(
                &event(1, FeedbackKind::Remb { bits_per_second: 1 }),
                now + REPLACEMENT_INTERVAL,
                1_500_000,
                &[1]
            )
            .unwrap(),
            Some(Action::Bitrate(128_000))
        );
    }
    #[test]
    fn all_viewers_need_healthy_reports_before_increase_and_disconnect_removes_cap() {
        let mut a = Adaptation::new().unwrap();
        let now = Instant::now();
        for sequence in 1..=3 {
            assert_eq!(
                a.observe(&report(1, 0, sequence), now, 500_000, &[1, 2])
                    .unwrap(),
                None
            );
        }
        assert_eq!(
            a.observe(&report(2, 0, 1), now, 500_000, &[1, 2]).unwrap(),
            None
        );
        assert_eq!(
            a.observe(&report(2, 0, 2), now, 500_000, &[1, 2]).unwrap(),
            None
        );
        assert_eq!(
            a.observe(&report(2, 0, 3), now, 500_000, &[1, 2]).unwrap(),
            Some(Action::Bitrate(550_000))
        );
        assert_eq!(
            a.observe(
                &event(
                    2,
                    FeedbackKind::Remb {
                        bits_per_second: 128_000
                    }
                ),
                now + REPLACEMENT_INTERVAL,
                550_000,
                &[1, 2]
            )
            .unwrap(),
            Some(Action::Bitrate(128_000))
        );
        for sequence in 4..=6 {
            let action = a
                .observe(
                    &report(1, 0, sequence),
                    now + REPLACEMENT_INTERVAL * 2,
                    128_000,
                    &[1],
                )
                .unwrap();
            if sequence == 6 {
                assert_eq!(action, Some(Action::Bitrate(140_800)));
            }
        }
    }
}

#[cfg(test)]
mod expiry_tests {
    use super::*;
    #[test]
    fn expired_or_pending_viewer_reports_never_authorize_an_increase() {
        let now = Instant::now();
        let mut a = Adaptation::new().unwrap();
        let report = |viewer_id, sequence| FeedbackEvent {
            viewer_id,
            track: Track::Video,
            kind: FeedbackKind::ReceiverReport {
                media_ssrc: 1,
                fraction_lost: 0,
                cumulative_lost: 0,
                jitter_ticks: 0,
                extended_highest_sequence: sequence,
                last_sender_report: 0,
                delay_since_sender_report: 0,
            },
        };
        for sequence in 1..=3 {
            assert_eq!(
                a.observe(&report(1, sequence), now, 500_000, &[1, 2])
                    .unwrap(),
                None
            );
        }
        for sequence in 1..=3 {
            assert_eq!(
                a.observe(
                    &report(2, sequence),
                    now + Duration::from_secs(16),
                    500_000,
                    &[1, 2]
                )
                .unwrap(),
                None
            );
        }
        // A newly admitted viewer without reports cannot be assumed healthy.
        assert_eq!(
            a.observe(
                &report(2, 4),
                now + Duration::from_secs(16),
                500_000,
                &[2, 3]
            )
            .unwrap(),
            None
        );
        assert_eq!(a.reports.len(), 1);
    }

    #[test]
    fn emits_structured_quality_change_events_through_streamforge_channel() {
        let mut a = Adaptation::new().unwrap();
        let now = Instant::now();
        let high_loss = FeedbackEvent {
            viewer_id: 1,
            track: Track::Video,
            kind: FeedbackKind::ReceiverReport {
                media_ssrc: 1,
                fraction_lost: 80,
                cumulative_lost: 0,
                jitter_ticks: 900,
                extended_highest_sequence: 1,
                last_sender_report: 0,
                delay_since_sender_report: 0,
            },
        };
        assert_eq!(
            a.observe(&high_loss, now, 1_000_000, &[1]).unwrap(),
            Some(Action::Bitrate(800_000))
        );
        let events = a.drain_quality_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].previous_bitrate_bps, Some(1_000_000));
        assert_eq!(events[0].bitrate_bps, Some(800_000));
        assert_eq!(a.dropped_quality_events(), 0);
        assert_eq!(a.drain_quality_events().len(), 0);
    }
}
