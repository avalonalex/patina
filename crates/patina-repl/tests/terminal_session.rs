//! A session at a terminal, driven through a pseudo-terminal. The line editor
//! edits a terminal line itself, which it never does over a pipe, so these
//! claims cannot be made with one.

#![cfg(unix)]
// Unsafe code only in `open_pty` and `on_its_own_terminal`, the calls into
// libc (#698).
#![deny(unsafe_code)]

mod common;

use common::BOTH_BACKENDS;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// A pseudo-terminal: the side a test types into and reads the screen from,
/// and the terminal a child is given.
#[allow(unsafe_code)]
fn open_pty() -> (File, OwnedFd) {
    let (mut controller, mut terminal) = (0, 0);
    // SAFETY: openpty writes two descriptors into the given integers; the
    // name, settings and size are optional and left null.
    let result = unsafe {
        libc::openpty(
            &mut controller,
            &mut terminal,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(result, 0, "openpty: {}", std::io::Error::last_os_error());
    // SAFETY: both descriptors were just opened, and nothing else owns them.
    unsafe {
        (
            File::from_raw_fd(controller),
            OwnedFd::from_raw_fd(terminal),
        )
    }
}

/// Make the pseudo-terminal on the child's standard input its controlling
/// terminal, in a session of its own, so that a typed Ctrl-C is a SIGINT to
/// it, as at a real terminal.
#[allow(unsafe_code)]
fn on_its_own_terminal(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs in the child between fork and exec, after its
    // standard input is the terminal, and calls only `setsid` and `ioctl`,
    // which are async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// A child the test kills when it is done with it, however the test ends:
/// a session a failed assertion left running would outlive the test.
struct Session(Child);

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A session of the patina binary on a pseudo-terminal: the child, the
/// keyboard to type into, and the screen it writes, chunk by chunk, which is
/// not read while the lock is held.
fn start_session(
    dir: &Path,
    backend: &[&str],
    controlling: bool,
) -> (Session, File, mpsc::Receiver<Vec<u8>>, Arc<Mutex<()>>) {
    start_with(dir, backend, &[], controlling)
}

/// [`start_session`] with `env` set, or with a program among `args`.
fn start_with(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    controlling: bool,
) -> (Session, File, mpsc::Receiver<Vec<u8>>, Arc<Mutex<()>>) {
    let (controller, terminal) = open_pty();
    let mut command = common::patina_command(dir, args, env);
    command
        .env("TERM", "xterm")
        .stdin(Stdio::from(terminal.try_clone().unwrap()))
        .stdout(Stdio::from(terminal.try_clone().unwrap()))
        .stderr(Stdio::from(terminal));
    if controlling {
        on_its_own_terminal(&mut command);
    }
    let child = command.spawn().expect("failed to spawn patina binary");

    let keyboard = controller.try_clone().unwrap();
    let mut answers = controller.try_clone().unwrap();
    let mut reader = controller;
    let (sender, screen) = mpsc::channel();
    let paused = Arc::new(Mutex::new(()));
    let pause = Arc::clone(&paused);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        // Ends when the child is gone: the read fails or returns nothing.
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            let chunk = buf[..n].to_vec();
            // The editor may ask where the cursor is; say the corner.
            if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                let _ = answers.write_all(b"\x1b[1;1R");
            }
            if sender.send(chunk).is_err() {
                break;
            }
            drop(pause.lock());
        }
    });
    (Session(child), keyboard, screen, paused)
}

/// The child's exit status, waiting up to ten seconds for it to exit, or
/// `None` once it has been killed for not exiting.
fn exit_status(Session(child): &mut Session) -> Option<std::process::ExitStatus> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if started.elapsed() > Duration::from_secs(10) {
            child.kill().ok();
            child.wait().ok();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Terminal output with its escape sequences (colours, cursor movement)
/// removed, leaving the text a person would read.
fn text_of(output: &[u8]) -> String {
    let output = String::from_utf8_lossy(output);
    let mut text = String::new();
    let mut chars = output.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else {
            text.push(c);
        }
    }
    text
}

