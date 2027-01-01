use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use prism_bootimg::{inspect_file, pack, unpack_file, BootHeader, GLASS_BOOT_MAX_BYTES};
use std::fs;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "prism-bootimg", version, about = "Android boot.img v0 tool for Google Glass XE")]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Inspect an Android boot.img v0 header and section sizes
    Inspect {
        /// Path to boot.img
        image: PathBuf,
    },
    /// Unpack kernel, ramdisk, second stage, and header.json
    Unpack {
        /// Path to boot.img
        image: PathBuf,
        /// Output directory
        #[arg(long)]
        out: PathBuf,
    },
    /// Pack kernel and ramdisk into an Android boot.img v0 with strict size guard
    Pack {
        /// Path to header.json (from unpack)
        #[arg(long)]
        header: PathBuf,
        /// Path to kernel zImage
        #[arg(long)]
        kernel: PathBuf,
        /// Path to ramdisk cpio.gz
        #[arg(long)]
        ramdisk: PathBuf,
        /// Optional second-stage payload
        #[arg(long)]
        second: Option<PathBuf>,
        /// Optional command-line override
        #[arg(long)]
        cmdline: Option<String>,
        /// Output image path
        #[arg(long)]
        out: PathBuf,
        /// Maximum permitted image bytes (default: 8 MiB Glass partition size)
        #[arg(long, default_value_t = GLASS_BOOT_MAX_BYTES)]
        max_bytes: usize,
        /// Preserve original ID bytes from header.json (for byte-exact round-trip tests)
        #[arg(long)]
        preserve_id: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Inspect { image } => {
            let info = inspect_file(&image)
                .with_context(|| format!("failed to inspect {}", image.display()))?;
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Command::Unpack { image, out } => {
            let info = unpack_file(&image, &out)
                .with_context(|| format!("failed to unpack {}", image.display()))?;
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Command::Pack {
            header,
            kernel,
            ramdisk,
            second,
            cmdline,
            out,
            max_bytes,
            preserve_id,
        } => {
            let hdr_raw = fs::read_to_string(&header)
                .with_context(|| format!("failed to read header {}", header.display()))?;
            let mut hdr: BootHeader = serde_json::from_str(&hdr_raw)
                .with_context(|| format!("invalid header JSON in {}", header.display()))?;
            if let Some(cmd) = cmdline {
                hdr.cmdline = cmd;
            }
            let k_bytes = fs::read(&kernel)
                .with_context(|| format!("failed to read kernel {}", kernel.display()))?;
            let r_bytes = fs::read(&ramdisk)
                .with_context(|| format!("failed to read ramdisk {}", ramdisk.display()))?;
            let s_bytes = match second {
                Some(p) => fs::read(&p)
                    .with_context(|| format!("failed to read second {}", p.display()))?,
                None => Vec::new(),
            };
            let id_opt = if preserve_id && !hdr.id_hex.is_empty() {
                let decoded = hex::decode(&hdr.id_hex).context("invalid id_hex in header.json")?;
                let mut arr = [0u8; 32];
                let len = decoded.len().min(32);
                arr[..len].copy_from_slice(&decoded[..len]);
                Some(arr)
            } else {
                None
            };
            let img = pack(&hdr, &k_bytes, &r_bytes, &s_bytes, id_opt.as_ref(), Some(max_bytes))
                .context("failed to pack boot image")?;
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            fs::write(&out, &img)?;
            println!(
                "packed {} ({} bytes / {} max, {:.1}% used)",
                out.display(),
                img.len(),
                max_bytes,
                (img.len() as f64 / max_bytes as f64) * 100.0
            );
        }
    }
    Ok(())
}
