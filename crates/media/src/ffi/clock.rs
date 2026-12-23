//! The position of a stream while it is encoded frame by frame.

use rsmpeg::ffi;

use super::error::{media_error, valid_rational};
use super::MediaError;

/// Constant-rate native streams may have a demuxer origin, but must never silently
/// collapse gaps or variable-rate timing into sequential frames.
#[derive(Default)]
pub(super) struct FrameClock {
    pub(super) index: i64,
    pub(super) origin: Option<i64>,
    pub(super) audio_samples: i64,
}
impl FrameClock {
    pub(super) fn check_video(
        &mut self,
        timestamp: i64,
        input_base: ffi::AVRational,
        output_base: ffi::AVRational,
    ) -> Result<(), MediaError> {
        if timestamp == ffi::AV_NOPTS_VALUE || valid_rational(input_base).is_none() {
            return Ok(());
        }
        let expected = unsafe { ffi::av_rescale_q(self.index, output_base, input_base) };
        let origin = *self
            .origin
            .get_or_insert(timestamp.saturating_sub(expected));
        // Container timestamp quantization can round a CFR frame by one tick.
        if timestamp.abs_diff(origin.saturating_add(expected)) > 1 {
            return Err(media_error(
                "non-constant video timing requires CLI encoding",
            ));
        }
        Ok(())
    }
}
