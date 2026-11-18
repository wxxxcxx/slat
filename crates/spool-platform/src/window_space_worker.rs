use libloading::Library;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CFArray, CFNumber, CFRetained};
use objc2_foundation::{NSArray, NSNumber};
use spool_domain::WindowSpaceMoveOutcome;
use spool_domain::{SpaceId, WindowId};
use std::ffi::{CStr, c_char, c_void};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const SKYLIGHT_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
const BRIDGED_MOVE_DISPATCHER: &str = "__ZL54SLSPerformAsynchronousBridgedWindowManagementOperationP47SLSAsynchronousBridgedWindowManagementOperation";
const HIDDEN_WORKER_ARGUMENT: &str = "__spool-window-space-worker-v1";
const WORKER_TIMEOUT: Duration = Duration::from_secs(3);
const DISPATCH_LINGER: Duration = Duration::from_secs(1);
const PROTOCOL_VERSION: u32 = 1;
const MAX_PROTOCOL_BYTES: usize = 64 * 1024;
const MAX_WINDOW_BATCH: usize = 1024;

#[derive(serde::Deserialize, serde::Serialize)]
struct WorkerRequest {
    version: u32,
    space: u64,
    windows: Vec<u32>,
}

#[derive(serde::Deserialize)]
struct WorkerReply {
    version: u32,
    event: String,
}

#[derive(serde::Serialize)]
struct WorkerEvent<'a> {
    version: u32,
    event: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
    read_failed: bool,
}

enum PrepareFailure {
    Unsupported(String),
    Failed(String),
}

enum PreparedDispatch {
    Bridged {
        _library: Library,
        dispatcher: *mut c_void,
        operation: Retained<AnyObject>,
    },
    Legacy {
        _library: Library,
        connection: i32,
        move_windows: unsafe extern "C" fn(i32, *const CFArray, u64),
        windows: CFRetained<CFArray<CFNumber>>,
        space: u64,
    },
}

impl PreparedDispatch {
    fn dispatch(self) {
        match self {
            Self::Bridged {
                _library,
                dispatcher,
                operation,
            } => {
                let perform: unsafe extern "C" fn(*mut AnyObject) -> i64 =
                    unsafe { std::mem::transmute(dispatcher) };
                let _ = unsafe { perform(&*operation as *const AnyObject as *mut AnyObject) };
            }
            Self::Legacy {
                _library,
                connection,
                move_windows,
                windows,
                space,
            } => unsafe {
                move_windows(connection, windows.as_opaque(), space);
            },
        }
        // The private dispatcher is asynchronous. Keep the operation, loaded
        // framework and WindowServer connection alive while it is enqueued.
        thread::sleep(DISPATCH_LINGER);
    }
}

