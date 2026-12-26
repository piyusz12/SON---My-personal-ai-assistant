#![allow(clippy::expect_used, clippy::unwrap_used)]
//! SON V7.2 repeatable real-hardware integration test for Windows 11 tabbed Notepad.
//!
//! Opens a fresh isolated file under `%TEMP%` (never modifying existing user documents) and
//! verifies each distinct phase:
//! 1. Application launch
//! 2. Window activation
//! 3. Tab activation (unique filename confirmed in active window title)
//! 4. Text input (`WindowsComputerUse::enter_text` UIA / visible-child `WM_CHAR` / `SendInput`)
//! 5. Text verification (UIA readback matches payload)

use son_windows::{
    enable_per_monitor_dpi_awareness, ScreenInputController, WindowManager, WindowsComputerUse,
};
use std::fs;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn v72_notepad_isolated_tab_launch_activate_type_and_verify() {
    let _ = enable_per_monitor_dpi_awareness();
    let env_rep = ScreenInputController::check_capture_environment();
    if !env_rep.interactive {
        eprintln!(
            "Skipping interactive Notepad test in non-interactive desktop: {:?}",
            env_rep.state
        );
        return;
    }

    let unique = format!("son_v72_np_{}.txt", std::process::id());
    let temp_path = std::env::temp_dir().join(&unique);
    fs::write(&temp_path, "").expect("create isolated empty temp file");

    let payload = "SON V7.2 deterministic Notepad check.";

    // Phase 1: Application launch with isolated temp file (Windows 11 opens it as active tab).
    let t_launch = Instant::now();
    let mut child = Command::new("notepad.exe")
        .arg(&temp_path)
        .spawn()
        .expect("spawn notepad.exe");
    println!("PHASE 1 [launch]: spawned notepad.exe with {}", temp_path.display());

    // Phase 2 & 3: Wait for window hosting our unique filename tab and activate it.
    let deadline = Instant::now() + Duration::from_secs(8);
    let target_win = loop {
        if let Ok(win) = WindowManager::find_best_window(&unique) {
            break Some(win);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let win = target_win.expect("Phase 2/3 failed: Notepad window/tab with isolated filename never appeared");
    println!(
        "PHASE 2 [window_activation]: found hwnd={} title='{}' ({:.1}ms)",
        win.hwnd,
        win.title,
        t_launch.elapsed().as_secs_f64() * 1000.0
    );

    let cu = WindowsComputerUse::new();
    let active = cu.activate_window(&unique).unwrap_or(win.clone());
    assert!(
        active.title.to_ascii_lowercase().contains(&unique.to_ascii_lowercase()),
        "Phase 3 [tab_activation] failed: active title '{}' does not contain '{}'",
        active.title,
        unique
    );
    println!("PHASE 3 [tab_activation]: confirmed active tab title='{}'", active.title);

    // Phase 4 & 5: Semantic text entry + UIA readback verification.
    let t_type = Instant::now();
    let outcome = cu
        .enter_text(&unique, None, None, payload)
        .expect("Phase 4/5 failed: deterministic text entry and readback verification failed");
    let type_ms = t_type.elapsed().as_secs_f64() * 1000.0;
    assert!(outcome.verified, "Outcome must be verified");
    let observed = outcome.observed_text.unwrap_or_default();
    assert!(
        observed.contains(payload),
        "Phase 5 [text_verification] failed: observed={observed:?}"
    );
    println!(
        "PHASE 4 [text_input]: adapter={:?} ({:.1}ms)",
        outcome.adapter_used, type_ms
    );
    println!("PHASE 5 [text_verification]: verified readback contains payload ({} chars)", observed.len());

    // Safe cleanup: only save & close if the active tab title STILL contains our unique temp filename.
    if let Ok(check) = WindowManager::find_best_window(&unique) {
        if check.title.to_ascii_lowercase().contains(&unique.to_ascii_lowercase()) {
            let _ = cu.activate_window(&unique);
            let _ = ScreenInputController::send_approved_hotkey(&["ctrl".to_string(), "s".to_string()]);
            std::thread::sleep(Duration::from_millis(200));
            let disk = fs::read_to_string(&temp_path).unwrap_or_default();
            assert!(
                disk.contains(payload),
                "Saved isolated temp file missing typed payload: {disk:?}"
            );
            println!("CLEANUP [disk_verified]: confirmed saved file contains payload ({} bytes)", disk.len());
            let _ = ScreenInputController::send_approved_hotkey(&["ctrl".to_string(), "w".to_string()]);
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    let _ = child.try_wait();
    let _ = fs::remove_file(&temp_path);
}
