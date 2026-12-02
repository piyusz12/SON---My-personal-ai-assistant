#![allow(clippy::expect_used, clippy::unwrap_used)]

use son_windows::{
    AudioVolumeController, ControlledShellRunner, NativeProcessManager, OfficeDocFormat,
    SafeFilesystem, SystemMonitor, UiaClient, WindowManager,
};
use std::path::Path;

#[tokio::test]
async fn windows_tiers_filesystem_openxml_shell_and_uia_work_cleanly() {
    let dir = tempfile::tempdir().unwrap();

    // Tier 1: System snapshot + Window list + Approved process allowlist
    let sys = SystemMonitor::snapshot();
    assert!(sys.ram_total_bytes > 0);
    assert!(sys.cpu_logical_cores > 0);
    let wins = WindowManager::list_open_windows("");
    for w in wins.iter().take(5) {
        assert!(!w.title.is_empty());
        assert_ne!(w.hwnd, 0);
        // Verified owning / inner UWP PID attribution exists on enumerated windows
        let _ = (
            &w.class_name,
            w.resolved_pid,
            &w.process_name,
            w.is_uwp_frame,
        );
    }
    let procs = NativeProcessManager::list_processes(10);
    assert!(!procs.is_empty());
    assert!(AudioVolumeController::set_volume_percent(101).is_err());

    // Tier 1: Filesystem + OpenXML .xlsx/.docx/.pptx generation inside TempDir
    let xlsx = dir.path().join("report.xlsx");
    let docx = dir.path().join("notes.docx");
    let pptx = dir.path().join("deck.pptx");

    SafeFilesystem::create_office_document(
        &xlsx.display().to_string(),
        "Metrics",
        "Metric,Value\nRustLOC,13131",
        OfficeDocFormat::Xlsx,
    )
    .unwrap();
    SafeFilesystem::create_office_document(
        &docx.display().to_string(),
        "Doc",
        "SON Rust Report",
        OfficeDocFormat::Docx,
    )
    .unwrap();
    SafeFilesystem::create_office_document(
        &pptx.display().to_string(),
        "Slides",
        "Slide 1 Content",
        OfficeDocFormat::Pptx,
    )
    .unwrap();
    assert!(xlsx.is_file() && docx.is_file() && pptx.is_file());

    // Tier 2: Controlled shell git status in C:\AI\SON
    let runner = ControlledShellRunner::default();
    let git_out = runner
        .git_status(Path::new(r"C:\AI\SON"))
        .await
        .expect("git status executes cleanly");
    assert_eq!(git_out.exit_code, 0);

    // Tier 3: Structured error on missing UIA window (zero panic / clean COM uninit)
    let uia_res = UiaClient::new().inspect_window("__SON_NONEXISTENT_WINDOW__", 10);
    assert!(uia_res.is_err());
}
