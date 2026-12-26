//! Real-hardware benchmark comparing Windows Graphics Capture (WGC) vs GDI BitBlt.

use son_windows::{
    capture_live_target_with_backend, enumerate_monitors, is_wgc_supported, CaptureBackendKind,
    LiveCaptureTarget, WindowManager,
};
use std::time::Instant;

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn bench_target(label: &str, target: &LiveCaptureTarget, backend: CaptureBackendKind, iters: usize) {
    let mut times = Vec::with_capacity(iters);
    let mut bytes_sum = 0usize;
    let mut fails = 0usize;
    let mut last_err = String::new();
    let mut res_dim = (0u32, 0u32);
    let mut actual_backend = backend.as_str().to_string();

    for _ in 0..iters {
        let t0 = Instant::now();
        match capture_live_target_with_backend(target, 1280, 72, &[], Some(backend)) {
            Ok(frame) => {
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
                bytes_sum += frame.jpeg_bytes.len();
                res_dim = (frame.width, frame.height);
                actual_backend = frame.backend.as_str().to_string();
            }
            Err(e) => {
                fails += 1;
                last_err = e.to_string();
            }
        }
    }

    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let avg_bytes = if times.is_empty() {
        0
    } else {
        bytes_sum / times.len()
    };
    println!(
        "{label} | req={} | actual={} | ok={}/{} | fail={} | res={}x{} | min={:.2}ms | med={:.2}ms | p95={:.2}ms | max={:.2}ms | avg_kb={:.1}{}",
        backend.as_str(),
        actual_backend,
        times.len(),
        iters,
        fails,
        res_dim.0,
        res_dim.1,
        times.first().copied().unwrap_or(0.0),
        percentile(&times, 0.50),
        percentile(&times, 0.95),
        times.last().copied().unwrap_or(0.0),
        avg_bytes as f64 / 1024.0,
        if fails > 0 {
            format!(" | last_err={last_err}")
        } else {
            String::new()
        }
    );
}

fn main() {
    println!("dpi_aware_v2={}", son_windows::enable_per_monitor_dpi_awareness());
    println!("wgc_supported={}", is_wgc_supported());
    let monitors = enumerate_monitors();
    for m in &monitors {
        println!(
            "monitor[{}]: {} primary={} bounds={}x{} hmonitor={} scale={}% wgc={}",
            m.index,
            m.device_name,
            m.is_primary,
            m.bounds.width(),
            m.bounds.height(),
            m.hmonitor,
            m.scale_percent,
            m.is_wgc_supported
        );
    }
    if let Some(w) = WindowManager::get_active_window() {
        println!(
            "active_window: hwnd={} proc='{}' title='{}' bounds={}x{}",
            w.hwnd,
            w.process_name,
            w.title,
            w.bounds.width(),
            w.bounds.height()
        );
    } else {
        println!("active_window: None");
    }

    bench_target(
        "primary_desktop",
        &LiveCaptureTarget::PrimaryDesktop,
        CaptureBackendKind::GdiBitBlt,
        15,
    );
    bench_target(
        "primary_desktop",
        &LiveCaptureTarget::PrimaryDesktop,
        CaptureBackendKind::WindowsGraphicsCapture,
        15,
    );
    bench_target(
        "active_window",
        &LiveCaptureTarget::ActiveWindow,
        CaptureBackendKind::GdiBitBlt,
        10,
    );
    bench_target(
        "active_window",
        &LiveCaptureTarget::ActiveWindow,
        CaptureBackendKind::WindowsGraphicsCapture,
        10,
    );
}
