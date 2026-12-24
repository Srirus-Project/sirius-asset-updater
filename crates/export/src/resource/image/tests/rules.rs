//! Rules that choose the formats by the container of a picture.
use super::*;
use crate::tests::counting_ffmpeg;
use sirius_asset_journal::options::ImageRules;
use sirius_asset_testkit::unity::pictures::{synthetic_pictures, PICTURES};
use std::collections::BTreeSet;

/// The files that these rules make of the pictures in these containers.
fn files(containers: &[(&str, i64)], rules: &str) -> BTreeSet<String> {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("input");
    fs::create_dir_all(input.join("assets")).unwrap();
    let file = synthetic_pictures(containers);
    fs::write(input.join("assets/pictures.bundle"), &file).unwrap();
    let asset = AssetReceipt {
        relative_path: "pictures.bundle".into(),
        provider: Provider::UnityBundle,
        bytes: file.len() as u64,
        downloaded_sha256: sha256(&file),
        stored_sha256: sha256(&file),
        decrypted: false,
    };
    let mut export = exporter(root.path());
    export.config.retain_outputs = true;
    // It accepts every file; the tests with a real FFmpeg check the formats themselves.
    export.config.ffmpeg = counting_ffmpeg(root.path(), "echo 1");
    export.config.selection.unity_class_ids = vec![28, 187, 213];
    let rules: Vec<_> = yaml_serde::from_str(rules).unwrap();
    export.rules.images = ImageRules::new(&rules).unwrap();
    let out = root.path().join("out");
    fs::create_dir(&out).unwrap();
    let report = export
        .process_resource(&input, &out, &asset, 0, 0, None)
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    for output in &report.outputs {
        assert!(out.join("00000").join(&output.path).is_file());
        let extension = output.path.rsplit('.').next().unwrap();
        assert_eq!(output.kind, format!("image_{extension}"));
    }
    report.outputs.into_iter().map(|o| o.path).collect()
}

#[test]
fn a_texture_a_sprite_and_every_layer_of_an_array_follow_the_first_rule() {
    let [texture, sprite, array] = PICTURES;
    let containers = [
        ("Assets/AddressableResources/Card/Thumbnail/a.png", texture),
        ("Assets/AddressableResources/Card/Icon/a.png", sprite),
        ("Assets/AddressableResources/Card/Layers.asset", array),
    ];
    let expected = |names: [&str; 4]| names.map(str::to_owned).into();
    let all_png = expected([
        "0_7.png",
        "0_51.png",
        "0_41_layer_0000.png",
        "0_41_layer_0001.png",
    ]);
    assert_eq!(files(&containers, "[]"), all_png);
    assert_eq!(
        files(
            &containers,
            "[{pattern: /Card/Layers$, image: {format: tga}}, \
              {pattern: /Icon/, image: {format: bmp}}, \
              {pattern: /Card/, image: {format: webp}}]"
        ),
        expected([
            "0_7.webp",
            "0_51.bmp",
            "0_41_layer_0000.tga",
            "0_41_layer_0001.tga",
        ])
    );
    // Paths of published files are lowercase and have no such prefix, so they name no container.
    let published = "[{pattern: ^card/, image: {format: webp}}]";
    assert_eq!(files(&containers, published), all_png);
    let several = "[{pattern: /Icon/, image: [{format: webp}, {format: png}]}]";
    let two = files(&containers, several);
    assert_eq!(two.len(), 5);
    assert!(two.contains("0_51.png") && two.contains("0_51.webp"));
}

#[test]
fn a_picture_in_no_container_has_the_default_format() {
    let [texture, ..] = PICTURES;
    let rules = "[{pattern: '.*', image: {format: webp}}]";
    assert_eq!(
        files(&[("Assets/a.png", texture)], rules),
        [
            "0_7.webp",
            "0_51.png",
            "0_41_layer_0000.png",
            "0_41_layer_0001.png"
        ]
        .map(str::to_owned)
        .into()
    );
}
