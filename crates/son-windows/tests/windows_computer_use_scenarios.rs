#![allow(clippy::expect_used, clippy::unwrap_used)]

use son_windows::{ComputerUseError, ScreenInputController, WindowManager, WindowsComputerUse};
use tempfile::TempDir;

struct NotepadCleanupGuard {
    window_hint: String,
}

impl Drop for NotepadCleanupGuard {
    fn drop(&mut self) {
        if let Ok(win) = WindowManager::find_best_window(&self.window_hint) {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &win.resolved_pid.to_string(), "/F", "/T"])
                .output();
        }
    }
}

#[test]
fn windows_scenarios_1_to_10_notepad_discovery_uia_capture_and_failures() {
    let cu = WindowsComputerUse::new();

    // 1. Discover Notepad & host applications dynamically
    let caps = cu.probe_installed_applications();
    let notepad_cap = caps
        .iter()
        .find(|c| c.app_key == "notepad")
        .expect("notepad probe entry");
    assert!(notepad_cap.installed, "Notepad expected on Windows 11");

    // 10. Permission failure on unapproved executable
    let perm_err = cu.launch_application("__unapproved_malware_exe__", &[], None);
    assert!(matches!(
        perm_err,
        Err(ComputerUseError::PermissionDenied(_))
    ));

    // 8 (pre-check). Closed / missing window raises Unavailable
    let missing_win = cu.inspect_window("__son_closed_app_xyz_99__", 20);
    assert!(matches!(missing_win, Err(ComputerUseError::Unavailable(_))));

    // Only run interactive GUI Notepad steps if an active interactive console desktop exists
    let env_rep = ScreenInputController::check_capture_environment();
    if !env_rep.interactive {
        eprintln!(
            "Skipping interactive GUI Notepad typing/capture in non-interactive session: {}",
            env_rep.detail
        );
        return;
    }

    let dir = TempDir::new().expect("tempdir");
    let note_file = dir.path().join("son_v4_1_notepad_test.txt");
    std::fs::write(&note_file, "").unwrap();
    let hint = "son_v4_1_notepad_test".to_string();
    let _guard = NotepadCleanupGuard {
        window_hint: hint.clone(),
    };

    // 2. Launch Notepad with isolated temp file tab
    let (_pid, win_opt) = cu
        .launch_application(
            "notepad",
            &[note_file.to_string_lossy().into_owned()],
            Some("Notepad"),
        )
        .expect("launch notepad");
    assert!(win_opt.is_some(), "Expected Notepad window after launch");
    let query = if WindowManager::find_best_window(&hint).is_ok() {
        hint.as_str()
    } else {
        "Notepad"
    };

    // 3. Activate Notepad window
    let activated = cu.activate_window(query).expect("activate notepad");
    assert!(
        activated
            .process_name
            .to_ascii_lowercase()
            .contains("notepad")
            || activated.title.to_ascii_lowercase().contains("notepad")
    );

    // 4. Inspect its UI Automation tree
    let inspected = cu.inspect_window(query, 60).expect("inspect UIA tree");
    assert!(inspected.supports_uia && inspected.element_count > 0);

    // 9. Handle a missing UI element cleanly
    let missing_el = cu.click_element(
        query,
        Some("__nonexistent_aid__"),
        Some("__nonexistent_btn__"),
    );
    assert!(matches!(
        missing_el,
        Err(ComputerUseError::ElementNotFound(_))
    ));

    // 5 & 6. Enter text into document via UIA + read back resulting text to verify
    let sample_text = "SON V4.1 Windows UIA test entry";
    let typed = cu
        .enter_text(query, None, None, sample_text)
        .expect("enter text in Notepad");
    assert!(typed.verified);

    let read_back = cu
        .read_visible_text(query, None, None)
        .expect("read text back");
    assert!(read_back.verified);
    assert!(
        read_back
            .observed_text
            .as_deref()
            .unwrap_or_default()
            .contains(sample_text),
        "Expected UIA readback to contain entered text, got: {:?}",
        read_back.observed_text
    );

    // 7. Capture window screenshot
    let shot = dir.path().join("notepad_capture.jpg");
    let (_cap_win, saved_path, bytes) = cu
        .capture_window_to_file(query, &shot)
        .expect("capture notepad window");
    assert!(saved_path.is_file() && bytes > 500);

    // 8. Close this dedicated Notepad instance cleanly & verify closed-application detection
    if let Ok(win) = WindowManager::find_best_window(query) {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &win.resolved_pid.to_string(), "/F", "/T"])
            .output();
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
    let after_close = cu.inspect_window(&hint, 20);
    assert!(matches!(after_close, Err(ComputerUseError::Unavailable(_))));
}
