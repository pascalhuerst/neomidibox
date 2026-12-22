//! Flash image extraction from the firmware ELF.

use std::fmt::Write as _;

use object::elf::PT_LOAD;
use object::read::elf::{ElfFile32, ProgramHeader};
use object::{Endianness, Object};

use crate::Result;

/// End (exclusive) of the LPC1769 flash.
pub const FLASH_END: u32 = 0x0008_0000;
/// The bootloader programs flash in blocks of this size (LPC17xx IAP).
pub const BLOCK_SIZE: usize = 256;

/// Offset of the vector table word reserved for the boot ROM's checksum.
const CHECKSUM_OFFSET: usize = 0x1C;

/// Flash address the boot ROM reads the code read protection level from.
const CRP_OFFSET: usize = 0x2FC;
/// Values that enable code read protection (UM10360, chapter 32.6): the
/// first three restrict or disable SWD and ISP, the last one ("NO_ISP")
/// disables the ISP entry pin.
const CRP_KEYS: [u32; 4] = [0x1234_5678, 0x8765_4321, 0x4321_8765, 0x4E69_7370];

/// Where the firmware lives in flash (the `standalone` cargo feature).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Behind the MIOS32 bootloader, which occupies the first 16 KiB.
    Mios32,
    /// At the start of flash, started directly by the boot ROM.
    Standalone,
}

impl Layout {
    /// Address of the vector table.
    pub const fn base(self) -> u32 {
        match self {
            Layout::Mios32 => 0x0000_4000,
            Layout::Standalone => 0x0000_0000,
        }
    }
}

/// The value the boot ROM expects in the eighth vector: the two's complement
/// of the sum of the seven vectors before it (UM10360, chapter 32.3.1.1).
fn vector_checksum(vector_table: &[u8]) -> [u8; 4] {
    let (words, _) = vector_table[..CHECKSUM_OFFSET].as_chunks::<4>();
    words
        .iter()
        .fold(0u32, |sum, word| {
            sum.wrapping_add(u32::from_le_bytes(*word))
        })
        .wrapping_neg()
        .to_le_bytes()
}

/// `PT_LOAD` segments with file contents: (load address, file offset, bytes).
fn loaded_segments(elf: &[u8]) -> Result<Vec<(u32, usize, &[u8])>> {
    let file = ElfFile32::<Endianness>::parse(elf)?;
    let endian = file.endianness();

    let mut segments = Vec::new();
    for header in file.elf_program_headers() {
        if header.p_type(endian) != PT_LOAD {
            continue;
        }
        let bytes = header
            .data(endian, elf)
            .map_err(|()| "ELF segment lies outside of the file")?;
        if !bytes.is_empty() {
            // The physical address is where the bytes live in flash
            // (.data is *linked* to RAM but *loaded* from flash).
            segments.push((
                header.p_paddr(endian),
                header.p_offset(endian) as usize,
                bytes,
            ));
        }
    }
    Ok(segments)
}

/// Returns a copy of a standalone ELF with the boot ROM checksum filled in,
/// for programmers that take ELF files.
pub fn with_vector_checksum(elf: &[u8]) -> Result<Vec<u8>> {
    let (_, offset, bytes) = loaded_segments(elf)?
        .into_iter()
        .find(|(address, _, bytes)| *address == 0 && bytes.len() > CHECKSUM_OFFSET + 4)
        .ok_or("ELF has no vector table at address 0")?;
    let checksum = vector_checksum(bytes);
    let mut patched = elf.to_vec();
    patched[offset + CHECKSUM_OFFSET..][..4].copy_from_slice(&checksum);
    Ok(patched)
}

/// A contiguous flash image.
#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    /// Load address of the first byte.
    pub base: u32,
    /// Contents, padded with 0xFF (erased flash) to a multiple of [`BLOCK_SIZE`].
    pub data: Vec<u8>,
}

impl Image {
    /// Collects everything the ELF wants loaded into flash.
    pub fn from_elf(elf: &[u8], layout: Layout) -> Result<Self> {
        let chunks: Vec<(u32, &[u8])> = loaded_segments(elf)?
            .into_iter()
            .map(|(address, _, bytes)| (address, bytes))
            .collect();
        Self::from_chunks(&chunks, layout)
    }

    /// Validates a dump of the whole flash before it is written back: it
    /// must be bootable and must not lock the chip.
    pub fn from_flash_dump(dump: &[u8]) -> Result<Self> {
        if vector_checksum(dump) != dump[CHECKSUM_OFFSET..][..4] {
            return Err(
                "the dump has no valid boot ROM checksum - not a flash image of this chip?".into(),
            );
        }
        Self::from_chunks(&[(0, dump)], Layout::Standalone)
    }

