//! Content types of published objects.

/// `Content-Type` for an object key, from its extension (served as-is by S3 website endpoints).
pub(crate) fn content_type(key: &str) -> &'static str {
    let name = key.rsplit('/').next().unwrap_or(key).to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |x| x.1);
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "json" => "application/json",
        "jsonl" => "application/x-ndjson",
        "txt" | "shader" | "obj" | "csv" => "text/plain; charset=utf-8",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "m2v" => "video/mpeg",
        "ivf" => "video/x-ivf",
        "webm" => "video/webm",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}