fn worker_request(window_ids: &[WindowId], space: SpaceId) -> Result<Vec<u8>, String> {
    if window_ids.is_empty() {
        return Err("window batch is empty".into());
    }
    if window_ids.len() > MAX_WINDOW_BATCH {
        return Err(format!(
            "window batch exceeds {MAX_WINDOW_BATCH} identifiers"
        ));
    }
    let request = WorkerRequest {
        version: PROTOCOL_VERSION,
        space: space.0,
        windows: window_ids.iter().map(|window_id| window_id.0).collect(),
    };
    let mut bytes =
        serde_json::to_vec(&request).map_err(|error| format!("encode worker request: {error}"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(crate) fn move_windows_to_space(
    window_ids: &[WindowId],
    space: SpaceId,
) -> WindowSpaceMoveOutcome {
    let Ok(request) = worker_request(window_ids, space) else {
        return WindowSpaceMoveOutcome::Failed;
    };
    let Ok(executable) = std::env::current_exe() else {
        return WindowSpaceMoveOutcome::Failed;
    };
    let mut command = Command::new(executable);
    command.arg(HIDDEN_WORKER_ARGUMENT);
    supervise_command(&mut command, &request, WORKER_TIMEOUT)
}

pub(super) fn run_if_requested() -> Option<ExitCode> {
    let mut arguments = std::env::args_os();
    let _executable = arguments.next();
    if arguments.next().as_deref() != Some(std::ffi::OsStr::new(HIDDEN_WORKER_ARGUMENT)) {
        return None;
    }
    if arguments.next().is_some() {
        return Some(ExitCode::FAILURE);
    }
    Some(run_worker())
}

fn run_worker() -> ExitCode {
    let mut input = Vec::new();
    let read_result = std::io::stdin()
        .take((MAX_PROTOCOL_BYTES + 1) as u64)
        .read_to_end(&mut input);
    if read_result.is_err() || input.len() > MAX_PROTOCOL_BYTES {
        let _ = emit_event("failed", Some("worker request exceeds protocol limit"));
        return ExitCode::FAILURE;
    }
    let Ok(text) = std::str::from_utf8(&input) else {
        let _ = emit_event("failed", Some("worker request is not UTF-8"));
        return ExitCode::FAILURE;
    };
    let mut lines = text.lines().filter(|line| !line.is_empty());
    let Some(line) = lines.next() else {
        let _ = emit_event("failed", Some("worker request is empty"));
        return ExitCode::FAILURE;
    };
    if lines.next().is_some() {
        let _ = emit_event("failed", Some("worker request has multiple frames"));
        return ExitCode::FAILURE;
    }
    let Ok(request) = serde_json::from_str::<WorkerRequest>(line) else {
        let _ = emit_event("failed", Some("worker request is malformed"));
        return ExitCode::FAILURE;
    };
    if request.version != PROTOCOL_VERSION {
        let _ = emit_event("failed", Some("worker protocol version is unsupported"));
        return ExitCode::FAILURE;
    }
    if request.windows.is_empty() || request.windows.len() > MAX_WINDOW_BATCH {
        let _ = emit_event("failed", Some("worker window batch is invalid"));
        return ExitCode::FAILURE;
    }

    let dispatch = match prepare_dispatch(&request) {
        Ok(dispatch) => dispatch,
        Err(PrepareFailure::Unsupported(reason)) => {
            let _ = emit_event("unsupported", Some(&reason));
            return ExitCode::SUCCESS;
        }
        Err(PrepareFailure::Failed(reason)) => {
            let _ = emit_event("failed", Some(&reason));
            return ExitCode::FAILURE;
        }
    };
    if emit_event("started", None).is_err() {
        return ExitCode::FAILURE;
    }
    dispatch.dispatch();
    match emit_event("dispatched", None) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn emit_event(event: &str, reason: Option<&str>) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(
        &mut stdout,
        &WorkerEvent {
            version: PROTOCOL_VERSION,
            event,
            reason,
        },
    )?;
    stdout.write_all(b"\n")?;
    stdout.flush()
}

fn prepare_dispatch(request: &WorkerRequest) -> Result<PreparedDispatch, PrepareFailure> {
    let library = unsafe { Library::new(SKYLIGHT_PATH) }
        .map_err(|error| PrepareFailure::Unsupported(format!("dlopen SkyLight: {error}")))?;
    let connection = unsafe {
        library
            .get::<unsafe extern "C" fn() -> i32>(b"SLSMainConnectionID\0")
            .ok()
            .map(|symbol| *symbol)
    };
    let legacy_move = unsafe {
        library
            .get::<unsafe extern "C" fn(i32, *const CFArray, u64)>(
                b"SLSMoveWindowsToManagedSpace\0",
            )
            .ok()
            .map(|symbol| *symbol)
    };

    match preflight_bridged_dispatch() {
        Ok(dispatcher) => {
            let operation = create_bridged_operation(request).map_err(PrepareFailure::Failed)?;
            Ok(PreparedDispatch::Bridged {
                _library: library,
                dispatcher,
                operation,
            })
        }
        Err(bridge_failure) => {
            let Some(connection) = connection else {
                return Err(PrepareFailure::Unsupported(format!(
                    "{bridge_failure}; SLSMainConnectionID unavailable"
                )));
            };
            let Some(move_windows) = legacy_move else {
                return Err(PrepareFailure::Unsupported(format!(
                    "{bridge_failure}; legacy SLSMoveWindowsToManagedSpace unavailable"
                )));
            };
            let numbers = request
                .windows
                .iter()
                .map(|window_id| CFNumber::new_i32(*window_id as i32))
                .collect::<Vec<_>>();
            let windows = CFArray::from_retained_objects(&numbers);
            Ok(PreparedDispatch::Legacy {
                _library: library,
                connection: unsafe { connection() },
                move_windows,
                windows,
                space: request.space,
            })
        }
    }
}

fn preflight_bridged_dispatch() -> Result<*mut c_void, String> {
    let dispatcher = macho_symbol(
        "/System/Library/PrivateFrameworks/SkyLight.framework",
        BRIDGED_MOVE_DISPATCHER,
    )
    .ok_or_else(|| "Mach-O dispatcher unavailable".to_string())?;
    let class = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation")
        .ok_or_else(|| "move operation class unavailable".to_string())?;
    let initializer = class
        .instance_method(objc2::sel!(initWithWindows:spaceID:))
        .ok_or_else(|| "move operation initializer unavailable".to_string())?;
    let encoding =
        unsafe { objc2::ffi::method_getTypeEncoding(initializer as *const objc2::runtime::Method) };
    if encoding.is_null() || unsafe { CStr::from_ptr(encoding) }.to_bytes() != b"@32@0:8@16Q24" {
        return Err("move operation initializer ABI changed".into());
    }
    Ok(dispatcher)
}

fn create_bridged_operation(request: &WorkerRequest) -> Result<Retained<AnyObject>, String> {
    let class = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation")
        .ok_or_else(|| "move operation class disappeared after preflight".to_string())?;
    let numbers = request
        .windows
        .iter()
        .map(|window_id| NSNumber::new_u32(*window_id))
        .collect::<Vec<_>>();
    let windows = NSArray::from_retained_slice(&numbers);
    let allocated = unsafe { objc2::ffi::class_createInstance(class, 0) };
    if allocated.is_null() {
        return Err("move operation allocation failed".into());
    }
    let operation: *mut AnyObject = unsafe {
        msg_send![
            allocated,
            initWithWindows: &*windows,
            spaceID: request.space
        ]
    };
    let Some(operation) = (unsafe { Retained::from_raw(operation) }) else {
        return Err("move operation initialization failed".into());
    };
    Ok(operation)
}

fn supervise_command(
    command: &mut Command,
    request: &[u8],
    timeout: Duration,
) -> WindowSpaceMoveOutcome {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let Ok(mut child) = command.spawn() else {
        return WindowSpaceMoveOutcome::Failed;
    };
    let Some(mut stdin) = child.stdin.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let request = request.to_vec();
    let writer = thread::spawn(move || stdin.write_all(&request).is_ok());
    let Some(stdout) = child.stdout.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let Some(stderr) = child.stderr.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let stdout_reader = thread::spawn(move || capture_output(stdout));
    let stderr_reader = thread::spawn(move || capture_output(stderr));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                kill_and_reap(&mut child);
                break failed_exit_status();
            }
            Ok(None) => thread::sleep(Duration::from_millis(5)),
            Err(_) => {
                kill_and_reap(&mut child);
                break failed_exit_status();
            }
        }
    };
    let _ = child.wait();
    let _ = writer.join();
    let stdout = stdout_reader.join().unwrap_or(CapturedOutput {
        bytes: Vec::new(),
        truncated: false,
        read_failed: true,
    });
    let _ = stderr_reader.join();

    classify_output(&stdout, status.success())
}

