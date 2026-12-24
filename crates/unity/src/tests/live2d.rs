//! Fade motions beside the clips and the model that they belong to.
use super::{decode, message, object, open, LIMIT};
use crate::{Motions, UnityError};
use sirius_asset_testkit::unity::{
    described::{
        asset_bundle, mono_behaviour, synthetic_described_objects, text_asset, Described, Value,
    },
    live2d::{animation_clip, fade_motion, moc, model, FadeCurve, Key},
    synthetic_texture,
};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

const HOLD: f32 = f32::INFINITY;
const RISE: [Key; 2] = [[0.0, 0.0, 0.0, 1.0], [2.0, 2.0, 1.0, 0.0]];

/// A curve that has no fading times of its own.
fn curve<'a>(id: &'a str, keys: &'a [Key]) -> FadeCurve<'a> {
    FadeCurve {
        id,
        fades: [-1.0; 2],
        keys,
    }
}
/// The motion file of the object 1.
fn motion3(objects: &[Described]) -> String {
    let bundle = open(&synthetic_described_objects(objects));
    let bytes = Motions::default()
        .motion3(object(&bundle, 1), LIMIT)
        .unwrap()
        .unwrap();
    String::from_utf8(bytes).unwrap()
}
/// Frame rate and repetition in a motion file.
fn playback(motion: &str) -> (f64, bool) {
    let motion: sonic_rs::Value = sonic_rs::from_str(motion).unwrap();
    let meta = motion.get("Meta").unwrap();
    let fps = meta.get("Fps").and_then(|fps| fps.as_f64()).unwrap();
    (fps, meta.get("Loop").and_then(|l| l.as_bool()).unwrap())
}

#[test]
fn a_fade_motion_becomes_the_motion_file_that_it_was_imported_from() {
    let step = [[0.0, 0.1, 0.0, 0.0], [0.5, 1.0, HOLD, 0.0]];
    let ease = [[0.0, -30.0, 0.0, 0.0], [1.5, 30.25, 0.0, 0.0]];
    let curves = [
        curve("PartArmL", &step),
        FadeCurve {
            id: "ParamAngleX",
            fades: [0.25, 0.0],
            keys: &ease,
        },
        curve("Param\"Part\"", &RISE),
        curve("EyeBlink", &RISE),
    ];
    let moc = moc(&["PartArmL"], &["ParamAngleX", "Param\"Part\""]);
    let motion = motion3(&[
        fade_motion(1, "mtn_Wave01.fade", 2.125, &curves),
        animation_clip(2, "mtn_Wave01", 60.0, false),
        model(3, "model", &moc),
    ]);
    let expected = concat!(
        r#"{"Version":3,"Meta":{"Duration":2.125,"Fps":60,"Loop":false,"AreBeziersRestricted":true,"#,
        r#""FadeInTime":1,"CurveCount":4,"TotalSegmentCount":4,"TotalPointCount":10,"#,
        r#""UserDataCount":0,"TotalUserDataSize":0},"Curves":["#,
        r#"{"Target":"Model","Id":"EyeBlink","Segments":[0,0,0,2,2]},"#,
        r#"{"Target":"Parameter","Id":"ParamAngleX","FadeInTime":0.25,"FadeOutTime":0,"#,
        r#""Segments":[0,-30,1,0.5,-30,1,30.25,1.5,30.25]},"#,
        r#"{"Target":"Parameter","Id":"Param\"Part\"","Segments":[0,0,0,2,2]},"#,
        r#"{"Target":"PartOpacity","Id":"PartArmL","Segments":[0,0.1,2,0.5,1]}]}"#,
    );
    // Without the event `InstanceId` of the clip, which names an object of the editor.
    assert_eq!(motion, expected);
}

/// unity-rs alone would refuse the motion if only the tangent that leaves the first key is infinite.
#[test]
fn an_infinite_tangent_on_either_side_holds_the_value_until_the_next_key() {
    for (leaving, arriving) in [(HOLD, 0.0), (0.0, HOLD), (HOLD, HOLD)] {
        let keys = [
            [0.0, 0.0, 0.0, leaving],
            [1.0, 1.0, arriving, 0.0],
            [2.0, 3.0, 0.0, 0.0],
        ];
        let curves = [curve("ParamAngleX", &RISE), curve("ParamAngleY", &keys)];
        let motion = motion3(&[fade_motion(1, "a.fade", 2.0, &curves)]);
        let expected = r#""Id":"ParamAngleY","Segments":[0,0,2,1,1,1,"#;
        assert!(motion.contains(expected), "{leaving} {arriving}: {motion}");
    }
}

/// Unity shows no value with them, so the motion is broken.
#[test]
fn tangents_that_are_no_slope_are_an_error() {
    for slope in [f32::NAN, -HOLD] {
        let keys = [[0.0, 0.0, 0.0, slope], [1.0, 1.0, 0.0, 0.0]];
        let curves = [curve("ParamAngleX", &keys)];
        let bundle = open(&synthetic_described_objects(&[fade_motion(
            1, "a.fade", 1.0, &curves,
        )]));
        let result = Motions::default().motion3(object(&bundle, 1), LIMIT);
        let expected = "motion keyframe outSlope is not supported";
        assert!(message(result).contains(expected), "{slope}");
    }
}

