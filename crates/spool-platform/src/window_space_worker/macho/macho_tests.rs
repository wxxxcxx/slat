use super::parse::*;
use objc2::runtime::AnyClass;
use std::ffi::CStr;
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
    let encoding =
        unsafe { objc2::ffi::method_getTypeEncoding(initializer as *const objc2::runtime::Method) };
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