fn kill_and_reap(child: &mut std::process::Child) {
    let process_group = -(child.id() as i32);
    if unsafe { libc::kill(process_group, libc::SIGKILL) } != 0 {
        let _ = child.kill();
    }
    let _ = child.wait();
}

fn capture_output(mut reader: impl Read) -> CapturedOutput {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    let mut truncated = false;
    let mut read_failed = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let remaining = MAX_PROTOCOL_BYTES.saturating_sub(bytes.len());
                if count > remaining {
                    bytes.extend_from_slice(&buffer[..remaining]);
                    truncated = true;
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                read_failed = true;
                break;
            }
        }
    }
    CapturedOutput {
        bytes,
        truncated,
        read_failed,
    }
}

fn classify_output(output: &CapturedOutput, status_success: bool) -> WindowSpaceMoveOutcome {
    let mut started = false;
    let mut dispatched = false;
    let mut unsupported = false;
    let mut failed = false;
    let mut protocol_valid = !output.truncated && !output.read_failed;
    for line in output
        .bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let Ok(reply) = serde_json::from_slice::<WorkerReply>(line) else {
            protocol_valid = false;
            break;
        };
        if reply.version != PROTOCOL_VERSION {
            protocol_valid = false;
            break;
        }
        match reply.event.as_str() {
            "started" if !started && !dispatched && !unsupported && !failed => started = true,
            "dispatched" if started && !dispatched && !unsupported && !failed => dispatched = true,
            "unsupported" if !started && !dispatched && !unsupported && !failed => {
                unsupported = true
            }
            "failed" if !started && !dispatched && !unsupported && !failed => failed = true,
            _ => {
                protocol_valid = false;
                break;
            }
        }
    }
    if !protocol_valid {
        return if started {
            WindowSpaceMoveOutcome::Indeterminate
        } else {
            WindowSpaceMoveOutcome::Failed
        };
    }
    if dispatched {
        WindowSpaceMoveOutcome::Dispatched
    } else if unsupported && status_success {
        WindowSpaceMoveOutcome::Unsupported
    } else if started {
        WindowSpaceMoveOutcome::Indeterminate
    } else {
        WindowSpaceMoveOutcome::Failed
    }
}

