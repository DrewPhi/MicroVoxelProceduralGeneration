//! Headless frame capture. Stream native RGB to an attached encoder so
//! long shots never require a directory full of uncompressed frames.
use std::{
    io::Write,
    path::Path,
    process::{Child, Command, Stdio},
};

use super::Result;

pub struct Movie {
    encoder: Child,
    rgb: Vec<u8>,
}

impl Movie {
    pub fn open(path: &Path, width: u32, height: u32, fps: u32) -> Result<Self> {
        if width % 2 != 0 || height % 2 != 0 {
            return Err("MP4 capture requires even dimensions".into());
        }
        if path.exists() {
            return Err(format!("capture already exists: {}", path.display()).into());
        }
        if path.extension().and_then(|v| v.to_str()) != Some("mp4") {
            return Err("use a .mp4 path for --movie".into());
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let output = std::path::absolute(path)?;
        let encoder = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-n",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-s:v",
                &format!("{width}x{height}"),
                "-framerate",
                &fps.to_string(),
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-crf",
                "15",
                "-threads",
                "3",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(output)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start ffmpeg for recording: {e}"))?;
        Ok(Self {
            encoder,
            rgb: Vec::with_capacity((width * height * 3) as usize),
        })
    }

    pub fn frame(&mut self, words: &[u32]) -> Result<()> {
        self.rgb.clear();
        for p in words.chunks_exact(2) {
            if f32::from_bits(p[0]) < -1. {
                return Err("unresolved ray during capture".into());
            }
            self.rgb.extend_from_slice(&p[1].to_le_bytes()[..3]);
        }
        self.encoder
            .stdin
            .as_mut()
            .ok_or("encoder input closed")?
            .write_all(&self.rgb)?;
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        let status = self.encoder.wait()?;
        if !status.success() {
            return Err(format!("ffmpeg returned {status}").into());
        }
        Ok(())
    }
}
impl Drop for Movie {
    fn drop(&mut self) {
        // Wait also closes stdin. Reap the process on early exits.
        let _ = self.encoder.wait();
    }
}
