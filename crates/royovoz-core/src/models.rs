use anyhow::{Context, Result};
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

pub const ASR_MODEL_FILE: &str = "en-es-it-pt.tzf";
pub const VAD_MODEL_FILE: &str = "silero_vad.onnx";
pub const PARA_MODEL_FILE: &str = "tinypar.tpar";

const HF_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models";

#[derive(Debug, Clone)]
pub struct ModelStatus {
    pub dir: PathBuf,
    pub asr_present: bool,
    pub asr_bytes: u64,
    pub vad_present: bool,
    pub vad_bytes: u64,
    pub para_present: bool,
    pub para_bytes: u64,
}

impl ModelStatus {
    pub fn ready(&self) -> bool {
        self.asr_present && self.vad_present
    }

    pub fn total_bytes(&self) -> u64 {
        self.asr_bytes + self.vad_bytes + self.para_bytes
    }
}

#[derive(Debug, Clone)]
pub struct ModelManager {
    dir: PathBuf,
}

impl ModelManager {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn asr_path(&self) -> PathBuf {
        self.dir.join(ASR_MODEL_FILE)
    }

    pub fn vad_path(&self) -> PathBuf {
        self.dir.join(VAD_MODEL_FILE)
    }

    pub fn para_path(&self) -> PathBuf {
        self.dir.join(PARA_MODEL_FILE)
    }

    pub fn status(&self) -> ModelStatus {
        let meta = |p: PathBuf| {
            fs::metadata(&p)
                .map(|m| (m.len() > 1024, m.len()))
                .unwrap_or((false, 0))
        };
        let (asr_present, asr_bytes) = meta(self.asr_path());
        let (vad_present, vad_bytes) = meta(self.vad_path());
        let (para_present, para_bytes) = meta(self.para_path());
        ModelStatus {
            dir: self.dir.clone(),
            asr_present,
            asr_bytes,
            vad_present,
            vad_bytes,
            para_present,
            para_bytes,
        }
    }

    /// Downloads and decompresses all missing TinyASR models from HuggingFace.
    /// Reports `(file_label, bytes_downloaded, total_bytes_optional)` via `on_progress`.
    pub fn download_missing(&self, mut on_progress: impl FnMut(&str, u64, Option<u64>)) -> Result<()> {
        fs::create_dir_all(&self.dir)
            .with_context(|| format!("creating models directory {}", self.dir.display()))?;

        let items = [
            (ASR_MODEL_FILE, "en-es-it-pt.tzf.gz"),
            (VAD_MODEL_FILE, "silero_vad.onnx.gz"),
            (PARA_MODEL_FILE, "tinypar.tpar.gz"),
        ];

        for (target_name, gz_name) in items {
            let target = self.dir.join(target_name);
            if fs::metadata(&target).map(|m| m.len() > 1024).unwrap_or(false) {
                continue;
            }
            let url = format!("{HF_BASE}/{gz_name}");
            download_and_gunzip(&url, &target, target_name, &mut on_progress)?;
        }
        Ok(())
    }
}

fn download_and_gunzip(
    url: &str,
    target: &Path,
    label: &str,
    on_progress: &mut impl FnMut(&str, u64, Option<u64>),
) -> Result<()> {
    let response = ureq::get(url)
        .call()
        .with_context(|| format!("downloading {url}"))?;

    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let tmp_gz = target.with_extension("gz.part");
    let mut reader = response.into_body().into_reader();
    let mut file = BufWriter::new(
        File::create(&tmp_gz).with_context(|| format!("creating {}", tmp_gz.display()))?,
    );

    let mut buf = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        downloaded += n as u64;
        on_progress(label, downloaded, total);
    }
    file.flush()?;
    drop(file);

    // Decompress `.gz.part` into `.part`, then atomically rename into place.
    let tmp_out = target.with_extension("part");
    let gz_file = File::open(&tmp_gz)?;
    let mut decoder = GzDecoder::new(gz_file);
    let mut out_file = BufWriter::new(File::create(&tmp_out)?);
    io::copy(&mut decoder, &mut out_file)?;
    out_file.flush()?;
    drop(out_file);

    let _ = fs::remove_file(&tmp_gz);
    fs::rename(&tmp_out, target)
        .with_context(|| format!("finalizing model file {}", target.display()))?;
    Ok(())
}