fn failed_exit_status() -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    std::process::ExitStatus::from_raw(1 << 8)
}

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

#[allow(deprecated)]
fn macho_symbol(image_suffix: &str, wanted_symbol: &str) -> Option<*mut c_void> {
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
                continue;
            }
            let header_prefix = std::slice::from_raw_parts(header, MACH_HEADER_64_SIZE);
            let commands_size = read_u32(header_prefix, 20)? as usize;
            if commands_size > MAX_LOAD_COMMANDS_SIZE {
                continue;
            }
            let image_size = MACH_HEADER_64_SIZE.checked_add(commands_size)?;
            let image = std::slice::from_raw_parts(header, image_size);
            let metadata = parse_macho_metadata(image)?;
            let slide = libc::_dyld_get_image_vmaddr_slide(index);
            let linkedit_start = add_slide(metadata.linkedit.vmaddr, slide)?;
            let linkedit_size = usize::try_from(metadata.linkedit.filesize).ok()?;
            if linkedit_start == 0 || linkedit_size == 0 {
                continue;
            }
            let linkedit = std::slice::from_raw_parts(linkedit_start as *const u8, linkedit_size);
            let address = macho_symbol_from_image(image, linkedit, wanted_symbol.as_bytes())?;
            return Some(add_slide(address, slide)? as *mut c_void);
        }
    }
    None
}

fn add_slide(address: u64, slide: isize) -> Option<usize> {
    let address = usize::try_from(address).ok()?;
    if slide >= 0 {
        address.checked_add(slide as usize)
    } else {
        address.checked_sub(slide.unsigned_abs())
    }
}

