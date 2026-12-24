//! Unity curves as segments of a motion file.
//!
//! Between two keys Unity evaluates the cubic polynomial that has their values and tangents. A Bezier segment
//! whose control points are at one and two thirds of the time is the same polynomial, so nothing is sampled.
//! The segments differ from the curve only by the rounding of their control points to 32 bits.
use crate::UnityError;
use unity_rs_core::live2d_motion::CubismMotionKeyframe;

/// Numbers that start a segment in the file.
const LINEAR: f32 = 0.0;
const BEZIER: f32 = 1.0;
const STEPPED: f32 = 2.0;

/// Part of the rise between two keys by which a tangent may miss the straight line. Tangents of straight
/// lines are rounded to 32 bits.
const STRAIGHT: f64 = 1e-6;

/// One curve as the file has it.
#[derive(Debug, PartialEq)]
pub(super) struct Segments {
    /// Time and value of the first key, then every segment: its kind and its points.
    pub(super) values: Vec<f32>,
    pub(super) segments: usize,
    pub(super) points: usize,
}
impl Segments {
    /// `None` without keys. A single key holds its value until `end`, because players look for the value
    /// of a curve in its segments.
    pub(super) fn new(keys: &[CubismMotionKeyframe], end: f32) -> Result<Option<Self>, UnityError> {
        let Some(first) = keys.first() else {
            return Ok(None);
        };
        let mut curve = Self {
            values: vec![first.time, first.value],
            segments: 0,
            points: 1,
        };
        for (from, to) in keys.iter().zip(&keys[1..]) {
            curve.join(from, to)?;
        }
        if keys.len() == 1 {
            curve.push(LINEAR, &[end.max(first.time), first.value]);
        }
        Ok(Some(curve))
    }
    fn join(
        &mut self,
        from: &CubismMotionKeyframe,
        to: &CubismMotionKeyframe,
    ) -> Result<(), UnityError> {
        let [start, stop, low, high] = [from.time, to.time, from.value, to.value].map(f64::from);
        let span = stop - start;
        if span < 0.0 {
            return Err(UnityError::Format("the keys of a motion are not in order"));
        }
        // An infinite tangent on either side holds the value until the next key.
        if span == 0.0 || !from.out_slope.is_finite() || !to.in_slope.is_finite() {
            self.push(STEPPED, &[to.time, to.value]);
            return Ok(());
        }
        let rise = high - low;
        let [leaving, arriving] =
            [from.out_slope, to.in_slope].map(|slope| f64::from(slope) * span);
        let straight = |tangent: f64| (tangent - rise).abs() <= rise.abs() * STRAIGHT;
        if straight(leaving) && straight(arriving) {
            self.push(LINEAR, &[to.time, to.value]);
        } else {
            let control = [
                start + span / 3.0,
                low + leaving / 3.0,
                stop - span / 3.0,
                high - arriving / 3.0,
            ];
            let [a, b, c, d] = control.map(|number| number as f32);
            self.push(BEZIER, &[a, b, c, d, to.time, to.value]);
        }
        Ok(())
    }
    fn push(&mut self, kind: f32, points: &[f32]) {
        self.values.push(kind);
        self.values.extend(points);
        self.segments += 1;
        self.points += points.len() / 2;
    }
}

#[cfg(test)]
mod tests;