    fn from_chunks(chunks: &[(u32, &[u8])], layout: Layout) -> Result<Self> {
        let base = chunks
            .iter()
            .map(|(address, _)| *address)
            .min()
            .ok_or("ELF has nothing to load")?;
        let end = chunks
            .iter()
            .map(|(address, bytes)| u64::from(*address) + bytes.len() as u64)
            .max()
            .expect("chunks is not empty");

        if base != layout.base() {
            return Err(format!(
                "image starts at {base:#010x}, but the {layout:?} layout puts the vector table \
                 at {:#010x} - was the firmware built with the matching features?",
                layout.base()
            )
            .into());
        }
        if end > u64::from(FLASH_END) {
            return Err(format!("image ends at {end:#x}, beyond the end of flash").into());
        }

        let len = ((end - u64::from(base)) as usize).next_multiple_of(BLOCK_SIZE);
        let mut data = vec![0xFF; len];
        for (address, bytes) in chunks {
            let offset = (address - base) as usize;
            data[offset..offset + bytes.len()].copy_from_slice(bytes);
        }
        if layout == Layout::Standalone {
            let checksum = vector_checksum(&data);
            data[CHECKSUM_OFFSET..][..4].copy_from_slice(&checksum);

            // Ordinary code or data that happens to look like a protection
            // key would lock the debug port for good.
            if let Some(word) = data.get(CRP_OFFSET..CRP_OFFSET + 4) {
                let word = u32::from_le_bytes(word.try_into().expect("slice of 4 bytes"));
                if CRP_KEYS.contains(&word) {
                    return Err(format!(
                        "the image has {word:#010x} at {CRP_OFFSET:#x}, which the boot ROM \
                         interprets as code read protection key - refusing to produce it"
                    )
                    .into());
                }
            }
        }
        Ok(Self { base, data })
    }

    /// Intel HEX rendering, e.g. for upload with MIOS Studio.
    pub fn to_intel_hex(&self) -> String {
        fn record(out: &mut String, offset: u16, kind: u8, payload: &[u8]) {
            let mut sum = payload.len() as u8;
            sum = sum
                .wrapping_add((offset >> 8) as u8)
                .wrapping_add(offset as u8)
                .wrapping_add(kind);
            write!(out, ":{:02X}{offset:04X}{kind:02X}", payload.len()).expect("write to String");
            for byte in payload {
                sum = sum.wrapping_add(*byte);
                write!(out, "{byte:02X}").expect("write to String");
            }
            writeln!(out, "{:02X}", sum.wrapping_neg()).expect("write to String");
        }

        let mut out = String::new();
        let mut upper = None;
        for (index, line) in self.data.chunks(16).enumerate() {
            let address = self.base + (index * 16) as u32;
            let high = (address >> 16) as u16;
            if upper != Some(high) {
                record(&mut out, 0, 0x04, &high.to_be_bytes());
                upper = Some(high);
            }
            record(&mut out, address as u16, 0x00, line);
        }
        record(&mut out, 0, 0x01, &[]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_are_merged_and_padded_with_erased_flash() {
        let image = Image::from_chunks(
            &[(0x4000, &[1, 2, 3][..]), (0x4010, &[9][..])],
            Layout::Mios32,
        )
        .unwrap();

        assert_eq!(image.base, 0x4000);
        assert_eq!(image.data.len(), 256);
        assert_eq!(image.data[..4], [1, 2, 3, 0xFF]);
        assert_eq!(image.data[0x10], 9);
        assert!(image.data[0x11..].iter().all(|&b| b == 0xFF));
    }

    #[test]
    fn images_that_would_overwrite_the_bootloader_are_rejected() {
        assert!(Image::from_chunks(&[(0x0000, &[0][..])], Layout::Mios32).is_err());
        assert!(
            Image::from_chunks(&[(0x3F00, &[0][..]), (0x4000, &[0][..])], Layout::Mios32).is_err()
        );
    }

    #[test]
    fn standalone_images_carry_the_boot_rom_checksum() {
        // Initial stack pointer, reset vector, five more vectors, empty slot.
        let vectors: Vec<u8> = [
            0x1000_8000u32,
            0x0000_00D1,
            0x125,
            0x20F7,
            0x125,
            0x125,
            0x125,
            0,
        ]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();

        let image = Image::from_chunks(&[(0, &vectors[..])], Layout::Standalone).unwrap();

        let (words, _) = image.data[..32].as_chunks::<4>();
        let sum = words.iter().fold(0u32, |sum, word| {
            sum.wrapping_add(u32::from_le_bytes(*word))
        });
        assert_eq!(
            sum, 0,
            "the boot ROM requires the first eight vectors to sum to zero"
        );
        assert_eq!(
            image.data[..28],
            vectors[..28],
            "the real vectors are untouched"
        );
        assert!(Image::from_chunks(&[(0x4000, &vectors[..])], Layout::Standalone).is_err());
    }

    #[test]
    fn accidental_code_read_protection_keys_are_rejected() {
        let mut flash = vec![0u8; 0x400];
        assert!(Image::from_chunks(&[(0, &flash[..])], Layout::Standalone).is_ok());

        flash[CRP_OFFSET..CRP_OFFSET + 4].copy_from_slice(&0x4321_8765u32.to_le_bytes());
        assert!(Image::from_chunks(&[(0, &flash[..])], Layout::Standalone).is_err());
    }

    #[test]
    fn intel_hex_records() {
        let image = Image {
            base: 0x4000,
            data: (0u8..16).collect(),
        };
        // Reference lines checked against the Intel HEX specification:
        // checksum = two's complement of the sum of all record bytes.
        assert_eq!(
            image.to_intel_hex(),
            ":020000040000FA\n\
             :10400000000102030405060708090A0B0C0D0E0F38\n\
             :00000001FF\n"
        );
    }

    #[test]
    fn intel_hex_emits_a_new_segment_record_at_64k_boundaries() {
        let image = Image {
            base: 0xFFF0,
            data: vec![0; 32],
        };
        let hex = image.to_intel_hex();
        let lines: Vec<&str> = hex.lines().collect();
        assert_eq!(lines[0], ":020000040000FA");
        assert_eq!(lines[2], ":020000040001F9");
        assert!(lines[3].starts_with(":10000000"));
    }
}
