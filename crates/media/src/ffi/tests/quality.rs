//! The configured quality reaches x264, on the path of a movie as it is used by an export.
use super::super::*;
use super::frame_types::{write_mpeg2, Source};

#[test]
fn the_constant_rate_factor_is_the_one_of_the_caller() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    write_mpeg2(&source, Source::IntraOnly, 12);
    let mut sizes = vec![];
    for crf in [1, 18, 51] {
        let output = dir.path().join(format!("{crf}.mp4"));
        convert_video_to_mp4(&source, crf, &output).unwrap();
        let movie = std::fs::read(output).unwrap();
        // x264 writes its settings into the stream.
        let setting = format!(" crf={crf}.0 ");
        assert!(movie
            .windows(setting.len())
            .any(|text| text == setting.as_bytes()));
        sizes.push(movie.len());
    }
    assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
}
