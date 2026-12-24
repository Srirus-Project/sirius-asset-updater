use super::*;

const HOLD: f32 = f32::INFINITY;

fn key([time, value, in_slope, out_slope]: [f32; 4]) -> CubismMotionKeyframe {
    CubismMotionKeyframe {
        time,
        value,
        in_slope,
        out_slope,
    }
}
fn segments(keys: &[[f32; 4]]) -> Segments {
    let keys: Vec<_> = keys.iter().copied().map(key).collect();
    Segments::new(&keys, 2.0).unwrap().unwrap()
}

/// What a player shows at a time: the segments as the SDK for native programs evaluates them.
fn played(values: &[f32], time: f64) -> f64 {
    let number = |index: usize| f64::from(values[index]);
    let (mut start, mut low, mut at) = (number(0), number(1), 2);
    while at < values.len() {
        let points = if values[at] == BEZIER { 3 } else { 1 };
        let (stop, high) = (number(at + 2 * points - 1), number(at + 2 * points));
        if time < stop {
            let t = (time - start) / (stop - start);
            let between = |a: f64, b: f64| a + (b - a) * t;
            return if values[at] == STEPPED {
                low
            } else if values[at] == LINEAR {
                between(low, high)
            } else {
                let (first, second) = (number(at + 2), number(at + 4));
                let (a, b, c) = (
                    between(low, first),
                    between(first, second),
                    between(second, high),
                );
                between(between(a, b), between(b, c))
            };
        }
        (start, low) = (stop, high);
        at += 1 + 2 * points;
    }
    low
}
/// What Unity evaluates between two keys, as a Hermite polynomial.
fn evaluated(keys: &[[f32; 4]], time: f64) -> f64 {
    let after = keys.iter().position(|key| f64::from(key[0]) > time);
    let (from, to) = match after {
        Some(0) => return keys[0][1].into(),
        Some(next) => (keys[next - 1], keys[next]),
        None => return keys[keys.len() - 1][1].into(),
    };
    if from[3].is_infinite() || to[2].is_infinite() {
        return from[1].into();
    }
    let [start, low, _, leaving] = from.map(f64::from);
    let [stop, high, arriving, _] = to.map(f64::from);
    let span = stop - start;
    let t = (time - start) / span;
    let (square, cube) = (t * t, t * t * t);
    (2.0 * cube - 3.0 * square + 1.0) * low
        + (cube - 2.0 * square + t) * span * leaving
        + (3.0 * square - 2.0 * cube) * high
        + (cube - square) * span * arriving
}

#[test]
fn every_kind_of_tangent_has_its_segment() {
    // A straight line, whose slope is rounded: one third has no exact number.
    let third = 1.0 / 3.0;
    let line = segments(&[[0.0, 1.0, 0.0, third], [3.0, 2.0, third, 0.0]]);
    assert_eq!(line.values, [0.0, 1.0, LINEAR, 3.0, 2.0]);
    assert_eq!((line.segments, line.points), (1, 2));
    // The same values with flat tangents are an ease and no line.
    let ease = segments(&[[0.0, 1.0, 0.0, 0.0], [3.0, 4.0, 0.0, 0.0]]);
    assert_eq!(
        ease.values,
        [0.0, 1.0, BEZIER, 1.0, 1.0, 2.0, 4.0, 3.0, 4.0]
    );
    assert_eq!((ease.segments, ease.points), (1, 4));
    let curved = segments(&[[0.5, 0.0, 0.0, 2.0], [2.0, 3.0, -4.0, 0.0]]);
    assert_eq!(
        curved.values,
        [0.5, 0.0, BEZIER, 1.0, 1.0, 1.5, 5.0, 2.0, 3.0]
    );
    for (leaving, arriving) in [(HOLD, 0.0), (0.0, HOLD), (HOLD, HOLD)] {
        let held = segments(&[[0.0, 1.0, 0.0, leaving], [1.0, 2.0, arriving, 0.0]]);
        assert_eq!(held.values, [0.0, 1.0, STEPPED, 1.0, 2.0]);
        assert_eq!((held.segments, held.points), (1, 2));
    }
    let constant = segments(&[[0.0, 5.0, 0.0, 0.0], [1.0, 5.0, 0.0, 0.0]]);
    assert_eq!(constant.values, [0.0, 5.0, LINEAR, 1.0, 5.0]);
}

