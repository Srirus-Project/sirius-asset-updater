//! Ctrl-C while `export` and `publish` are at work: they stop what they started and end with 130.
#![cfg(unix)]
mod golden_support;

use golden_support::{export_tree, program::Sandbox};
use sirius_asset_testkit::{
    s3::{Fault, ACCESS_KEY, S3, SECRET_KEY},
    script, wait,
};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(60);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupted_export_ends_its_ffmpeg_and_is_never_complete() {
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    // Answers the check of the program at the start and then never finishes a conversion.
    script::write(
        &sandbox.path("ffmpeg"),
        "[ \"$1\" = -version ] && exit 0\necho $$ > ffmpeg.new; mv ffmpeg.new ffmpeg.pid; exec sleep 600",
    );
    sandbox.write(
        "export.yaml",
        "input: download\noutput: export\nretain_outputs: true\nconcurrency: 1\nffmpeg: ./ffmpeg\n\
         cri_key_env: GOLDEN_CRI_KEY\naudio: flac\n\
         paths: [cri_assets_cri/sound/voice_00000000000000000000000000000001]\n",
    );
    let running = sandbox.start(&["export", "export.yaml"]);
    let started = || async { std::fs::read_to_string(sandbox.path("ffmpeg.pid")).ok() };
    let ffmpeg = wait::until(LIMIT, started).await;
    running.signal("INT");
    let finished = running.wait();
    assert_eq!(finished.code, Some(130), "{}", finished.stderr);
    assert!(finished.stderr.contains("operation cancelled"));
    assert_eq!(finished.stdout, "");
    assert!(sandbox
        .read("export/summary.json")
        .contains("\"complete\": false"));
    let alive = std::process::Command::new("sh")
        .args(["-c", "kill -0 \"$0\" 2>/dev/null", ffmpeg.trim()])
        .status();
    assert!(!alive.unwrap().success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupted_publication_is_never_complete() {
    let s3 = S3::start().await;
    s3.set_fault(Fault::LaterWritesHeld);
    let mut sandbox = Sandbox::new();
    sandbox.set("GOLDEN_S3_ID", ACCESS_KEY);
    sandbox.set("GOLDEN_S3_SECRET", SECRET_KEY);
    export_tree::write(&sandbox, "stable/release-1.json", "export");
    sandbox.write(
        "publish.yaml",
        format!(
            "input: export\nregion: jp\nstorage:\n\
             \x20 concurrency: 1\n\
             \x20 providers:\n\
             \x20   - name: s3\n\
             \x20     backend: {{type: s3, endpoint: \"{}\", bucket: assets, region: auto, \
             access_key_id_env: GOLDEN_S3_ID, secret_access_key_env: GOLDEN_S3_SECRET}}\n",
            s3.endpoint()
        ),
    );
    let running = sandbox.start(&["publish", "publish.yaml"]);
    let writes = || async {
        let requests = s3.requests();
        let writes = requests.iter().filter(|request| request.method == "PUT");
        (writes.count() == 2).then_some(())
    };
    wait::until(LIMIT, writes).await;
    running.signal("INT");
    let finished = running.wait();
    assert_eq!(finished.code, Some(130), "{}", finished.stderr);
    assert!(finished.stderr.contains("operation cancelled"));
    assert_eq!(finished.stdout, "");
    let requests = s3.requests();
    assert!(!requests
        .iter()
        .any(|request| request.path.ends_with("complete.json")));
}
