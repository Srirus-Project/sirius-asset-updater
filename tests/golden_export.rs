//! Goldens of `export` and `verify-export`: summary, journal and output files.
#![cfg(unix)]
mod golden_support;

use golden_support::{program::Sandbox, transcript::Transcript};

/// Without decoding there is no key, no FFmpeg and no dependency on codec versions.
const RAW: &str = "input: download\noutput: export\nretain_outputs: true\nconcurrency: 1\n";

/// Run `export` into a new `output` directory and add everything it left behind.
fn export(sandbox: &Sandbox, golden: &mut Transcript, title: &str, output: &str, config: &str) {
    let config = config.replace("output: export", &format!("output: {output}"));
    sandbox.write("export.yaml", config);
    golden.section(title, "");
    let finished = sandbox.run(&["export", "export.yaml"]);
    golden.command(&finished);
    if !finished.stdout.is_empty() {
        let summary = sandbox.read(&format!("{output}/summary.json"));
        assert_eq!(finished.stdout, format!("{summary}\n"));
    }
    if sandbox.path(output).is_dir() {
        golden.tree(output, &[]);
    }
    let journal = format!("{output}/resources.jsonl");
    if sandbox.path(&journal).is_file() {
        golden.file(&journal);
        golden.command(&sandbox.run(&["verify-export", output, "jp"]));
    }
}

#[test]
fn raw_export_copies_verified_bundles() {
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    let mut golden = sandbox.transcript();
    let mut run = |title: &str, output: &str, config: &str| {
        export(&sandbox, &mut golden, title, output, config);
    };
    let all = format!("{RAW}raw_bundles: {{mode: only}}\n");
    run("every bundle", "all", &all);
    run(
        "filtered, other prefix",
        "filtered",
        &format!(
            "{RAW}raw_bundles: {{mode: only, include: ['^bundles/'], exclude: ['clip'], output_prefix: kept/raw}}\n"
        ),
    );
    run(
        "selected paths",
        "paths",
        &format!("{all}paths: [plain/opaque.bundle, bundles/typed.bundle]\n"),
    );
    run(
        "outputs not retained",
        "dropped",
        &all.replace("retain_outputs: true", "retain_outputs: false"),
    );
    let cached = format!("{all}cache_directory: cache\n");
    run("with an empty cache", "cold", &cached);
    run("with a filled cache", "warm", &cached);
    golden.check("export/raw");
}

#[test]
fn failed_resources_and_invalid_configurations_are_reported() {
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    let mut golden = sandbox.transcript();
    let mut run = |title: &str, output: &str, config: &str| {
        export(&sandbox, &mut golden, title, output, config);
    };
    let all = format!("{RAW}raw_bundles: {{mode: only}}\n");
    run(
        "resources above the output limit",
        "limited",
        &format!("{all}max_resource_output_bytes: 300\n"),
    );
    run("existing output directory", "limited", &all);
    run("output inside the input", "download/export", &all);
    run("no decoder settings", "undecoded", RAW);
    run("unknown key", "unknown", &format!("{all}unknown: true\n"));
    run(
        "nothing selected",
        "empty",
        &all.replace("only", "only, include: ['^absent/']"),
    );
    run(
        "unknown path",
        "absent",
        &format!("{all}paths: [absent.bundle]\n"),
    );
    let decoded = format!("{RAW}ffmpeg: absent-ffmpeg\ncri_key_env: ");
    run("missing key", "key", &format!("{decoded}GOLDEN_ABSENT\n"));
    run(
        "missing FFmpeg",
        "ffmpeg",
        &format!("{decoded}GOLDEN_CRI_KEY\n"),
    );
    golden.check("export/failures");
}

#[test]
fn verify_export_checks_region_files_and_listing() {
    let sandbox = Sandbox::new();
    golden_support::export_tree::write(&sandbox, "stable/release-1.json", "export");
    let mut golden = sandbox.transcript();
    let mut verify = |title: &str, region: &str| {
        golden.section(title, "");
        golden.command(&sandbox.run(&["verify-export", "export", region]));
    };
    verify("complete export", "jp");
    verify("other region", "hk");
    verify("deprecated region alias", "tw");
    sandbox.write("export/00000/extra.bin", "unlisted");
    verify("unlisted file", "jp");
    std::fs::remove_file(sandbox.path("export/00000/extra.bin")).unwrap();
    let mut wav = std::fs::read(sandbox.path("export/00001/00000.wav")).unwrap();
    wav[0] ^= 1;
    sandbox.write("export/00001/00000.wav", wav);
    verify("one changed byte", "jp");
    golden.check("export/verify");
}

fn decoded(sandbox: &Sandbox, formats: &str) -> String {
    sandbox.copy("download", "download");
    let ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap();
    format!(
        "{RAW}ffmpeg: {ffmpeg}\ncri_key_env: GOLDEN_CRI_KEY\n\
         paths:\n\
         \x20 - bundles/array.bundle\n\
         \x20 - bundles/clip.bundle\n\
         \x20 - bundles/texture.bundle\n\
         \x20 - bundles/typed.bundle\n\
         \x20 - cri_assets_cri/movie/opening_00000000000000000000000000000002\n\
         \x20 - cri_assets_cri/sound/voice_00000000000000000000000000000001\n\
         {formats}"
    )
}

/// Files that the program's own decoders write: their bytes do not depend on FFmpeg.
#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for a decoding export"]
fn decoded_export_writes_the_recorded_files() {
    let sandbox = Sandbox::new();
    let config = decoded(&sandbox, "image: [{format: png}, {format: webp}]\n");
    let mut golden = sandbox.transcript();
    let mut run = |title: &str, output: &str, config: &str| {
        export(&sandbox, &mut golden, title, output, config);
    };
    let source = format!("{config}video: source\n");
    run("native decoders", "native", &source);
    run(
        "raw objects and containers",
        "raw",
        &format!(
            "{source}read_kinds: {{default: object_raw}}\ncri: {{acb: preserve, usm: preserve}}\n"
        ),
    );
    run(
        "one Unity class",
        "selected",
        &format!("{source}selection: {{providers: [unity], unity_class_ids: [28]}}\n").replace(
            "  - cri_assets_cri/movie/opening_00000000000000000000000000000002\n  - cri_assets_cri/sound/voice_00000000000000000000000000000001\n",
            "",
        ),
    );
    golden.check("export/decoded");
}

/// Files that FFmpeg encodes: their bytes change with its version, so only names and kinds are
/// recorded. The program itself checks sample and frame counts before it accepts them.
#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for encoded audio and video"]
fn encoded_export_writes_the_recorded_names() {
    let sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    for (title, formats) in [
        (
            "every format",
            "audio: [wav, flac, mp3]\nvideo: mkv_and_mp4\n",
        ),
        ("FLAC and Matroska", "audio: flac\nvideo: mkv\n"),
    ] {
        sandbox.write("export.yaml", decoded(&sandbox, formats));
        let finished = sandbox.run(&["export", "export.yaml"]);
        assert_eq!(finished.code, Some(0), "{}", finished.stderr);
        golden.section(
            title,
            &golden_support::export_tree::names(&sandbox, "export"),
        );
        std::fs::remove_dir_all(sandbox.path("export")).unwrap();
    }
    golden.check("export/encoded");
}
