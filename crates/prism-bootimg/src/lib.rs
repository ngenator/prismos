use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::fs;
use std::path::Path;
use thiserror::Error;

pub const BOOT_MAGIC: &[u8; 8] = b"ANDROID!";
pub const BOOT_NAME_SIZE: usize = 16;
pub const BOOT_ARGS_SIZE: usize = 512;
pub const BOOT_EXTRA_ARGS_SIZE: usize = 1024;
pub const BOOT_ID_WORDS: usize = 8;
/// Strict partition size bound for Google Glass Explorer Edition `boot` and `recovery` (16384 * 512).
pub const GLASS_BOOT_MAX_BYTES: usize = 8_388_608;

#[derive(Debug, Error)]
pub enum BootImgError {
    #[error("invalid boot magic (expected ANDROID!)")]
    InvalidMagic,
    #[error("image too short: {0} bytes")]
    TooShort(usize),
    #[error("invalid page size: {0}")]
    InvalidPageSize(u32),
    #[error("unsupported boot image header version: {0} (only v0 is supported for Glass XE)")]
    UnsupportedHeaderVersion(u32),
    #[error("product name exceeds {BOOT_NAME_SIZE} bytes")]
    NameTooLong,
    #[error("cmdline exceeds {max} bytes (got {got})")]
    CmdlineTooLong { max: usize, got: usize },
    #[error("image size {actual} bytes exceeds max partition bound {max} bytes")]
    ExceedsMaxBytes { actual: usize, max: usize },
    #[error("section out of bounds: {section} ({end} > {total})")]
    OutOfBounds {
        section: &'static str,
        end: usize,
        total: usize,
    },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BootHeader {
    pub kernel_addr: u32,
    pub ramdisk_addr: u32,
    pub second_addr: u32,
    pub tags_addr: u32,
    pub page_size: u32,
    pub header_version: u32,
    pub os_version: u32,
    pub name: String,
    pub cmdline: String,
    #[serde(default)]
    pub id_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BootImageInfo {
    pub file_size: usize,
    pub kernel_size: usize,
    pub ramdisk_size: usize,
    pub second_size: usize,
    pub dt_size: usize,
    pub header: BootHeader,
}

#[derive(Debug, Clone)]
pub struct BootImage {
    pub header: BootHeader,
    pub kernel: Vec<u8>,
    pub ramdisk: Vec<u8>,
    pub second: Vec<u8>,
    pub id: [u8; 32],
}

fn read_u32_le(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

fn write_u32_le(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn align_up(value: usize, page_size: usize) -> usize {
    if page_size == 0 {
        return value;
    }
    ((value + page_size - 1) / page_size) * page_size
}

fn parse_c_string(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

/// Compute the AOSP `mkbootimg` SHA-1 ID digest (20 bytes zero-padded into 32 bytes).
pub fn compute_id(kernel: &[u8], ramdisk: &[u8], second: &[u8]) -> [u8; 32] {
    let mut hasher = Sha1::new();
    hasher.update(kernel);
    hasher.update((kernel.len() as u32).to_le_bytes());
    hasher.update(ramdisk);
    hasher.update((ramdisk.len() as u32).to_le_bytes());
    hasher.update(second);
    hasher.update((second.len() as u32).to_le_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out[..20].copy_from_slice(&digest);
    out
}

pub fn parse(data: &[u8]) -> Result<BootImage, BootImgError> {
    const MIN_HDR: usize = 8 + 10 * 4 + BOOT_NAME_SIZE + BOOT_ARGS_SIZE + BOOT_ID_WORDS * 4 + BOOT_EXTRA_ARGS_SIZE;
    if data.len() < MIN_HDR {
        return Err(BootImgError::TooShort(data.len()));
    }
    if &data[0..8] != BOOT_MAGIC {
        return Err(BootImgError::InvalidMagic);
    }

    let kernel_size = read_u32_le(data, 8) as usize;
    let kernel_addr = read_u32_le(data, 12);
    let ramdisk_size = read_u32_le(data, 16) as usize;
    let ramdisk_addr = read_u32_le(data, 20);
    let second_size = read_u32_le(data, 24) as usize;
    let second_addr = read_u32_le(data, 28);
    let tags_addr = read_u32_le(data, 32);
    let page_size = read_u32_le(data, 36);
    let header_version = read_u32_le(data, 40);
    let os_version = read_u32_le(data, 44);

    if page_size == 0 || !page_size.is_power_of_two() || (page_size as usize) < MIN_HDR {
        return Err(BootImgError::InvalidPageSize(page_size));
    }
    if header_version != 0 {
        return Err(BootImgError::UnsupportedHeaderVersion(header_version));
    }

    let name = parse_c_string(&data[48..48 + BOOT_NAME_SIZE]);
    let cmdline_main = parse_c_string(&data[64..64 + BOOT_ARGS_SIZE]);
    let id_off = 64 + BOOT_ARGS_SIZE;
    let mut id = [0u8; 32];
    id.copy_from_slice(&data[id_off..id_off + 32]);
    let extra_off = id_off + 32;
    let cmdline_extra = parse_c_string(&data[extra_off..extra_off + BOOT_EXTRA_ARGS_SIZE]);
    let cmdline = format!("{cmdline_main}{cmdline_extra}");

    let ps = page_size as usize;
    let mut offset = ps;

    let k_end = offset + kernel_size;
    if k_end > data.len() {
        return Err(BootImgError::OutOfBounds {
            section: "kernel",
            end: k_end,
            total: data.len(),
        });
    }
    let kernel = data[offset..k_end].to_vec();
    offset = align_up(k_end, ps);

    let r_end = offset + ramdisk_size;
    if r_end > data.len() {
        return Err(BootImgError::OutOfBounds {
            section: "ramdisk",
            end: r_end,
            total: data.len(),
        });
    }
    let ramdisk = data[offset..r_end].to_vec();
    offset = align_up(r_end, ps);

    let s_end = offset + second_size;
    if s_end > data.len() {
        return Err(BootImgError::OutOfBounds {
            section: "second",
            end: s_end,
            total: data.len(),
        });
    }
    let second = data[offset..s_end].to_vec();

    Ok(BootImage {
        header: BootHeader {
            kernel_addr,
            ramdisk_addr,
            second_addr,
            tags_addr,
            page_size,
            header_version,
            os_version,
            name,
            cmdline,
            id_hex: hex::encode(id),
        },
        kernel,
        ramdisk,
        second,
        id,
    })
}

pub fn pack(
    header: &BootHeader,
    kernel: &[u8],
    ramdisk: &[u8],
    second: &[u8],
    preserve_id: Option<&[u8; 32]>,
    max_bytes: Option<usize>,
) -> Result<Vec<u8>, BootImgError> {
    if header.header_version != 0 {
        return Err(BootImgError::UnsupportedHeaderVersion(header.header_version));
    }
    let ps = header.page_size as usize;
    if header.page_size == 0 || !header.page_size.is_power_of_two() || ps < 1632 {
        return Err(BootImgError::InvalidPageSize(header.page_size));
    }
    if header.name.len() > BOOT_NAME_SIZE {
        return Err(BootImgError::NameTooLong);
    }
    let max_cmd = BOOT_ARGS_SIZE - 1 + BOOT_EXTRA_ARGS_SIZE - 1;
    let cmd_bytes = header.cmdline.as_bytes();
    if cmd_bytes.len() > max_cmd {
        return Err(BootImgError::CmdlineTooLong {
            max: max_cmd,
            got: cmd_bytes.len(),
        });
    }

    let id = match preserve_id {
        Some(v) => *v,
        None => compute_id(kernel, ramdisk, second),
    };

    let total_size = ps
        + align_up(kernel.len(), ps)
        + align_up(ramdisk.len(), ps)
        + align_up(second.len(), ps);

    if let Some(limit) = max_bytes {
        if total_size > limit {
            return Err(BootImgError::ExceedsMaxBytes {
                actual: total_size,
                max: limit,
            });
        }
    }

    let mut out = vec![0u8; total_size];
    out[0..8].copy_from_slice(BOOT_MAGIC);
    write_u32_le(&mut out, 8, kernel.len() as u32);
    write_u32_le(&mut out, 12, header.kernel_addr);
    write_u32_le(&mut out, 16, ramdisk.len() as u32);
    write_u32_le(&mut out, 20, header.ramdisk_addr);
    write_u32_le(&mut out, 24, second.len() as u32);
    write_u32_le(&mut out, 28, header.second_addr);
    write_u32_le(&mut out, 32, header.tags_addr);
    write_u32_le(&mut out, 36, header.page_size);
    write_u32_le(&mut out, 40, header.header_version);
    write_u32_le(&mut out, 44, header.os_version);

    let name_bytes = header.name.as_bytes();
    out[48..48 + name_bytes.len()].copy_from_slice(name_bytes);

    let first_chunk = cmd_bytes.len().min(BOOT_ARGS_SIZE - 1);
    out[64..64 + first_chunk].copy_from_slice(&cmd_bytes[..first_chunk]);
    let id_off = 64 + BOOT_ARGS_SIZE;
    out[id_off..id_off + 32].copy_from_slice(&id);
    if cmd_bytes.len() > first_chunk {
        let extra = &cmd_bytes[first_chunk..];
        let extra_off = id_off + 32;
        out[extra_off..extra_off + extra.len()].copy_from_slice(extra);
    }

    let mut offset = ps;
    out[offset..offset + kernel.len()].copy_from_slice(kernel);
    offset += align_up(kernel.len(), ps);
    out[offset..offset + ramdisk.len()].copy_from_slice(ramdisk);
    offset += align_up(ramdisk.len(), ps);
    if !second.is_empty() {
        out[offset..offset + second.len()].copy_from_slice(second);
    }

    Ok(out)
}

pub fn inspect_file(path: &Path) -> Result<BootImageInfo, BootImgError> {
    let data = fs::read(path)?;
    let img = parse(&data)?;
    Ok(BootImageInfo {
        file_size: data.len(),
        kernel_size: img.kernel.len(),
        ramdisk_size: img.ramdisk.len(),
        second_size: img.second.len(),
        dt_size: img.header.header_version as usize,
        header: img.header,
    })
}

pub fn unpack_file(path: &Path, out_dir: &Path) -> Result<BootImageInfo, BootImgError> {
    let data = fs::read(path)?;
    let img = parse(&data)?;
    fs::create_dir_all(out_dir)?;
    fs::write(out_dir.join("zImage"), &img.kernel)?;
    fs::write(out_dir.join("ramdisk.cpio.gz"), &img.ramdisk)?;
    if !img.second.is_empty() {
        fs::write(out_dir.join("second"), &img.second)?;
    }
    let header_json = serde_json::to_string_pretty(&img.header)
        .expect("BootHeader serialization cannot fail");
    fs::write(out_dir.join("header.json"), header_json)?;

    Ok(BootImageInfo {
        file_size: data.len(),
        kernel_size: img.kernel.len(),
        ramdisk_size: img.ramdisk.len(),
        second_size: img.second.len(),
        dt_size: 0,
        header: img.header,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_header() -> BootHeader {
        BootHeader {
            kernel_addr: 0x8000_8000,
            ramdisk_addr: 0x8100_0000,
            second_addr: 0x80F0_0000,
            tags_addr: 0x8000_0100,
            page_size: 2048,
            header_version: 0,
            os_version: 0,
            name: "glass_1".to_string(),
            cmdline: "console=ttyO2,115200n8 androidboot.console=ttyO2".to_string(),
            id_hex: String::new(),
        }
    }

    #[test]
    fn round_trip_byte_for_byte() {
        let header = sample_header();
        let kernel = vec![0xA5u8; 5000];
        let ramdisk = vec![0x3Cu8; 3000];
        let second = b"secondstage".to_vec();

        let packed1 = pack(&header, &kernel, &ramdisk, &second, None, Some(GLASS_BOOT_MAX_BYTES)).unwrap();
        let parsed = parse(&packed1).unwrap();
        assert_eq!(parsed.kernel, kernel);
        assert_eq!(parsed.ramdisk, ramdisk);
        assert_eq!(parsed.second, second);
        assert_eq!(parsed.header.cmdline, header.cmdline);
        assert_eq!(parsed.header.name, header.name);

        let packed2 = pack(
            &parsed.header,
            &parsed.kernel,
            &parsed.ramdisk,
            &parsed.second,
            Some(&parsed.id),
            Some(GLASS_BOOT_MAX_BYTES),
        )
        .unwrap();
        assert_eq!(packed1, packed2);
    }

    #[test]
    fn rejects_image_over_8mib() {
        let header = sample_header();
        let oversized_kernel = vec![0x11u8; GLASS_BOOT_MAX_BYTES];
        let err = pack(&header, &oversized_kernel, &[], &[], None, Some(GLASS_BOOT_MAX_BYTES)).unwrap_err();
        assert!(matches!(err, BootImgError::ExceedsMaxBytes { .. }));
    }

    #[test]
    fn rejects_bad_magic() {
        let bad = vec![0u8; 2048];
        let err = parse(&bad).unwrap_err();
        assert!(matches!(err, BootImgError::InvalidMagic));
    }
}
