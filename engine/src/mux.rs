//! Combining the two halves of a video: `ffmpeg -c copy`.
//!
//! A page that offers 1080p as a video-only stream plus a separate audio stream
//! gives you two files. Every download manager that "does video" hides that by
//! running ffmpeg over the pair, and so does this — with two differences that
//! matter here:
//!
//! * **ffmpeg is not bundled.** `yt-dlp` is not bundled either, for the same
//!   reason: a 70 MB binary per platform, updated on someone else's schedule,
//!   with its own licence. When it is missing, `find` returns `None` and the
//!   caller shows a sentence instead of pretending.
//! * **No `PATH` search.** The candidates are an environment override, the data
//!   directory, and a fixed list of install locations. A video URL decides what
//!   gets executed next, so "whatever `PATH` resolves to" is not good enough
//!   (B-01).
//!
//! The copy is a remux: no re-encode, no quality loss, `-c copy`. The only
//! decision it makes is the container, which is the video's own extension unless
//! the caller names one — mp4 for H.264/AAC, mkv when the audio is Opus.

use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Where a bundled-or-installed ffmpeg would be, in the order they are tried.
pub fn candidates() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();

    if let Ok(over) = std::env::var("GETWORT_FFMPEG") {
        let path = PathBuf::from(over);
        if path.is_file() {
            out.push(path);
        }
    }

    // Next to the engine: a portable build keeps its tools in one folder.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["ffmpeg.exe", "ffmpeg"] {
                out.push(dir.join(name));
                out.push(dir.join("bin").join(name));
            }
        }
    }

    let data = crate::config::data_dir();
    for name in ["ffmpeg.exe", "ffmpeg"] {
        out.push(data.join("bin").join(name));
    }

    #[cfg(target_os = "linux")]
    {
        for path in [
            "/usr/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/opt/ffmpeg/bin/ffmpeg",
            "/snap/bin/ffmpeg",
        ] {
            out.push(PathBuf::from(path));
        }
    }
    #[cfg(target_os = "macos")]
    {
        for path in [
            "/opt/homebrew/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/usr/bin/ffmpeg",
        ] {
            out.push(PathBuf::from(path));
        }
    }
    #[cfg(target_os = "windows")]
    {
        for path in [
            "C:\\ffmpeg\\bin\\ffmpeg.exe",
            "C:\\Program Files\\ffmpeg\\bin\\ffmpeg.exe",
        ] {
            out.push(PathBuf::from(path));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local);
            out.push(base.join("Programs/ffmpeg/bin/ffmpeg.exe"));
            out.push(base.join("GetWort/bin/ffmpeg.exe"));
        }
    }

    out
}

/// The first ffmpeg that is actually a file.
pub fn find() -> Option<PathBuf> {
    candidates().into_iter().find(|path| path.is_file())
}

/// The container a pair should land in.
///
/// `-c copy` does not transcode, so the container has to be able to hold the
/// codecs. Opus in mp4 is technically possible and practically a nuisance, so an
/// Opus audio track means matroska; everything else keeps one extension.
pub fn container(video: &Path, audio: &Path, asked: Option<&str>) -> String {
    if let Some(name) = asked {
        let name = name.trim().trim_start_matches('.').to_ascii_lowercase();
        if !name.is_empty() {
            return name;
        }
    }
    let audio_ext = audio
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(audio_ext.as_str(), "opus" | "ogg" | "weba") {
        return "mkv".to_string();
    }
    let video_ext = video
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(video_ext.as_str(), "mp4" | "m4v" | "webm" | "mkv" | "mov") {
        // webm cannot hold most audio codecs; mkv can hold everything.
        if video_ext == "webm" {
            return "mkv".to_string();
        }
        return video_ext;
    }
    "mkv".to_string()
}

