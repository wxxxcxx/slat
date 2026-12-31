use super::io::{
    OUTPUT_CHANNEL_CAPACITY, OutputCollector, READER_FINALIZATION_TIMEOUT, capture_stdout,
    drain_stderr, map_outcome,
};
use slat_platform_api::legacy::WindowSpaceMoveOutcome;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub(in crate::window_space_worker) fn supervise_command(
    command: &mut Command,
    request: &[u8],
    timeout: Duration,
) -> WindowSpaceMoveOutcome {
    let deadline = Instant::now() + timeout;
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
    let _writer = thread::spawn(move || {
        use std::io::Write;
        stdin.write_all(&request).is_ok()
    });
    let Some(stdout) = child.stdout.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let Some(stderr) = child.stderr.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let (sender, receiver) = mpsc::sync_channel(OUTPUT_CHANNEL_CAPACITY);
    let stdout_sender = sender.clone();
    let _stdout_reader = thread::spawn(move || capture_stdout(stdout, stdout_sender));
    let _stderr_reader = thread::spawn(move || drain_stderr(stderr, sender));

    let mut status = None;
    let mut output = OutputCollector::new(receiver);
    let mut timed_out = false;
    loop {
        output.drain_available();
        if output.has_dispatched_cleanly() {
            let _reaper = thread::spawn(move || reap_lingering_child(child, deadline));
            return WindowSpaceMoveOutcome::Dispatched;
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit_status)) => status = Some(exit_status),
                Ok(None) => {}
                Err(_) => {
                    timed_out = true;
                    break;
                }
            }
        }
        if status.is_some() && output.is_finished() {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            timed_out = true;
            break;
        }
        output.wait_for_event_until((now + Duration::from_millis(5)).min(deadline));
    }

    if timed_out || status.is_none() || !output.is_finished() {
        kill_and_reap(&mut child);
        output.wait_for_readers_after_reap(READER_FINALIZATION_TIMEOUT);
    }

    let success =
        status.is_some_and(|status| status.success()) && !timed_out && output.is_finished();
    map_outcome(output.classify(success))
}

fn reap_lingering_child(mut child: std::process::Child, deadline: Instant) {
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill_and_reap(&mut child);
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                kill_and_reap(&mut child);
                return;
            }
        }
    }
}

fn kill_and_reap(child: &mut std::process::Child) {
    let process_group = -(child.id() as i32);
    if unsafe { libc::kill(process_group, libc::SIGKILL) } != 0 {
        let _ = child.kill();
    }
    let _ = child.wait();
    #[cfg(test)]
    super::hook::notify_delayed_stdout_reader_reaped();
}
