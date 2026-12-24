//! The text of a motion file.
//!
//! Numbers have as many digits as their 32 bits need, where the writer of unity-rs keeps three decimals. They
//! have no exponents, since the parser of the Cubism SDK for native programs knows none.
use super::curve::Segments;
use crate::UnityError;
use std::fmt::{self, Display, Formatter};
use unity_rs_core::live2d_motion::CubismFadeMotion;

/// What a curve controls. Files have their curves in this order, and players rely on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Target {
    Model,
    Parameter,
    PartOpacity,
}

/// What a fade motion does not know about itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Playback {
    pub(super) fps: f32,
    pub(super) repeats: bool,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            fps: 30.0,
            repeats: true,
        }
    }
}

struct Curve {
    target: Target,
    /// As a JSON string.
    id: String,
    fades: Fades,
    segments: Segments,
}

/// Seconds. The SDK stores a negative number when the file had none, so the file gets none again.
struct Fades {
    fade_in: f32,
    fade_out: f32,
}

/// `None` for a motion without keys.
pub(super) fn write(
    motion: &CubismFadeMotion,
    playback: Playback,
    target: impl Fn(&str) -> Target,
    limit: u64,
) -> Result<Option<Vec<u8>>, UnityError> {
    let mut curves = Vec::new();
    for curve in &motion.curves {
        let Some(segments) = Segments::new(&curve.keyframes, motion.motion_length)? else {
            continue;
        };
        curves.push(Curve {
            target: target(&curve.parameter_id),
            id: sonic_rs::to_string(&curve.parameter_id)?,
            fades: Fades {
                fade_in: curve.fade_in_time,
                fade_out: curve.fade_out_time,
            },
            segments,
        });
    }
    if curves.is_empty() {
        return Ok(None);
    }
    curves.sort_by_key(|curve| curve.target);
    let mut text = head(motion, playback, &curves);
    for (number, curve) in curves.iter().enumerate() {
        if number > 0 {
            text.push(',');
        }
        text += &curve.to_string();
        if text.len() as u64 > limit {
            return Err(UnityError::Size);
        }
    }
    text += "]}";
    if text.len() as u64 > limit {
        return Err(UnityError::Size);
    }
    Ok(Some(text.into_bytes()))
}

/// Everything before the first curve.
fn head(motion: &CubismFadeMotion, playback: Playback, curves: &[Curve]) -> String {
    let count = |of: fn(&Segments) -> usize| -> usize {
        curves.iter().map(|curve| of(&curve.segments)).sum()
    };
    format!(
        concat!(
            r#"{{"Version":3,"Meta":{{"Duration":{},"Fps":{},"Loop":{},"AreBeziersRestricted":true"#,
            r#"{},"CurveCount":{},"TotalSegmentCount":{},"TotalPointCount":{},"#,
            r#""UserDataCount":0,"TotalUserDataSize":0}},"Curves":["#
        ),
        motion.motion_length,
        playback.fps,
        playback.repeats,
        Fades {
            fade_in: motion.fade_in_time,
            fade_out: motion.fade_out_time,
        },
        curves.len(),
        count(|segments| segments.segments),
        count(|segments| segments.points),
    )
}

impl Display for Curve {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self {
            target, id, fades, ..
        } = self;
        write!(
            f,
            r#"{{"Target":"{target:?}","Id":{id}{fades},"Segments":["#
        )?;
        for (number, value) in self.segments.values.iter().enumerate() {
            if number > 0 {
                f.write_str(",")?;
            }
            write!(f, "{value}")?;
        }
        f.write_str("]}")
    }
}
impl Display for Fades {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (name, seconds) in [("FadeInTime", self.fade_in), ("FadeOutTime", self.fade_out)] {
            if seconds >= 0.0 {
                write!(f, r#","{name}":{seconds}"#)?;
            }
        }
        Ok(())
    }
}
