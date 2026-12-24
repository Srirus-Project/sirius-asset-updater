use super::super::error::path_cstring;
use super::super::*;
use super::wav_to_mp3;

/// Input that is not audio must come back as an error, not a panic and not
/// a truncated file. This path is all `unsafe`; a wrong turn is a crash in
/// production rather than a failed job.
#[test]
fn garbage_input_is_rejected_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("nope.mp3");

    let error = wav_to_mp3(b"this is not a wav file at all", &out).unwrap_err();

    assert!(!error.to_string().is_empty());
    assert!(!out.exists(), "a failed conversion must not leave a file");
}

#[test]
fn local_input_cannot_open_playlist_network_urls() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("playlist.m3u8");
    std::fs::write(
        &input,
        format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10,\nhttp://{}/media.ts\n#EXT-X-ENDLIST\n",
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    let result = controlled(
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        std::time::Instant::now() + std::time::Duration::from_secs(2),
        || convert_video_to_mp4(&input, 18, &dir.path().join("out.mp4")),
    );
    assert!(result.is_err());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(path_cstring(Path::new("https://example.invalid/media.wav")).is_err());
    assert!(path_cstring(Path::new("relative.wav")).is_err());
}
