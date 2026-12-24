//! Whole conversions of synthetic input.
mod audio;
mod control;
mod frame_types;
mod input;
mod quality;
mod video;

use super::*;
use rsmpeg::ffi::AVRational;

/// A minimal 16-bit PCM WAV, synthesised so these need no fixture and run
/// wherever FFmpeg 7 is -- CI included.
fn sine_wav(seconds: f32, sample_rate: u32, channels: u16) -> Vec<u8> {
    let frames = (seconds * sample_rate as f32) as u32;
    let data_len = frames * u32::from(channels) * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * u32::from(channels) * 2).to_le_bytes());
    wav.extend_from_slice(&(channels * 2).to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for frame in 0..frames {
        let t = frame as f32 / sample_rate as f32;
        let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
        for _ in 0..channels {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
    }
    wav
}

/// The bytes as a file, because the product hands files to the libraries.
fn wav_to_flac(wav: &[u8], output: &Path) -> Result<(), MediaError> {
    convert_wav_to_flac(&beside(output, wav), output)
}
fn wav_to_mp3(wav: &[u8], output: &Path) -> Result<(), MediaError> {
    convert_wav_to_mp3(&beside(output, wav), output)
}
fn beside(output: &Path, wav: &[u8]) -> std::path::PathBuf {
    let input = output.with_extension("source.wav");
    std::fs::write(&input, wav).unwrap();
    input
}

/// A raw MPEG-2 stream without a container, so the frame rate comes from the caller.
fn m2v_to_mp4(input: &Path, output: &Path, frame_rate: AVRational) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe {
        transcode_file_to_file(
            input,
            Some("mpegvideo"),
            output,
            OutputCodec::H264 { crf: 18 },
            Some(frame_rate),
        )
    }
}