fn parse_macho_metadata(image: &[u8]) -> Option<MachoMetadata> {
    if image.len() < MACH_HEADER_64_SIZE || read_u32(image, 0)? != MH_MAGIC_64 {
        return None;
    }
    let command_count = read_u32(image, 16)?;
    let commands_size = read_u32(image, 20)? as usize;
    let commands_end = MACH_HEADER_64_SIZE.checked_add(commands_size)?;
    if commands_end > image.len() || command_count as usize > commands_size / 8 {
        return None;
    }

    let mut linkedit = None;
    let mut symtab = None;
    let mut executable_ranges = Vec::new();
    let mut cursor = MACH_HEADER_64_SIZE;
    for _ in 0..command_count {
        let cmd = read_u32(image, cursor)?;
        let cmdsize = read_u32(image, cursor.checked_add(4)?)? as usize;
        let next = cursor.checked_add(cmdsize)?;
        if cmdsize < 8 || next > commands_end {
            return None;
        }
        let command = image.get(cursor..next)?;
        match cmd {
            LC_SEGMENT_64 => {
                if cmdsize < SEGMENT_COMMAND_64_SIZE {
                    return None;
                }
                let segment = parse_segment_command(command)?;
                segment.fileoff.checked_add(segment.filesize)?;
                if command[8..24].split(|byte| *byte == 0).next()? == b"__LINKEDIT"
                    && (segment.filesize > segment.vmsize || linkedit.replace(segment).is_some())
                {
                    return None;
                }
                let initprot = read_u32(command, 60)?;
                if initprot & VM_PROT_EXECUTE != 0 && segment.vmsize != 0 {
                    let end = segment.vmaddr.checked_add(segment.vmsize)?;
                    executable_ranges.push((segment.vmaddr, end));
                }
            }
            LC_SYMTAB => {
                if cmdsize < SYMTAB_COMMAND_SIZE {
                    return None;
                }
                let table = SymbolTable {
                    symoff: read_u32(command, 8)?,
                    nsyms: read_u32(command, 12)?,
                    stroff: read_u32(command, 16)?,
                    strsize: read_u32(command, 20)?,
                };
                if symtab.replace(table).is_some() {
                    return None;
                }
            }
            _ => {}
        }
        cursor = next;
    }
    if cursor != commands_end {
        return None;
    }
    Some(MachoMetadata {
        linkedit: linkedit?,
        symtab: symtab?,
        executable_ranges,
    })
}

fn parse_segment_command(command: &[u8]) -> Option<LinkeditSegment> {
    Some(LinkeditSegment {
        vmaddr: read_u64(command, 24)?,
        vmsize: read_u64(command, 32)?,
        fileoff: read_u64(command, 40)?,
        filesize: read_u64(command, 48)?,
    })
}

