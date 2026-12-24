//! FFmpeg argument lists, one function per command.
use std::{ffi::OsString, path::Path};

/// Stream-copy mux of a USM's elementary streams into Matroska. `+bitexact` keeps the muxer from
/// writing the current date and a random segment UID, so the same streams always give the same
/// file (stable-layout publications compare bytes).
pub(crate) fn mkv_mux(
    video: &Path,
    audio: Option<&Path>,
    frame_rate: Option<(i32, i32)>,
    movie: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "-fflags".into(),
        "+genpts+bitexact".into(),
        "-protocol_whitelist".into(),
        "file,pipe".into(),
    ];
    if let Some((num, den)) = frame_rate {
        args.extend(["-r".into(), format!("{num}/{den}").into()]);
    }
    args.extend(["-i".into(), video.as_os_str().to_owned()]);
    if let Some(audio) = audio {
        args.extend([
            "-i".into(),
            audio.as_os_str().to_owned(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
        ]);
    } else {
        args.extend(["-map".into(), "0:v:0".into()]);
    }
    args.extend([
        "-c".into(),
        "copy".into(),
        "-flags".into(),
        "+bitexact".into(),
        "-fflags".into(),
        "+bitexact".into(),
        movie.as_os_str().to_owned(),
    ]);
    args
}

pub(crate) fn flac(wav: &Path, target: &Path) -> Vec<OsString> {
    vec![
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-i".into(),
        wav.into(),
        "-map".into(),
        "0:a:0".into(),
        "-c:a".into(),
        "flac".into(),
        "-compression_level".into(),
        "12".into(),
        target.into(),
    ]
}

pub(crate) fn mp3(wav: &Path, bitrate: &str, target: &Path) -> Vec<OsString> {
    vec![
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-i".into(),
        wav.into(),
        "-map".into(),
        "0:a:0".into(),
        "-c:a".into(),
        "libmp3lame".into(),
        "-b:a".into(),
        bitrate.into(),
        target.into(),
    ]
}

/// `crf` is the constant rate factor of x264: 1 for the best quality to 51 for the smallest file.
pub(crate) fn mp4(movie: &Path, crf: u8, target: &Path) -> Vec<OsString> {
    vec![
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-i".into(),
        movie.into(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0?".into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "medium".into(),
        "-crf".into(),
        crf.to_string().into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-threads".into(),
        "2".into(),
        "-fps_mode".into(),
        "passthrough".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "192k".into(),
        "-movflags".into(),
        "+faststart".into(),
        target.into(),
    ]
}

/// Decodes the first audio stream over an existing file. `strict` stops at the first decode error.
pub(crate) fn decode_pcm(source: &Path, strict: bool, target: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-y".into()];
    if strict {
        args.push("-xerror".into());
    }
    args.extend([
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-i".into(),
        source.into(),
        "-map".into(),
        "0:a:0".into(),
        "-c:a".into(),
        "pcm_s16le".into(),
        target.into(),
    ]);
    args
}

/// Decodes ADX and cuts the padding of its last block.
pub(crate) fn decode_adx(source: &Path, samples: u32, target: &Path) -> Vec<OsString> {
    vec![
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-err_detect".into(),
        "explode".into(),
        "-i".into(),
        source.into(),
        "-map".into(),
        "0:a:0".into(),
        "-af".into(),
        format!("atrim=end_sample={samples}").into(),
        "-c:a".into(),
        "pcm_s16le".into(),
        target.into(),
    ]
}

/// Decodes every stream without writing it, and reports the progress to a file when one is given.
pub(crate) fn decode_only(source: &Path, progress: Option<&Path>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "-xerror".into(),
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-threads".into(),
        "2".into(),
        "-i".into(),
        source.into(),
        "-map".into(),
        "0".into(),
    ];
    if let Some(progress) = progress {
        args.extend(["-progress".into(), progress.into()]);
    }
    args.extend(["-f".into(), "null".into(), "-".into()]);
    args
}

#[cfg(test)]
mod tests;
