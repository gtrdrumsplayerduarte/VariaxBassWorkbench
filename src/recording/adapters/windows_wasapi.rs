//! Inactive WASAPI runtime-format and buffer contract.
//!
//! This module accepts formats from a sealed fake endpoint only. It has no
//! Windows API, endpoint discovery, or live stream initialization path.

use std::marker::PhantomData;
use std::rc::Rc;

use crate::pod_audio::RecordRoute;
use crate::recording::capture::{CaptureError, CaptureSession, ChannelMap, ValidatedPlan};

mod sealed {
    pub trait Sealed {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasapiSampleFormat {
    Pcm16,
    Pcm24In32,
    Float32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WasapiMixFormat {
    pub sample_rate: u32,
    pub channels: u8,
    pub channel_mask: u32,
    pub sample_format: WasapiSampleFormat,
}

pub trait WasapiFormatEndpoint: sealed::Sealed {
    fn mix_format(&self) -> WasapiMixFormat;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WasapiRefusal {
    UnsupportedRate(u32),
    UnsupportedChannels(u8),
    UnsupportedChannelMask(u32),
    UnsupportedSampleFormat(WasapiSampleFormat),
    InvalidTakeLimit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WasapiBufferFlags {
    pub silent: bool,
    pub data_discontinuity: bool,
    pub timestamp_error: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WasapiError {
    Capture(CaptureError),
    Refused(WasapiRefusal),
}

impl From<CaptureError> for WasapiError {
    fn from(value: CaptureError) -> Self {
        Self::Capture(value)
    }
}

#[derive(Debug)]
pub struct PreparedWasapiCapture {
    plan: ValidatedPlan,
}

impl PreparedWasapiCapture {
    pub fn from_endpoint<E: WasapiFormatEndpoint>(
        endpoint: &E,
        signal_route: RecordRoute,
        max_take_bytes: u64,
    ) -> Result<Self, WasapiError> {
        let format = endpoint.mix_format();
        if format.channels != 2 {
            return Err(WasapiError::Refused(WasapiRefusal::UnsupportedChannels(
                format.channels,
            )));
        }
        if format.channel_mask != 3 {
            return Err(WasapiError::Refused(WasapiRefusal::UnsupportedChannelMask(
                format.channel_mask,
            )));
        }
        if format.sample_format != WasapiSampleFormat::Pcm16 {
            return Err(WasapiError::Refused(
                WasapiRefusal::UnsupportedSampleFormat(format.sample_format),
            ));
        }
        let plan = match ValidatedPlan::software_synthetic(
            format.sample_rate,
            format.channels,
            ChannelMap { left: 0, right: 1 },
            signal_route,
            max_take_bytes,
        ) {
            Ok(plan) => plan,
            Err(CaptureError::InvalidClock) => {
                return Err(WasapiError::Refused(WasapiRefusal::UnsupportedRate(
                    format.sample_rate,
                )));
            }
            Err(CaptureError::Take(_)) => {
                return Err(WasapiError::Refused(WasapiRefusal::InvalidTakeLimit));
            }
            Err(error) => return Err(WasapiError::Capture(error)),
        };
        Ok(Self { plan })
    }

    pub fn start(self, generation: u64) -> Result<WasapiCapture, WasapiError> {
        Ok(WasapiCapture {
            session: CaptureSession::start(self.plan, generation)?,
            ended: false,
            received_buffer: false,
            timing_uncertain: false,
            owner: PhantomData,
        })
    }
}

pub struct WasapiCapture {
    session: CaptureSession,
    ended: bool,
    received_buffer: bool,
    timing_uncertain: bool,
    owner: PhantomData<Rc<()>>,
}

impl WasapiCapture {
    pub fn session(&self) -> &CaptureSession {
        &self.session
    }

    /// True after any packet reports an uncertain timestamp. Its PCM is kept.
    pub fn timing_uncertain(&self) -> bool {
        self.timing_uncertain
    }

    /// Feeds one bounded shared-session buffer from an injected endpoint.
    pub fn complete_buffer(
        &mut self,
        generation: u64,
        flags: WasapiBufferFlags,
        frame_count: usize,
        bytes: &[u8],
    ) -> Result<usize, WasapiError> {
        if self.ended {
            return Err(WasapiError::Capture(CaptureError::Stopped));
        }
        self.session.check_callback_admission(generation)?;
        self.timing_uncertain |= flags.timestamp_error;
        if flags.data_discontinuity && self.received_buffer {
            let error = self
                .session
                .adapter_discontinuity(generation, -2)
                .unwrap_err();
            self.ended = true;
            return Err(WasapiError::Capture(error));
        }
        let byte_count = frame_count
            .checked_mul(4)
            .filter(|count| *count <= crate::recording::STREAM_CHUNK_BYTES_MAX)
            .ok_or(WasapiError::Capture(CaptureError::MisalignedChunk))?;
        if byte_count == 0 {
            self.received_buffer = true;
            return Ok(0);
        }
        if !flags.silent && bytes.len() != byte_count {
            return Err(WasapiError::Capture(CaptureError::MisalignedChunk));
        }
        let silence;
        let pcm = if flags.silent {
            silence = vec![0; byte_count];
            silence.as_slice()
        } else {
            bytes
        };
        self.session.callback_software_chunk(generation, pcm)?;
        let drained = self.session.drain()?;
        self.received_buffer = true;
        Ok(drained)
    }

    pub fn device_lost(&mut self) -> Result<(), WasapiError> {
        if self.ended {
            return Ok(());
        }
        self.ended = true;
        self.session.disconnect()?;
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), WasapiError> {
        if self.ended {
            return Ok(());
        }
        self.ended = true;
        self.session.stop()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeEndpoint(WasapiMixFormat);
    impl sealed::Sealed for FakeEndpoint {}
    impl WasapiFormatEndpoint for FakeEndpoint {
        fn mix_format(&self) -> WasapiMixFormat {
            self.0
        }
    }

    fn endpoint(rate: u32) -> FakeEndpoint {
        FakeEndpoint(WasapiMixFormat {
            sample_rate: rate,
            channels: 2,
            channel_mask: 3,
            sample_format: WasapiSampleFormat::Pcm16,
        })
    }

    fn prepare(rate: u32) -> Result<PreparedWasapiCapture, WasapiError> {
        PreparedWasapiCapture::from_endpoint(
            &endpoint(rate),
            RecordRoute::SendProcessedGuitar,
            crate::recording::TAKE_BYTES_CEILING,
        )
    }

    #[test]
    fn maps_the_fake_runtime_mix_format_without_baking_in_a_rate() {
        for rate in [22_050, 44_100, 48_000, 88_200, 96_000] {
            let prepared = prepare(rate).unwrap();
            assert_eq!(prepared.plan.contract().clock, (rate, 1));
        }
        assert_eq!(
            prepare(32_000).unwrap_err(),
            WasapiError::Refused(WasapiRefusal::UnsupportedRate(32_000))
        );
    }

    #[test]
    fn refuses_formats_channels_and_masks_with_a_specific_reason() {
        let mut unsupported = endpoint(48_000);
        unsupported.0.sample_format = WasapiSampleFormat::Float32;
        assert_eq!(
            PreparedWasapiCapture::from_endpoint(
                &unsupported,
                RecordRoute::SendProcessedGuitar,
                crate::recording::TAKE_BYTES_CEILING,
            )
            .unwrap_err(),
            WasapiError::Refused(WasapiRefusal::UnsupportedSampleFormat(
                WasapiSampleFormat::Float32
            ))
        );
        let mut bad_channels = endpoint(48_000);
        bad_channels.0.channels = 1;
        assert!(matches!(
            PreparedWasapiCapture::from_endpoint(
                &bad_channels,
                RecordRoute::SendProcessedGuitar,
                crate::recording::TAKE_BYTES_CEILING,
            ),
            Err(WasapiError::Refused(WasapiRefusal::UnsupportedChannels(1)))
        ));
        let mut bad_mask = endpoint(48_000);
        bad_mask.0.channel_mask = 0;
        assert!(matches!(
            PreparedWasapiCapture::from_endpoint(
                &bad_mask,
                RecordRoute::SendProcessedGuitar,
                crate::recording::TAKE_BYTES_CEILING,
            ),
            Err(WasapiError::Refused(WasapiRefusal::UnsupportedChannelMask(
                0
            )))
        ));
    }

    #[test]
    fn buffer_flags_silence_discontinuity_device_loss_and_stop_follow_session_lifecycle() {
        let mut stream = prepare(44_100).unwrap().start(9).unwrap();
        assert_eq!(
            stream.complete_buffer(
                9,
                WasapiBufferFlags {
                    silent: true,
                    ..Default::default()
                },
                1,
                &[]
            ),
            Ok(1)
        );
        assert_eq!(
            stream.complete_buffer(9, WasapiBufferFlags::default(), 1, &[1, 2, 3, 4]),
            Ok(1)
        );
        stream.stop().unwrap();
        assert_eq!(stream.session().take().pcm(), [0, 0, 0, 0, 1, 2, 3, 4]);

        let mut lost = prepare(48_000).unwrap().start(10).unwrap();
        assert_eq!(
            lost.device_lost(),
            Err(WasapiError::Capture(CaptureError::Disconnected))
        );
        assert_eq!(
            lost.session().retained_error(),
            Some(CaptureError::Disconnected)
        );

        let mut discontinuity = prepare(48_000).unwrap().start(11).unwrap();
        assert_eq!(
            discontinuity.complete_buffer(
                11,
                WasapiBufferFlags {
                    silent: true,
                    data_discontinuity: true,
                    ..Default::default()
                },
                1,
                &[],
            ),
            Ok(1)
        );
        assert_eq!(discontinuity.session().take().pcm(), [0, 0, 0, 0]);
    }

    #[test]
    fn timestamp_error_keeps_samples_and_combined_silence_flags_are_defined() {
        let mut timed = prepare(48_000).unwrap().start(12).unwrap();
        assert_eq!(
            timed.complete_buffer(
                12,
                WasapiBufferFlags {
                    timestamp_error: true,
                    ..Default::default()
                },
                1,
                &[1, 2, 3, 4],
            ),
            Ok(1)
        );
        assert!(timed.timing_uncertain());
        timed.stop().unwrap();
        assert_eq!(timed.session().take().pcm(), [1, 2, 3, 4]);

        let mut silent_timed = prepare(48_000).unwrap().start(13).unwrap();
        assert_eq!(
            silent_timed.complete_buffer(
                13,
                WasapiBufferFlags {
                    silent: true,
                    timestamp_error: true,
                    ..Default::default()
                },
                2,
                &[],
            ),
            Ok(1)
        );
        assert!(silent_timed.timing_uncertain());
        silent_timed.stop().unwrap();
        assert_eq!(silent_timed.session().take().pcm(), [0; 8]);

        let mut first_discontinuity = prepare(48_000).unwrap().start(14).unwrap();
        assert_eq!(
            first_discontinuity.complete_buffer(
                14,
                WasapiBufferFlags {
                    silent: true,
                    data_discontinuity: true,
                    ..Default::default()
                },
                1,
                &[],
            ),
            Ok(1)
        );

        let mut later_discontinuity = prepare(48_000).unwrap().start(15).unwrap();
        later_discontinuity
            .complete_buffer(15, WasapiBufferFlags::default(), 1, &[5, 6, 7, 8])
            .unwrap();
        assert_eq!(
            later_discontinuity.complete_buffer(
                15,
                WasapiBufferFlags {
                    silent: true,
                    data_discontinuity: true,
                    ..Default::default()
                },
                1,
                &[],
            ),
            Err(WasapiError::Capture(CaptureError::AdapterDiscontinuity(-2)))
        );
        assert_eq!(later_discontinuity.session().take().pcm(), [5, 6, 7, 8]);
    }

    #[test]
    fn stale_flagged_and_zero_frame_callbacks_do_not_change_live_adapter_state() {
        let mut stream = prepare(48_000).unwrap().start(21).unwrap();
        assert_eq!(
            stream.complete_buffer(
                20,
                WasapiBufferFlags {
                    data_discontinuity: true,
                    timestamp_error: true,
                    ..Default::default()
                },
                0,
                &[],
            ),
            Err(WasapiError::Capture(CaptureError::StaleGeneration))
        );
        assert!(!stream.ended);
        assert!(!stream.received_buffer);
        assert!(!stream.timing_uncertain());
        assert_eq!(
            stream.complete_buffer(
                21,
                WasapiBufferFlags {
                    silent: true,
                    data_discontinuity: true,
                    ..Default::default()
                },
                1,
                &[],
            ),
            Ok(1)
        );

        let mut after_audio = prepare(48_000).unwrap().start(22).unwrap();
        after_audio
            .complete_buffer(22, WasapiBufferFlags::default(), 1, &[1, 2, 3, 4])
            .unwrap();
        assert_eq!(
            after_audio.complete_buffer(
                99,
                WasapiBufferFlags {
                    data_discontinuity: true,
                    timestamp_error: true,
                    ..Default::default()
                },
                1,
                &[5, 6, 7, 8],
            ),
            Err(WasapiError::Capture(CaptureError::StaleGeneration))
        );
        assert!(!after_audio.ended);
        assert!(after_audio.received_buffer);
        assert!(!after_audio.timing_uncertain());
        assert_eq!(
            after_audio.complete_buffer(22, WasapiBufferFlags::default(), 1, &[5, 6, 7, 8]),
            Ok(1)
        );
        after_audio.stop().unwrap();
        assert_eq!(after_audio.session().take().pcm(), [1, 2, 3, 4, 5, 6, 7, 8]);
    }
}