/// The text the child has written to the terminal so far, waiting up to ten
/// seconds for it to include `expected`.
fn screen_until(screen: &mpsc::Receiver<Vec<u8>>, seen: &mut Vec<u8>, expected: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !text_of(seen).contains(expected) {
        let left = deadline.saturating_duration_since(Instant::now());
        match screen.recv_timeout(left) {
            Ok(chunk) => seen.extend(chunk),
            Err(_) => break,
        }
    }
    text_of(seen)
}

/// Wait up to ten seconds for a prompt written after the last `after`.
fn prompt_after(screen: &mpsc::Receiver<Vec<u8>>, seen: &mut Vec<u8>, after: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = text_of(seen);
        let rest = text.rsplit(after).next().unwrap_or_default();
        if text.contains(after) && rest.contains("patina> ") {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        match screen.recv_timeout(left) {
            Ok(chunk) => seen.extend(chunk),
            Err(_) => panic!("no prompt after {after:?}:\n{text}"),
        }
    }
}

/// A form typed and then erased is gone: ending input on the empty line that
/// is left ends the session cleanly, rather than reporting — and running —
/// what was erased.
#[test]
fn a_form_erased_before_the_end_of_input_is_not_reported() {
    for backend in BOTH_BACKENDS {
        let dir = tempfile::tempdir().unwrap();
        let (mut child, mut keyboard, screen, _) = start_session(dir.path(), backend, false);

        let mut seen = Vec::new();
        screen_until(&screen, &mut seen, "patina> ");
        // A form that creates a file and one left open, entered as one line,
        // which the editor takes to be unfinished and keeps editing.
        keyboard
            .write_all(
                b"(call-with-output-file \"erased\" (lambda (p) (write-char #\\x p))) (define y\r",
            )
            .unwrap();
        screen_until(&screen, &mut seen, "(define y");
        // Erase all of it, then end input on the empty line.
        keyboard.write_all(&[0x7f; 100]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        keyboard.write_all(b"\x04").unwrap();

        let status = exit_status(&mut child);
        let output = screen_until(&screen, &mut seen, "Goodbye!");
        let status = status.unwrap_or_else(|| {
            panic!("{backend:?}: the session was still running after 10 s:\n{output}")
        });
        assert!(status.success(), "{backend:?}: {output}");
        assert!(output.contains("Goodbye!"), "{backend:?}: {output}");
        assert!(
            !output.contains("Unexpected end of input"),
            "{backend:?}: {output}"
        );
        assert!(
            !dir.path().join("erased").exists(),
            "{backend:?}: the erased form ran"
        );
    }
}

/// Ctrl-C while an evaluation runs interrupts it and returns to the prompt
/// (#701), on a terminal where a typed Ctrl-C is a SIGINT, as it is at a real
/// one. The session runs on, and Ctrl-C at the prompt still abandons the line
/// being typed, which the editor reads as a key.
#[test]
fn ctrl_c_interrupts_an_evaluation_and_returns_to_the_prompt() {
    for backend in BOTH_BACKENDS {
        let dir = tempfile::tempdir().unwrap();
        let (mut child, mut keyboard, screen, _) = start_session(dir.path(), backend, true);

        let mut seen = Vec::new();
        screen_until(&screen, &mut seen, "patina> ");
        keyboard.write_all(b"(let loop () (loop))\r").unwrap();
        // Long enough for the editor to hand the line over and the loop to
        // start; the interrupt is not lost if it comes earlier, but then it
        // would not test a running loop.
        std::thread::sleep(Duration::from_millis(500));
        keyboard.write_all(b"\x03").unwrap();
        let output = screen_until(&screen, &mut seen, "Error: interrupted");
        assert!(
            output.contains("Error: interrupted"),
            "{backend:?}: no interrupt reported:\n{output}"
        );

        // Back at the prompt: the session evaluates the next form.
        keyboard.write_all(b"(* 6 7)\r").unwrap();
        let output = screen_until(&screen, &mut seen, "42");
        assert!(output.contains("42"), "{backend:?}: {output}");

        // At the prompt, Ctrl-C abandons what is being typed, as before.
        // Once the prompt is back: until then the terminal echoes what is
        // typed itself, and Ctrl-C is a SIGINT (the next test's).
        prompt_after(&screen, &mut seen, "42");
        keyboard.write_all(b"(abandoned").unwrap();
        screen_until(&screen, &mut seen, "(abandoned");
        keyboard.write_all(b"\x03").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        keyboard.write_all(b"\x04").unwrap();

        let status = exit_status(&mut child);
        let output = screen_until(&screen, &mut seen, "Goodbye!");
        let status = status.unwrap_or_else(|| {
            panic!("{backend:?}: the session was still running after 10 s:\n{output}")
        });
        assert!(status.success(), "{backend:?}: {status}: {output}");
        assert!(!output.contains("abandoned)"), "{backend:?}: {output}");
    }
}

/// Ctrl-C typed after an evaluation has ended and before the prompt is back
/// leaves the session running (#1167). The screen is not read meanwhile, so
/// that on macOS the editor waits there, for the terminal to write out what
/// the evaluation wrote; Linux does not wait for that, and the key may come
/// at the prompt.
#[test]
fn ctrl_c_before_the_prompt_is_back_leaves_the_session_running() {
    for backend in BOTH_BACKENDS {
        let dir = tempfile::tempdir().unwrap();
        let (mut child, mut keyboard, screen, paused) = start_session(dir.path(), backend, true);

        let mut seen = Vec::new();
        screen_until(&screen, &mut seen, "patina> ");
        // The form writes 42 once it runs, when the editor has given the
        // terminal up, and goes on as the files appear.
        keyboard
            .write_all(
                b"(import (scheme write) (scheme file)) \
                  (let ((until (lambda (file) (let loop () (if (not (file-exists? file)) (loop))))))\
                  (display (* 6 7)) (flush-output-port) (until \"first\")\
                  (display (* 7 11)) (flush-output-port) (until \"second\") (* 9 11))\r",
            )
            .unwrap();
        let output = screen_until(&screen, &mut seen, "42");
        assert!(output.contains("42"), "{backend:?}: {output}");
        // The reader may be waiting in a read already: 77 ends that one, and
        // the lock keeps it from the next.
        let reading = paused.lock().unwrap();
        std::fs::write(dir.path().join("first"), "").unwrap();
        let output = screen_until(&screen, &mut seen, "77");
        assert!(output.contains("77"), "{backend:?}: {output}");
        std::fs::write(dir.path().join("second"), "").unwrap();
        // Long enough for the evaluation to end. On a slower machine Ctrl-C
        // interrupts it, and the prompt comes back all the same.
        std::thread::sleep(Duration::from_millis(300));
        keyboard.write_all(b"\x03").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        drop(reading);
        prompt_after(&screen, &mut seen, "77");

        keyboard.write_all(b"(* 7 13)\r").unwrap();
        prompt_after(&screen, &mut seen, "91");
        keyboard.write_all(b"\x04").unwrap();
        let status = exit_status(&mut child).expect("the session ended its input");
        assert!(status.success(), "{backend:?}: {status}");
    }
}

/// A program's read of a terminal waits for a line to be typed, as a session
/// does at its prompt, and each has its idle collection first (5e.6, #1057):
/// under a stress interval no run reaches, which collects at every wait and
/// nowhere else.
#[test]
fn a_wait_at_a_terminal_collects_first() {
    let program = "(import (scheme base) (scheme write)) (write (read-line)) (newline)";
    for backend in BOTH_BACKENDS {
        for (script, typed, answer) in [
            (Some("read.scm"), "typed\n", "\"typed\""),
            (None, "(* 6 7)\r", "42"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("read.scm"), program).unwrap();
            let args: Vec<&str> = backend.iter().copied().chain(script).collect();
            let env = [
                ("PATINA_GC_STRESS", "1000000000"),
                ("PATINA_GC_LOG", "gc.csv"),
            ];
            let (_child, mut keyboard, screen, _) = start_with(dir.path(), &args, &env, false);
            let started = Instant::now();
            loop {
                let log = std::fs::read_to_string(dir.path().join("gc.csv")).unwrap_or_default();
                if log.contains(",idle,") {
                    break;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "{args:?}: {log}"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            keyboard.write_all(typed.as_bytes()).unwrap();
            let text = screen_until(&screen, &mut Vec::new(), answer);
            assert!(text.contains(answer), "{args:?}: {text}");
        }
    }
}
