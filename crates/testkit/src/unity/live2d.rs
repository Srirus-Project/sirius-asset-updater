//! Objects of a Live2D model as the Cubism SDK for Unity imports them, for
//! [`synthetic_described_objects`](super::described::synthetic_described_objects). The scripts themselves are
//! in other bundles, so only the fields tell what an object is. Names and curves are synthetic.
use super::described::{mono_behaviour, Described, Value};

/// Bytes of a name in a model.
const NAME: usize = 64;

/// A model of version 4.2 with nothing but these names.
pub fn moc(parts: &[&str], parameters: &[&str]) -> Vec<u8> {
    const NAMES: u32 = 320;
    let mut bytes = vec![0; NAMES as usize];
    bytes[..5].copy_from_slice(b"MOC3\x03");
    let parameter_names = NAMES + (parts.len() * NAME) as u32;
    for (position, number) in [
        (64, 272), // counts
        (68, 296), // canvas
        (76, NAMES),
        (264, parameter_names),
        (272, parts.len() as u32),
        (292, parameters.len() as u32),
    ] {
        bytes[position..position + 4].copy_from_slice(&number.to_le_bytes());
    }
    for name in parts.iter().chain(parameters) {
        let end = bytes.len() + NAME;
        bytes.extend_from_slice(name.as_bytes());
        bytes.resize(end, 0);
    }
    bytes
}

/// The object with a model.
pub fn model<'a>(path_id: i64, name: &'a str, moc: &'a [u8]) -> Described<'a> {
    mono_behaviour(path_id, name, vec![("_bytes", Value::Bytes(moc))])
}

/// Time, value, incoming and outgoing tangent.
pub type Key = [f32; 4];

pub struct FadeCurve<'a> {
    pub id: &'a str,
    /// Seconds, or negative for none.
    pub fades: [f32; 2],
    /// At least one.
    pub keys: &'a [Key],
}

/// A fade motion, usually called `<motion>.fade`, of one second for fading in and none for fading out.
pub fn fade_motion<'a>(
    path_id: i64,
    name: &'a str,
    length: f32,
    curves: &[FadeCurve<'a>],
) -> Described<'a> {
    let list = |value: &dyn Fn(&FadeCurve<'a>) -> Value<'a>| {
        Value::List(curves.iter().map(value).collect())
    };
    mono_behaviour(
        path_id,
        name,
        vec![
            ("MotionName", Value::Text("Assets/motion.motion3.json")),
            ("ModelFadeInTime", Value::Float(-1.0)),
            ("ModelFadeOutTime", Value::Float(-1.0)),
            ("FadeInTime", Value::Float(1.0)),
            ("FadeOutTime", Value::Float(-1.0)),
            ("ParameterIds", list(&|curve| Value::Text(curve.id))),
            (
                "ParameterCurves",
                list(&|curve| animation_curve(curve.keys)),
            ),
            (
                "ParameterFadeInTimes",
                list(&|curve| Value::Float(curve.fades[0])),
            ),
            (
                "ParameterFadeOutTimes",
                list(&|curve| Value::Float(curve.fades[1])),
            ),
            ("MotionLength", Value::Float(length)),
        ],
    )
}

fn animation_curve<'a>(keys: &[Key]) -> Value<'a> {
    let key = |[time, value, arriving, leaving]: &Key| {
        Value::Struct(vec![
            ("time", Value::Float(*time)),
            ("value", Value::Float(*value)),
            ("inSlope", Value::Float(*arriving)),
            ("outSlope", Value::Float(*leaving)),
            ("weightedMode", Value::Int(0)),
            ("inWeight", Value::Float(1.0 / 3.0)),
            ("outWeight", Value::Float(1.0 / 3.0)),
        ])
    };
    Value::Struct(vec![
        ("m_Curve", Value::List(keys.iter().map(key).collect())),
        ("m_PreInfinity", Value::Int(2)),
        ("m_PostInfinity", Value::Int(2)),
        ("m_RotationOrder", Value::Int(4)),
    ])
}

/// An AnimationClip (class 74) with the fields that a type tree reader needs for a motion, and the event that
/// the SDK adds to every imported motion.
pub fn animation_clip(path_id: i64, name: &str, fps: f32, repeats: bool) -> Described<'_> {
    let event = Value::Struct(vec![
        ("time", Value::Float(0.0)),
        ("functionName", Value::Text("InstanceId")),
        ("intParameter", Value::Int(-2_647_650)),
    ]);
    Described {
        class: 74,
        path_id,
        fields: vec![
            ("m_Name", Value::Text(name)),
            ("m_SampleRate", Value::Float(fps)),
            (
                "m_MuscleClip",
                Value::Struct(vec![("m_LoopTime", Value::Bool(repeats))]),
            ),
            ("m_Events", Value::List(vec![event])),
        ],
    }
}