#[test]
fn numbers_have_all_digits_and_no_exponent() {
    let keys = [
        [0.0, 1e-7, 0.0, HOLD],
        [0.1, 1e10, HOLD, HOLD],
        [0.33333334, -123.456_79, HOLD, 0.0],
    ];
    let motion = motion3(&[fade_motion(
        1,
        "a.fade",
        1.0,
        &[curve("ParamAngleX", &keys)],
    )]);
    let expected = "[0,0.0000001,2,0.1,10000000000,2,0.33333334,-123.45679]";
    assert!(motion.contains(expected), "{motion}");
}

/// The names decide when there is no model, or none that has the curve.
#[test]
fn only_a_parameter_of_the_model_may_have_part_in_its_name() {
    let names = ["ParamPartyHat", "HAIRPART", "ParamAngleX"];
    let curves = names.map(|id| curve(id, &RISE));
    let targets = |parameters: &[&str]| {
        let moc = moc(&[], parameters);
        let motion = motion3(&[
            fade_motion(1, "a.fade", 1.0, &curves),
            model(2, "model", &moc),
        ]);
        let motion: sonic_rs::Value = sonic_rs::from_str(&motion).unwrap();
        let curves = motion.get("Curves").and_then(|c| c.as_array()).unwrap();
        let text = |curve: &sonic_rs::Value, field| {
            let text = curve.get(field).and_then(|t| t.as_str());
            text.unwrap().to_owned()
        };
        let curves = curves.iter().map(|c| (text(c, "Id"), text(c, "Target")));
        names.map(|name| curves.clone().find(|(id, _)| id == name).unwrap().1)
    };
    let [parameter, part] = ["Parameter", "PartOpacity"];
    assert_eq!(targets(&[]), [part, part, parameter]);
    assert_eq!(targets(&["ParamPartyHat"]), [parameter, part, parameter]);
}

#[test]
fn the_clip_of_the_same_name_tells_the_frame_rate_and_whether_the_motion_repeats() {
    let curves = [curve("ParamAngleX", &RISE)];
    let motion = || fade_motion(1, "misc_tear01.fade", 1.0, &curves);
    // Some motions have no clip. Those of other names say nothing about them.
    assert_eq!(playback(&motion3(&[motion()])), (30.0, true));
    let others = [
        motion(),
        animation_clip(2, "misc_tear02", 60.0, false),
        text_asset(3, "misc_tear01", b"no clip"),
    ];
    assert_eq!(playback(&motion3(&others)), (30.0, true));
    // One in the same container goes before others.
    let near = |container: &[i64]| {
        playback(&motion3(&[
            motion(),
            animation_clip(2, "misc_tear01", 60.0, true),
            animation_clip(3, "misc_tear01", 24.0, false),
            asset_bundle(4, "Assets/model.prefab", container),
        ]))
    };
    assert_eq!(near(&[1, 3]), (24.0, false));
    assert_eq!(near(&[1, 2]), (60.0, true));
    assert_eq!(near(&[1]), (60.0, true));
}

#[test]
fn a_clip_without_a_usable_frame_rate_is_an_error() {
    let curves = [curve("ParamAngleX", &RISE)];
    for fps in [0.0, -1.0, f32::NAN, HOLD] {
        let bundle = open(&synthetic_described_objects(&[
            fade_motion(1, "a.fade", 1.0, &curves),
            animation_clip(2, "a", fps, true),
        ]));
        let result = Motions::default().motion3(object(&bundle, 1), LIMIT);
        assert_eq!(
            message(result),
            "the AnimationClip of a motion has no valid frame rate or loop flag"
        );
    }
}

#[test]
fn objects_that_are_no_fade_motion_give_no_file() {
    let bundle = open(&synthetic_described_objects(&[
        // Animations of the interface and of 3D models are clips without a fade motion.
        animation_clip(1, "Button_In", 60.0, false),
        mono_behaviour(2, "motion list", vec![("MotionInstanceIds", Value::Int(0))]),
        mono_behaviour(3, "a.fade", vec![("MotionLength", Value::Float(1.0))]),
        model(4, "model", &moc(&[], &[])),
        text_asset(5, "a.fade", b"text"),
    ]));
    let mut motions = Motions::default();
    for path_id in 1..=5 {
        let motion = motions.motion3(object(&bundle, path_id), LIMIT);
        assert!(motion.unwrap().is_none(), "{path_id}");
    }
    // An object that is no MonoBehaviour is not even looked at, so it needs no type tree.
    let texture = open(&synthetic_texture().0);
    let motion = motions.motion3(object(&texture, 7), LIMIT);
    assert!(motion.unwrap().is_none());
}

/// The fields are exported as before, and both files obey the limit.
#[test]
fn the_fields_of_a_motion_stay_and_the_size_is_limited() {
    let curves = [curve("ParamAngleX", &RISE), curve("ParamAngleY", &RISE)];
    let bundle = open(&synthetic_described_objects(&[fade_motion(
        1, "a.fade", 1.0, &curves,
    )]));
    let object = object(&bundle, 1);
    let (fields, extension, kind) = decode(object, LIMIT).unwrap();
    assert_eq!((extension, kind), ("json", "typetree_json"));
    let fields: sonic_rs::Value = sonic_rs::from_slice(&fields).unwrap();
    assert!(fields.get("ParameterCurves").is_some());
    let mut motions = Motions::default();
    let motion = motions.motion3(object, LIMIT).unwrap().unwrap();
    let size = motion.len() as u64;
    assert_eq!(motions.motion3(object, size).unwrap().unwrap(), motion);
    for limit in [size - 1, size - 2, size / 2, 0] {
        let result = motions.motion3(object, limit);
        assert!(matches!(result, Err(UnityError::Size)), "{limit}");
    }
}