/// Real motions have keys at such a distance, where the writer of unity-rs drops the one in the middle.
#[test]
fn keys_a_hundredth_of_a_second_apart_are_all_kept() {
    let curve = segments(&[
        [0.0, 1.0, 0.0, 0.0],
        [0.01, 3.0, 0.0, 0.0],
        [1.0, 3.0, 0.0, 0.0],
    ]);
    assert_eq!(curve.segments, 2);
    assert!((played(&curve.values, 0.005) - 2.0).abs() < 1e-6);
    assert_eq!(played(&curve.values, 0.02), 3.0);
}

#[test]
fn curves_without_an_interval_keep_their_value() {
    assert_eq!(Segments::new(&[], 2.0).unwrap(), None);
    let single = segments(&[[0.0, 7.0, 0.0, 0.0]]);
    assert_eq!(single.values, [0.0, 7.0, LINEAR, 2.0, 7.0]);
    assert_eq!((single.segments, single.points), (1, 2));
    let late = segments(&[[3.0, 7.0, 0.0, 0.0]]);
    assert_eq!(late.values, [3.0, 7.0, LINEAR, 3.0, 7.0]);
    // Two keys at one time are a jump.
    let jump = segments(&[
        [0.0, 0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 5.0],
        [1.0, 1.0, 5.0, 0.0],
    ]);
    assert_eq!(jump.values[5..], [STEPPED, 1.0, 1.0]);
    let backwards = [[1.0, 0.0, 0.0, 0.0], [0.5, 0.0, 0.0, 0.0]].map(key);
    let error = Segments::new(&backwards, 2.0).unwrap_err();
    assert_eq!(error.to_string(), "the keys of a motion are not in order");
}

/// Values and tangents of the size that real motions have, in all combinations of kinds.
#[test]
fn a_player_shows_the_values_of_the_unity_curve() {
    // A generator with a fixed start, so that every run has the same curves.
    let mut state = 0x2545_F491_u32;
    let mut random = |low: f32, high: f32| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        low + (high - low) * (state >> 8) as f32 / (1 << 24) as f32
    };
    let (mut worst, mut kinds) = (0.0_f64, [0; 3]);
    for number in 0..200 {
        let range = [1.0, 30.0, 250.0][number % 3];
        let mut time = 0.0;
        let mut keys: Vec<[f32; 4]> = Vec::new();
        for index in 0..20 {
            let mut slope = || match index % 5 {
                0 => 0.0,
                1 => HOLD,
                _ => random(-range, range) * 4.0,
            };
            let (arriving, leaving) = (slope(), slope());
            keys.push([time, random(-range, range), arriving, leaving]);
            time += random(0.008, 0.5);
        }
        // One pair on a line, with slopes that are rounded as an importer rounds them.
        let slope = (keys[3][1] - keys[2][1]) / (keys[3][0] - keys[2][0]);
        (keys[2][3], keys[3][2]) = (slope, slope);
        let curve = segments(&keys);
        let mut at = 2;
        while at < curve.values.len() {
            let kind = curve.values[at] as usize;
            kinds[kind] += 1;
            at += if kind == 1 { 7 } else { 3 };
        }
        for step in 0..=(time * 240.0) as usize {
            let time = step as f64 / 240.0;
            let difference = played(&curve.values, time) - evaluated(&keys, time);
            worst = worst.max(difference.abs());
        }
    }
    assert!(kinds.iter().all(|count| *count >= 200), "{kinds:?}");
    assert!(worst < 0.0001, "{worst}");
}