/// The argument list, without the binary. Pure so it can be tested.
pub fn args(video: &Path, audio: &Path, out: &Path) -> Vec<String> {
    vec![
        "-nostdin".to_string(),
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
        "-i".to_string(),
        video.to_string_lossy().to_string(),
        "-i".to_string(),
        audio.to_string_lossy().to_string(),
        // No re-encode: the bytes that were downloaded are the bytes that land.
        "-c".to_string(),
        "copy".to_string(),
        // Put the index at the front so a browser or a player can start before
        // the file is fully read. Harmless for matroska.
        "-movflags".to_string(),
        "+faststart".to_string(),
        "-map".to_string(),
        "0:v:0".to_string(),
        "-map".to_string(),
        "1:a:0".to_string(),
        out.to_string_lossy().to_string(),
    ]
}

/// Remux `video` + `audio` into `out`. `Err` carries ffmpeg's own last words.
pub fn run(binary: &Path, video: &Path, audio: &Path, out: &Path) -> anyhow::Result<()> {
    if !video.is_file() {
        anyhow::bail!("{} is not there", video.display());
    }
    if !audio.is_file() {
        anyhow::bail!("{} is not there", audio.display());
    }
    if out.exists() {
        // `-y` overwrites, but an output that is a directory is a mistake worth
        // naming rather than letting ffmpeg fail on it.
        if out.is_dir() {
            anyhow::bail!("{} is a folder, not a file name", out.display());
        }
    }
    let output = std::process::Command::new(binary)
        .args(args(video, audio, out))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| anyhow::anyhow!("could not start {}: {error}", binary.display()))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let tail: String = text
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        anyhow::bail!(
            "ffmpeg refused to combine them ({}): {}",
            output.status,
            if tail.is_empty() { "no message" } else { &tail }
        );
    }
    if !out.is_file() {
        anyhow::bail!("ffmpeg reported success but {} is not there", out.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_never_re_encode() {
        let args = args(
            Path::new("/d/video.mp4"),
            Path::new("/d/audio.m4a"),
            Path::new("/d/out.mp4"),
        );
        // `-c copy` is the whole promise: the downloaded bytes are what lands.
        let copy = args.iter().position(|value| value == "-c").unwrap();
        assert_eq!(args[copy + 1], "copy");
        assert!(!args.iter().any(|value| value.contains("libx264")));
        // first input is the video, second is the audio, output is last
        let first_input = args.iter().position(|value| value == "-i").unwrap();
        assert_eq!(args[first_input + 1], "/d/video.mp4");
        let second_input = args[first_input + 1..]
            .iter()
            .position(|value| value == "-i")
            .map(|index| index + first_input + 1)
            .unwrap();
        assert_eq!(args[second_input + 1], "/d/audio.m4a");
        assert_eq!(args.last().unwrap(), "/d/out.mp4");
        assert!(args.contains(&"0:v:0".to_string()));
        assert!(args.contains(&"1:a:0".to_string()));
    }

    #[test]
    fn opus_audio_means_matroska() {
        // Opus in mp4 is legal and a nuisance: matroska is the honest container.
        assert_eq!(
            container(Path::new("v.mp4"), Path::new("a.opus"), None),
            "mkv"
        );
        assert_eq!(
            container(Path::new("v.webm"), Path::new("a.webm"), None),
            "mkv"
        );
        assert_eq!(
            container(Path::new("v.mp4"), Path::new("a.m4a"), None),
            "mp4"
        );
        // A caller that names one gets it, with or without the dot.
        assert_eq!(
            container(Path::new("v.mp4"), Path::new("a.opus"), Some(".MP4")),
            "mp4"
        );
    }

    #[test]
    fn a_candidate_list_is_a_list_not_a_path_search() {
        // No entry is a bare name: every one is an absolute path, so nothing can
        // be picked up from the current directory.
        for candidate in candidates() {
            assert!(
                candidate.is_absolute(),
                "{} is not absolute",
                candidate.display()
            );
        }
    }
}
