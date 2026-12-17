use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let input = args
        .next()
        .map(PathBuf::from)
        .context("usage: zstd-pack <input> <output> [level]")?;
    let output = args
        .next()
        .map(PathBuf::from)
        .context("usage: zstd-pack <input> <output> [level]")?;
    let level: i32 = args
        .next()
        .map(|raw| raw.parse::<i32>().context("invalid zstd compression level"))
        .transpose()?
        .unwrap_or(19);
    if !(-7..=22).contains(&level) {
        bail!("zstd compression level must be between -7 and 22");
    }

    let mut input_file =
        File::open(&input).with_context(|| format!("failed to open input {}", input.display()))?;
    let output_file = File::create(&output)
        .with_context(|| format!("failed to create output {}", output.display()))?;
    let mut encoder = zstd::stream::write::Encoder::new(BufWriter::new(output_file), level)
        .context("failed to initialize zstd encoder")?;
    encoder
        .include_checksum(true)
        .context("failed to enable zstd checksum")?;
    std::io::copy(&mut input_file, &mut encoder)
        .with_context(|| format!("failed to compress {}", input.display()))?;
    let mut writer = encoder.finish().context("failed to finish zstd frame")?;
    writer
        .flush()
        .context("failed to flush compressed output")?;
    Ok(())
}
