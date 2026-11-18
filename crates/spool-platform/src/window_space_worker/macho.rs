use std::ffi::{CStr, c_char, c_void};

pub(super) const SKYLIGHT_FRAMEWORK_PATH: &str =
    "/System/Library/PrivateFrameworks/SkyLight.framework";
pub(super) const BRIDGED_MOVE_DISPATCHER: &str = "__ZL54SLSPerformAsynchronousBridgedWindowManagementOperationP47SLSAsynchronousBridgedWindowManagementOperation";

const MACH_HEADER_64_SIZE: usize = 32;
const SEGMENT_COMMAND_64_SIZE: usize = 72;
const SYMTAB_COMMAND_SIZE: usize = 24;
const NLIST_64_SIZE: usize = 16;
const MAX_LOAD_COMMANDS_SIZE: usize = 16 * 1024 * 1024;
const MH_MAGIC_64: u32 = 0xfeed_facf;
const LC_SEGMENT_64: u32 = 0x19;
const LC_SYMTAB: u32 = 0x2;
const VM_PROT_EXECUTE: u32 = 0x4;
const N_STAB: u8 = 0xe0;
const N_TYPE: u8 = 0x0e;
const N_SECT: u8 = 0x0e;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LinkeditSegment {
    vmaddr: u64,
    vmsize: u64,
    fileoff: u64,
    filesize: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SymbolTable {
    symoff: u32,
    nsyms: u32,
    stroff: u32,
    strsize: u32,
}

#[derive(Debug, PartialEq, Eq)]
struct MachoMetadata {
    linkedit: LinkeditSegment,
    symtab: SymbolTable,
    executable_ranges: Vec<(u64, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MachoSymbolError {
    UnsupportedFormat,
    Malformed(&'static str),
}

impl MachoSymbolError {
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::UnsupportedFormat => "unsupported Mach-O format",
            Self::Malformed(reason) => reason,
        }
    }
}

type MachoResult<T> = Result<T, MachoSymbolError>;

#[allow(deprecated)]
pub(super) fn macho_symbol(
    image_suffix: &str,
    wanted_symbol: &str,
) -> MachoResult<Option<*mut c_void>> {
    unsafe {
        for index in 0..libc::_dyld_image_count() {
            let image_name = libc::_dyld_get_image_name(index);
            if image_name.is_null() {
                continue;
            }
            let image_name = CStr::from_ptr(image_name as *const c_char).to_string_lossy();
            if !image_name.contains(image_suffix) {
                continue;
            }
            let header = libc::_dyld_get_image_header(index) as *const u8;
            if header.is_null() {
                return Err(MachoSymbolError::Malformed(
                    "dyld returned a null image header",
                ));
            }
            let header_prefix = std::slice::from_raw_parts(header, MACH_HEADER_64_SIZE);
            let commands_size = read_u32(header_prefix, 20)
                .ok_or(MachoSymbolError::Malformed("truncated Mach-O header"))?
                as usize;
            if commands_size > MAX_LOAD_COMMANDS_SIZE {
                return Err(MachoSymbolError::Malformed(
                    "load command table exceeds the supported size",
                ));
            }
            let image_size = MACH_HEADER_64_SIZE.checked_add(commands_size).ok_or(
                MachoSymbolError::Malformed("load command table size overflowed"),
            )?;
            let image = std::slice::from_raw_parts(header, image_size);
            let metadata = parse_macho_metadata(image)?;
            let slide = libc::_dyld_get_image_vmaddr_slide(index);
            let linkedit_start = add_slide(metadata.linkedit.vmaddr, slide)
                .ok_or(MachoSymbolError::Malformed("__LINKEDIT address overflowed"))?;
            let linkedit_size = usize::try_from(metadata.linkedit.filesize)
                .map_err(|_| MachoSymbolError::Malformed("__LINKEDIT size overflowed"))?;
            if linkedit_start == 0 || linkedit_size == 0 {
                return Err(MachoSymbolError::Malformed("__LINKEDIT mapping is empty"));
            }
            let linkedit = std::slice::from_raw_parts(linkedit_start as *const u8, linkedit_size);
            return match macho_symbol_from_image(image, linkedit, wanted_symbol.as_bytes())? {
                Some(address) => add_slide(address, slide)
                    .map(|address| Some(address as *mut c_void))
                    .ok_or(MachoSymbolError::Malformed("symbol address overflowed")),
                None => Ok(None),
            };
        }
    }
    Ok(None)
}

fn add_slide(address: u64, slide: isize) -> Option<usize> {
    let address = usize::try_from(address).ok()?;
    if slide >= 0 {
        address.checked_add(slide as usize)
    } else {
        address.checked_sub(slide.unsigned_abs())
    }
}

fn parse_macho_metadata(image: &[u8]) -> MachoResult<MachoMetadata> {
    if image.len() < MACH_HEADER_64_SIZE {
        return Err(MachoSymbolError::Malformed("truncated Mach-O header"));
    }
    if read_u32(image, 0) != Some(MH_MAGIC_64) {
        return Err(MachoSymbolError::UnsupportedFormat);
    }
    let command_count =
        read_u32(image, 16).ok_or(MachoSymbolError::Malformed("missing Mach-O command count"))?;
    let commands_size = read_u32(image, 20)
        .ok_or(MachoSymbolError::Malformed("missing Mach-O command size"))?
        as usize;
    if commands_size > MAX_LOAD_COMMANDS_SIZE {
        return Err(MachoSymbolError::Malformed(
            "load command table exceeds the supported size",
        ));
    }
    let commands_end =
        MACH_HEADER_64_SIZE
            .checked_add(commands_size)
            .ok_or(MachoSymbolError::Malformed(
                "load command table size overflowed",
            ))?;
    if commands_end > image.len() || command_count as usize > commands_size / 8 {
        return Err(MachoSymbolError::Malformed(
            "load command table extends beyond the image header",
        ));
    }

    let mut linkedit = None;
    let mut symtab = None;
    let mut executable_ranges = Vec::new();
    let mut cursor = MACH_HEADER_64_SIZE;
    for _ in 0..command_count {
        let cmd =
            read_u32(image, cursor).ok_or(MachoSymbolError::Malformed("truncated load command"))?;
        let cmdsize = read_u32(
            image,
            cursor.checked_add(4).ok_or(MachoSymbolError::Malformed(
                "load command offset overflowed",
            ))?,
        )
        .ok_or(MachoSymbolError::Malformed("missing load command size"))?
            as usize;
        let next = cursor
            .checked_add(cmdsize)
            .ok_or(MachoSymbolError::Malformed("load command size overflowed"))?;
        if cmdsize < 8 || next > commands_end {
            return Err(MachoSymbolError::Malformed("invalid load command size"));
        }
        let command = image
            .get(cursor..next)
            .ok_or(MachoSymbolError::Malformed("truncated load command"))?;
        match cmd {
            LC_SEGMENT_64 => {
                if cmdsize < SEGMENT_COMMAND_64_SIZE {
                    return Err(MachoSymbolError::Malformed(
                        "truncated LC_SEGMENT_64 command",
                    ));
                }
                let segment = parse_segment_command(command)?;
                segment
                    .fileoff
                    .checked_add(segment.filesize)
                    .ok_or(MachoSymbolError::Malformed("segment file range overflowed"))?;
                if command[8..24].split(|byte| *byte == 0).next() == Some(b"__LINKEDIT")
                    && (segment.filesize > segment.vmsize || linkedit.replace(segment).is_some())
                {
                    return Err(MachoSymbolError::Malformed("invalid __LINKEDIT segment"));
                }
                let initprot = read_u32(command, 60)
                    .ok_or(MachoSymbolError::Malformed("missing segment protection"))?;
                if initprot & VM_PROT_EXECUTE != 0 && segment.vmsize != 0 {
                    let end = segment.vmaddr.checked_add(segment.vmsize).ok_or(
                        MachoSymbolError::Malformed("executable segment range overflowed"),
                    )?;
                    executable_ranges.push((segment.vmaddr, end));
                }
            }
            LC_SYMTAB => {
                if cmdsize < SYMTAB_COMMAND_SIZE {
                    return Err(MachoSymbolError::Malformed("truncated LC_SYMTAB command"));
                }
                let table = SymbolTable {
                    symoff: read_u32(command, 8)
                        .ok_or(MachoSymbolError::Malformed("missing symbol table offset"))?,
                    nsyms: read_u32(command, 12)
                        .ok_or(MachoSymbolError::Malformed("missing symbol count"))?,
                    stroff: read_u32(command, 16)
                        .ok_or(MachoSymbolError::Malformed("missing string table offset"))?,
                    strsize: read_u32(command, 20)
                        .ok_or(MachoSymbolError::Malformed("missing string table size"))?,
                };
                if symtab.replace(table).is_some() {
                    return Err(MachoSymbolError::Malformed("duplicate LC_SYMTAB command"));
                }
            }
            _ => {}
        }
        cursor = next;
    }
    if cursor != commands_end {
        return Err(MachoSymbolError::Malformed(
            "load command table has trailing bytes",
        ));
    }
    Ok(MachoMetadata {
        linkedit: linkedit.ok_or(MachoSymbolError::Malformed("missing __LINKEDIT segment"))?,
        symtab: symtab.ok_or(MachoSymbolError::Malformed("missing LC_SYMTAB command"))?,
        executable_ranges,
    })
}

fn parse_segment_command(command: &[u8]) -> MachoResult<LinkeditSegment> {
    Ok(LinkeditSegment {
        vmaddr: read_u64(command, 24)
            .ok_or(MachoSymbolError::Malformed("missing segment vmaddr"))?,
        vmsize: read_u64(command, 32)
            .ok_or(MachoSymbolError::Malformed("missing segment vmsize"))?,
        fileoff: read_u64(command, 40)
            .ok_or(MachoSymbolError::Malformed("missing segment file offset"))?,
        filesize: read_u64(command, 48)
            .ok_or(MachoSymbolError::Malformed("missing segment file size"))?,
    })
}

fn macho_symbol_from_image(
    image: &[u8],
    linkedit: &[u8],
    wanted_symbol: &[u8],
) -> MachoResult<Option<u64>> {
    let metadata = parse_macho_metadata(image)?;
    let linkedit_size = usize::try_from(metadata.linkedit.filesize)
        .map_err(|_| MachoSymbolError::Malformed("__LINKEDIT size overflowed"))?;
    if linkedit.len() < linkedit_size {
        return Err(MachoSymbolError::Malformed(
            "__LINKEDIT mapping is truncated",
        ));
    }
    let symtab = metadata.symtab;
    let symoff = u64::from(symtab.symoff)
        .checked_sub(metadata.linkedit.fileoff)
        .and_then(|offset| usize::try_from(offset).ok())
        .ok_or(MachoSymbolError::Malformed(
            "symbol table lies outside __LINKEDIT",
        ))?;
    let stroff = u64::from(symtab.stroff)
        .checked_sub(metadata.linkedit.fileoff)
        .and_then(|offset| usize::try_from(offset).ok())
        .ok_or(MachoSymbolError::Malformed(
            "string table lies outside __LINKEDIT",
        ))?;
    let symbols_size = (symtab.nsyms as usize)
        .checked_mul(NLIST_64_SIZE)
        .ok_or(MachoSymbolError::Malformed("symbol table size overflowed"))?;
    let symbols_end = symoff
        .checked_add(symbols_size)
        .ok_or(MachoSymbolError::Malformed("symbol table range overflowed"))?;
    let strings_end = stroff
        .checked_add(symtab.strsize as usize)
        .ok_or(MachoSymbolError::Malformed("string table range overflowed"))?;
    if symbols_end > linkedit_size || strings_end > linkedit_size {
        return Err(MachoSymbolError::Malformed(
            "symbol or string table extends beyond __LINKEDIT",
        ));
    }
    let symbols = linkedit
        .get(symoff..symbols_end)
        .ok_or(MachoSymbolError::Malformed("invalid symbol table range"))?;
    let strings = linkedit
        .get(stroff..strings_end)
        .ok_or(MachoSymbolError::Malformed("invalid string table range"))?;

    for index in 0..symtab.nsyms as usize {
        let offset = index
            .checked_mul(NLIST_64_SIZE)
            .ok_or(MachoSymbolError::Malformed(
                "symbol entry offset overflowed",
            ))?;
        let entry = symbols
            .get(offset..offset + NLIST_64_SIZE)
            .ok_or(MachoSymbolError::Malformed("truncated symbol entry"))?;
        let n_strx = read_u32(entry, 0)
            .ok_or(MachoSymbolError::Malformed("missing symbol string index"))?
            as usize;
        if n_strx >= strings.len() {
            return Err(MachoSymbolError::Malformed(
                "symbol string index lies outside the string table",
            ));
        }
        let name = &strings[n_strx..];
        let name_end =
            name.iter()
                .position(|byte| *byte == 0)
                .ok_or(MachoSymbolError::Malformed(
                    "symbol name is not NUL terminated",
                ))?;
        if &name[..name_end] != wanted_symbol {
            continue;
        }
        let n_type = *entry
            .get(4)
            .ok_or(MachoSymbolError::Malformed("missing symbol type"))?;
        let n_sect = *entry
            .get(5)
            .ok_or(MachoSymbolError::Malformed("missing symbol section"))?;
        let n_value =
            read_u64(entry, 8).ok_or(MachoSymbolError::Malformed("missing symbol address"))?;
        if n_type & N_STAB != 0
            || n_type & N_TYPE != N_SECT
            || n_sect == 0
            || !metadata
                .executable_ranges
                .iter()
                .any(|(start, end)| *start <= n_value && n_value < *end)
        {
            return Err(MachoSymbolError::Malformed(
                "requested symbol is not in an executable section",
            ));
        }
        return Ok(Some(n_value));
    }
    Ok(None)
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    Some(u32::from_ne_bytes(bytes.get(offset..end)?.try_into().ok()?))
}

fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    Some(u64::from_ne_bytes(bytes.get(offset..end)?.try_into().ok()?))
}

#[cfg(test)]
mod macho_tests {
    use super::*;
    use objc2::runtime::AnyClass;
    #[derive(Clone, Copy)]
    struct FixtureSegment<'a> {
        name: &'a [u8],
        vmaddr: u64,
        vmsize: u64,
        fileoff: u64,
        filesize: u64,
        initprot: u32,
    }

    const TEXT_CMD: usize = 32;
    const LINKEDIT_CMD: usize = 104;
    const SYMTAB_CMD: usize = 176;
    const IMAGE_SIZE: usize = 200;
    const LINKEDIT_FILEOFF: u64 = 0x200;
    const LINKEDIT_SIZE: usize = 0x100;
    const STRINGS_OFFSET: usize = 0x20;
    const STRINGS_SIZE: usize = 0x40;
    const WANTED_STRX: u32 = 16;
    const WANTED_ADDRESS: u64 = 0x1100;

    #[test]
    fn accepts_valid_synthetic_macho_symbol() {
        let (image, linkedit) = valid_fixture();

        assert_eq!(
            macho_symbol_from_image(&image, &linkedit, b"wanted"),
            Ok(Some(WANTED_ADDRESS))
        );
    }

    #[test]
    fn valid_macho_without_requested_symbol_is_missing() {
        let (image, linkedit) = valid_fixture();

        assert_eq!(
            macho_symbol_from_image(&image, &linkedit, b"absent"),
            Ok(None)
        );
    }

    #[test]
    fn unsupported_macho_format_is_not_reported_as_missing_symbol() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, 0, 0xfeed_face);

        assert_eq!(
            macho_symbol_from_image(&image, &linkedit, b"wanted"),
            Err(MachoSymbolError::UnsupportedFormat)
        );
    }

    #[test]
    fn rejects_macho_with_command_table_past_header_slice() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, 20, IMAGE_SIZE as u32);

        assert!(macho_symbol_from_image(&image, &linkedit, b"wanted").is_err());
    }

    #[test]
    fn rejects_zero_length_load_command() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, TEXT_CMD + 4, 0);

        assert!(macho_symbol_from_image(&image, &linkedit, b"wanted").is_err());
    }

    #[test]
    fn rejects_linkedit_file_larger_than_mapping() {
        let (mut image, linkedit) = valid_fixture();
        write_u64(&mut image, LINKEDIT_CMD + 48, 0x300);

        assert!(macho_symbol_from_image(&image, &linkedit, b"wanted").is_err());
    }

    #[test]
    fn rejects_symbol_table_outside_linkedit() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, SYMTAB_CMD + 8, 0x400);

        assert!(macho_symbol_from_image(&image, &linkedit, b"wanted").is_err());
    }

    #[test]
    fn rejects_symbol_name_outside_string_table() {
        let (image, mut linkedit) = valid_fixture();
        write_u32(&mut linkedit, 16, STRINGS_SIZE as u32);

        assert!(macho_symbol_from_image(&image, &linkedit, b"wanted").is_err());
    }

    #[test]
    fn rejects_symbol_address_outside_executable_segment() {
        let (image, mut linkedit) = valid_fixture();
        write_u64(&mut linkedit, 24, 0x9000);

        assert!(macho_symbol_from_image(&image, &linkedit, b"wanted").is_err());
    }

    #[test]
    fn rejects_symbol_without_section_type() {
        let (image, mut linkedit) = valid_fixture();
        linkedit[20] = 0x01;

        assert!(macho_symbol_from_image(&image, &linkedit, b"wanted").is_err());
    }

    #[test]
    fn bridged_move_initializer_has_expected_abi() {
        let Some(class) = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation") else {
            return;
        };
        let initializer = class
            .instance_method(objc2::sel!(initWithWindows:spaceID:))
            .expect("bridged move initializer must exist");
        let encoding = unsafe {
            objc2::ffi::method_getTypeEncoding(initializer as *const objc2::runtime::Method)
        };
        assert!(!encoding.is_null());
        assert_eq!(
            unsafe { CStr::from_ptr(encoding) }.to_bytes(),
            b"@32@0:8@16Q24"
        );
    }

    #[test]
    fn loaded_skylight_exposes_bridged_move_dispatcher() {
        if AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation").is_none() {
            return;
        }
        assert!(
            macho_symbol(
                "/System/Library/PrivateFrameworks/SkyLight.framework",
                BRIDGED_MOVE_DISPATCHER,
            )
            .expect("SkyLight Mach-O should be readable")
            .is_some()
        );
    }

    fn valid_fixture() -> (Vec<u8>, Vec<u8>) {
        let mut image = vec![0; IMAGE_SIZE];
        write_u32(&mut image, 0, MH_MAGIC_64);
        write_u32(&mut image, 16, 3);
        write_u32(&mut image, 20, (IMAGE_SIZE - MACH_HEADER_64_SIZE) as u32);
        write_segment(
            &mut image,
            TEXT_CMD,
            FixtureSegment {
                name: b"__TEXT",
                vmaddr: 0x1000,
                vmsize: 0x1000,
                fileoff: 0,
                filesize: 0,
                initprot: 5,
            },
        );
        write_segment(
            &mut image,
            LINKEDIT_CMD,
            FixtureSegment {
                name: b"__LINKEDIT",
                vmaddr: 0x5000,
                vmsize: 0x200,
                fileoff: LINKEDIT_FILEOFF,
                filesize: LINKEDIT_SIZE as u64,
                initprot: 1,
            },
        );
        write_u32(&mut image, SYMTAB_CMD, LC_SYMTAB);
        write_u32(&mut image, SYMTAB_CMD + 4, SYMTAB_COMMAND_SIZE as u32);
        write_u32(&mut image, SYMTAB_CMD + 8, LINKEDIT_FILEOFF as u32);
        write_u32(&mut image, SYMTAB_CMD + 12, 2);
        write_u32(
            &mut image,
            SYMTAB_CMD + 16,
            (LINKEDIT_FILEOFF + STRINGS_OFFSET as u64) as u32,
        );
        write_u32(&mut image, SYMTAB_CMD + 20, STRINGS_SIZE as u32);

        let mut linkedit = vec![0; LINKEDIT_SIZE];
        write_u32(&mut linkedit, 0, 1);
        write_u64(&mut linkedit, 8, 0);
        write_u32(&mut linkedit, NLIST_64_SIZE, WANTED_STRX);
        linkedit[NLIST_64_SIZE + 4] = 0x0f;
        linkedit[NLIST_64_SIZE + 5] = 1;
        write_u64(&mut linkedit, NLIST_64_SIZE + 8, WANTED_ADDRESS);
        let strings = b"\0not_a_function\0wanted\0";
        linkedit[STRINGS_OFFSET..STRINGS_OFFSET + strings.len()].copy_from_slice(strings);
        (image, linkedit)
    }

    fn write_segment(image: &mut [u8], offset: usize, segment: FixtureSegment<'_>) {
        write_u32(image, offset, LC_SEGMENT_64);
        write_u32(image, offset + 4, SEGMENT_COMMAND_64_SIZE as u32);
        image[offset + 8..offset + 8 + segment.name.len()].copy_from_slice(segment.name);
        write_u64(image, offset + 24, segment.vmaddr);
        write_u64(image, offset + 32, segment.vmsize);
        write_u64(image, offset + 40, segment.fileoff);
        write_u64(image, offset + 48, segment.filesize);
        write_u32(image, offset + 60, segment.initprot);
    }

    fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
    }

    fn write_u64(bytes: &mut [u8], offset: usize, value: u64) {
        bytes[offset..offset + 8].copy_from_slice(&value.to_ne_bytes());
    }
}