fn macho_symbol_from_image(image: &[u8], linkedit: &[u8], wanted_symbol: &[u8]) -> Option<u64> {
    let metadata = parse_macho_metadata(image)?;
    let linkedit_size = usize::try_from(metadata.linkedit.filesize).ok()?;
    if linkedit.len() < linkedit_size {
        return None;
    }
    let symtab = metadata.symtab;
    let symoff = u64::from(symtab.symoff)
        .checked_sub(metadata.linkedit.fileoff)
        .and_then(|offset| usize::try_from(offset).ok())?;
    let stroff = u64::from(symtab.stroff)
        .checked_sub(metadata.linkedit.fileoff)
        .and_then(|offset| usize::try_from(offset).ok())?;
    let symbols_size = (symtab.nsyms as usize).checked_mul(NLIST_64_SIZE)?;
    let symbols_end = symoff.checked_add(symbols_size)?;
    let strings_end = stroff.checked_add(symtab.strsize as usize)?;
    if symbols_end > linkedit_size || strings_end > linkedit_size {
        return None;
    }
    let symbols = linkedit.get(symoff..symbols_end)?;
    let strings = linkedit.get(stroff..strings_end)?;

    for index in 0..symtab.nsyms as usize {
        let offset = index.checked_mul(NLIST_64_SIZE)?;
        let entry = symbols.get(offset..offset.checked_add(NLIST_64_SIZE)?)?;
        let n_strx = read_u32(entry, 0)? as usize;
        let n_type = *entry.get(4)?;
        let n_sect = *entry.get(5)?;
        let n_value = read_u64(entry, 8)?;
        if n_type & N_STAB != 0
            || n_type & N_TYPE != N_SECT
            || n_sect == 0
            || !metadata
                .executable_ranges
                .iter()
                .any(|(start, end)| *start <= n_value && n_value < *end)
            || n_strx >= strings.len()
        {
            continue;
        }
        let name = strings.get(n_strx..)?;
        let name_end = name.iter().position(|byte| *byte == 0)?;
        if &name[..name_end] == wanted_symbol {
            return Some(n_value);
        }
    }
    None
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
mod tests {
    use super::*;
    use spool_domain::{SpaceId, WindowId};
    use std::fs;
    use std::path::PathBuf;
    use std::time::Instant;

    #[test]
    fn spawn_failure_is_failed_without_killing_the_caller() {
        let mut command = Command::new("/definitely/missing/spool-worker");

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_millis(100),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Failed);
        // Reaching this assertion proves the process supervising the worker survived.
        assert!(std::process::id() > 0);
    }

    #[test]
    fn clean_preflight_rejection_is_unsupported() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"unsupported\"}'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Unsupported);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn started_then_dispatched_is_reported_as_dispatched() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n%s\\n' '{\"version\":1,\"event\":\"started\"}' '{\"version\":1,\"event\":\"dispatched\"}'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Dispatched);
    }

    #[test]
    fn clean_pre_dispatch_failure_is_failed() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"failed\",\"reason\":\"prepare failed\"}'; exit 1",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Failed);
    }

    #[test]
    fn malformed_protocol_after_started_is_indeterminate() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n%s\\n' '{\"version\":1,\"event\":\"started\"}' '{bad}'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn invalid_utf8_after_started_is_indeterminate() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; printf '\\377\\n'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn invalid_utf8_before_started_is_failed() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "cat >/dev/null; printf '\\377\\n'"]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Failed);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn signal_after_started_is_indeterminate_without_killing_the_caller() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; kill -SEGV $$",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        // Reaching this assertion proves the caller survived a worker signal.
        assert!(std::process::id() > 0);
    }

    #[test]
    fn timeout_after_started_kills_and_reaps_the_worker() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; sleep 5; printf '%s\\n' '{\"version\":1,\"event\":\"dispatched\"}'",
        ]);
        let started = Instant::now();

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_millis(150),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(std::process::id() > 0);
    }

    #[test]
    fn oversized_stdout_after_started_is_indeterminate() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; dd if=/dev/zero bs=1024 count=70 2>/dev/null | tr '\\000' a",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(2),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn full_window_batch_is_passed_to_one_worker_request() {
        let request_path = temp_path("request");
        let request = worker_request(&[WindowId(41), WindowId(7), WindowId(99)], SpaceId(8))
            .expect("valid batch");
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat > \"$1\"; printf '%s\\n' '{\"version\":1,\"event\":\"unsupported\"}'",
            "spool-worker-test",
            request_path.to_str().unwrap(),
        ]);

        let outcome = supervise_command(&mut command, &request, Duration::from_secs(1));

        assert_eq!(outcome, WindowSpaceMoveOutcome::Unsupported);
        let captured: serde_json::Value =
            serde_json::from_slice(&fs::read(&request_path).unwrap()).unwrap();
        assert_eq!(captured["version"], 1);
        assert_eq!(captured["space"], 8);
        assert_eq!(captured["windows"], serde_json::json!([41, 7, 99]));
        let _ = fs::remove_file(request_path);
    }

    fn temp_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "spool-window-worker-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
}

#[cfg(test)]
mod macho_tests {
    use super::*;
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
            Some(WANTED_ADDRESS)
        );
    }

    #[test]
    fn rejects_macho_with_command_table_past_header_slice() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, 20, IMAGE_SIZE as u32);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_zero_length_load_command() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, TEXT_CMD + 4, 0);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_linkedit_file_larger_than_mapping() {
        let (mut image, linkedit) = valid_fixture();
        write_u64(&mut image, LINKEDIT_CMD + 48, 0x300);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_table_outside_linkedit() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, SYMTAB_CMD + 8, 0x400);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_name_outside_string_table() {
        let (image, mut linkedit) = valid_fixture();
        write_u32(&mut linkedit, 16, STRINGS_SIZE as u32);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_address_outside_executable_segment() {
        let (image, mut linkedit) = valid_fixture();
        write_u64(&mut linkedit, 24, 0x9000);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_without_section_type() {
        let (image, mut linkedit) = valid_fixture();
        linkedit[20] = 0x01;

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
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
