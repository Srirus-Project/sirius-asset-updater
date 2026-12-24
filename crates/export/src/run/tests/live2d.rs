//! Motion files in a whole export.
use super::*;
use sirius_asset_testkit::unity::{
    described::synthetic_described_objects,
    live2d::{fade_motion, FadeCurve},
};

#[tokio::test]
async fn motion_files_are_an_option_of_the_summary_the_cache_and_the_verification() {
    let root = tempfile::tempdir().unwrap();
    let curves = [FadeCurve {
        id: "ParamAngleX",
        fades: [-1.0; 2],
        keys: &[[0.0, 0.0, 0.0, 1.0], [2.0, 2.0, 1.0, 0.0]],
    }];
    let bundle = synthetic_described_objects(&[fade_motion(1, "a.fade", 2.0, &curves)]);
    let input = publication::complete(
        &root.path().join("downloads"),
        &[("model.bundle", UNITY_PROVIDER, &bundle)],
    );
    for (name, motion3, files, hits) in [
        ("without", false, 1, 0),
        ("with", true, 2, 0),
        ("with again", true, 2, 1),
        ("without again", false, 1, 1),
    ] {
        let output = root.path().join(name);
        let summary = export_cached(root.path(), input.clone(), &output, |config| {
            config.live2d.motion3 = motion3;
        });
        assert!(summary.complete && summary.full_export);
        assert_eq!((summary.output_files, summary.cache_hits), (files, hits));
        assert_eq!(summary.live2d.motion3, motion3);
        assert_eq!(output.join("00000/0_1.motion3.json").is_file(), motion3);
        let text = fs::read_to_string(output.join("summary.json")).unwrap();
        assert_eq!(text.contains("live2d"), motion3);
        verify(&output, Region::Jp).await.unwrap();
    }
}
