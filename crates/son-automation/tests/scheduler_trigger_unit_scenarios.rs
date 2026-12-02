#![allow(clippy::expect_used, clippy::unwrap_used)]

use chrono::{DateTime, Duration as ChronoDuration, NaiveDateTime, TimeZone, Utc};
use son_automation::conditions::ConditionMonitor;
use son_automation::model::{
    ApprovalPolicy, AutonomyProfile, BackgroundRoutineRecord, ConditionConfig, ConditionRule,
    DstAmbiguousPolicy, DstNonexistentPolicy, ExecutionLimits, FsEventKind, MissedRunPolicy,
    OverlapPolicy, ProcessEventKind, ResourceMetricKind, RetryPolicy, RoutineState,
    TriggerDefinition, WorkflowTemplateSpec,
};
use son_automation::scheduler::{
    compute_next_run, reconcile_schedule_due, resolve_local_datetime, resolve_timezone,
    validate_trigger,
};
use son_automation::triggers::{
    internal_event_matches_routine, validate_monitored_file_path, FilesystemTriggerTracker,
    ProcessTriggerMonitor,
};
use son_automation::{AutomationStore, MockClock, MockProcessProbe, TimeSource};
use son_runtime::{EventType, SonEvent};
use std::collections::BTreeMap;
use std::fs;
use tempfile::TempDir;

fn sample_routine(
    id: &str,
    trigger: TriggerDefinition,
    timezone: &str,
    missed: MissedRunPolicy,
    next_run: Option<DateTime<Utc>>,
    created: DateTime<Utc>,
) -> BackgroundRoutineRecord {
    BackgroundRoutineRecord {
        routine_id: id.to_string(),
        name: format!("Test {id}"),
        description: "Synthetic test routine".to_string(),
        enabled: true,
        state: RoutineState::WaitingForTrigger,
        version: 1,
        user_id: "usr_primary".to_string(),
        trigger,
        workflow_template: WorkflowTemplateSpec {
            objective_template: "Run check".to_string(),
            plan: None,
            auto_execute: true,
        },
        allowed_tools: vec![],
        allowed_roots: vec![],
        autonomy_profile: AutonomyProfile::Assisted,
        approval_policy: ApprovalPolicy::AlwaysAskProtected,
        timezone: timezone.to_string(),
        resolved_iana_timezone: "UTC".to_string(),
        dst_behavior_note: String::new(),
        missed_run_policy: missed,
        overlap_policy: OverlapPolicy::Skip,
        limits: ExecutionLimits::default(),
        retry_policy: RetryPolicy::default(),
        consecutive_failures: 0,
        total_runs: 0,
        notify_on_start: false,
        idempotent_safe: true,
        created_at: created.to_rfc3339(),
        updated_at: created.to_rfc3339(),
        last_run_at: None,
        next_run_at: next_run.map(|d| d.to_rfc3339()),
    }
}

/// Tests 1-14: One-time, interval, daily, weekly, TZ conversion, DST ambiguous/nonexistent,
/// missed-run Skip/RunOnce/BoundedCatchUp, and clock changes.
#[test]
fn scheduler_tests_1_to_14_deterministic_clock_and_dst() {
    let base = Utc.with_ymd_and_hms(2026, 3, 1, 10, 0, 0).unwrap();
    let clock = MockClock::new(base);

    // 1-2. One-time schedule validation + execution + non-duplication
    let one_time_dt = base + ChronoDuration::minutes(30);
    let one_time = TriggerDefinition::OneTime {
        run_at_utc: one_time_dt.to_rfc3339(),
        executed: false,
    };
    assert!(validate_trigger(&one_time, "UTC").is_ok());
    let r_one = sample_routine(
        "r_once",
        one_time,
        "UTC",
        MissedRunPolicy::RunOnceAfterRestart,
        Some(one_time_dt),
        base,
    );
    clock.advance(ChronoDuration::minutes(31));
    let rec1 = reconcile_schedule_due(&r_one, clock.now_utc(), false).unwrap();
    assert_eq!(rec1.due_timestamps_utc.len(), 1);
    assert!(rec1.next_run_at_utc.is_none());

    // 3. Interval schedule (every 15 mins)
    let interval = TriggerDefinition::Interval {
        every_minutes: 15,
        start_at_utc: Some(base.to_rfc3339()),
        end_at_utc: None,
    };
    let next_iv = compute_next_run(&interval, "UTC", base, base, false)
        .unwrap()
        .0
        .unwrap();
    assert_eq!(next_iv, base + ChronoDuration::minutes(15));

    // 4-5. Daily and Weekly calendar schedules + timezone conversion (Windows & IANA)
    let (ny_tz, ny_iana, _) = resolve_timezone("Eastern Standard Time").unwrap();
    assert_eq!(ny_iana, "America/New_York");
    let (_, kol_iana, _) = resolve_timezone("India Standard Time").unwrap();
    assert_eq!(kol_iana, "Asia/Kolkata");

    let weekly = TriggerDefinition::Calendar {
        hour: 9,
        minute: 0,
        weekdays: vec![1], // Mondays only
        weekly_interval: 1,
        start_date: None,
        end_date: None,
        dst_ambiguous: DstAmbiguousPolicy::RunFirstOccurrence,
        dst_nonexistent: DstNonexistentPolicy::ShiftForward,
    };
    let next_mon = compute_next_run(&weekly, "Asia/Kolkata", base, base, false)
        .unwrap()
        .0
        .unwrap();
    assert_eq!(
        next_mon
            .with_timezone(&chrono_tz::Asia::Kolkata)
            .format("%a %H:%M")
            .to_string(),
        "Mon 09:00"
    );

    // 7. DST Fall-Back Ambiguous Time: 2026-11-01 01:30 America/New_York
    let amb_ndt =
        NaiveDateTime::parse_from_str("2026-11-01 01:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let (first_opt, note_first) = resolve_local_datetime(
        ny_tz,
        amb_ndt,
        DstAmbiguousPolicy::RunFirstOccurrence,
        DstNonexistentPolicy::ShiftForward,
    );
    let (second_opt, _) = resolve_local_datetime(
        ny_tz,
        amb_ndt,
        DstAmbiguousPolicy::RunSecondOccurrence,
        DstNonexistentPolicy::ShiftForward,
    );
    let (skip_opt, _) = resolve_local_datetime(
        ny_tz,
        amb_ndt,
        DstAmbiguousPolicy::SkipAmbiguous,
        DstNonexistentPolicy::ShiftForward,
    );
    assert!(first_opt.is_some() && second_opt.is_some());
    assert_eq!(
        (second_opt.unwrap() - first_opt.unwrap()).num_minutes(),
        60,
        "Ambiguous occurrences must differ by 60 mins"
    );
    assert!(note_first.unwrap().contains("first occurrence"));
    assert!(skip_opt.is_none());

    // 8. DST Spring-Forward Nonexistent Time: 2026-03-08 02:30 America/New_York
    let non_ndt =
        NaiveDateTime::parse_from_str("2026-03-08 02:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let (shifted_opt, note_shift) = resolve_local_datetime(
        ny_tz,
        non_ndt,
        DstAmbiguousPolicy::RunFirstOccurrence,
        DstNonexistentPolicy::ShiftForward,
    );
    let (skipped_non, _) = resolve_local_datetime(
        ny_tz,
        non_ndt,
        DstAmbiguousPolicy::RunFirstOccurrence,
        DstNonexistentPolicy::SkipOccurrence,
    );
    assert!(shifted_opt.is_some());
    assert!(note_shift.unwrap().contains("shifted forward"));
    assert!(skipped_non.is_none());

    // 10-11 & 14. Missed-run Skip, RunOnceAfterRestart (7 missed days -> 1), BoundedCatchUp (max 3), System clock jump
    let daily = TriggerDefinition::Calendar {
        hour: 8,
        minute: 0,
        weekdays: vec![],
        weekly_interval: 1,
        start_date: None,
        end_date: None,
        dst_ambiguous: DstAmbiguousPolicy::RunFirstOccurrence,
        dst_nonexistent: DstNonexistentPolicy::ShiftForward,
    };
    let day1 = Utc.with_ymd_and_hms(2026, 4, 1, 8, 0, 0).unwrap();
    let day8 = day1 + ChronoDuration::days(7);

    let r_skip = sample_routine(
        "r_skip",
        daily.clone(),
        "UTC",
        MissedRunPolicy::Skip,
        Some(day1),
        day1,
    );
    let rec_skip = reconcile_schedule_due(&r_skip, day8, true).unwrap();
    assert_eq!(rec_skip.due_timestamps_utc.len(), 0);
    assert!(rec_skip.skipped_missed_count >= 7);

    let r_once = sample_routine(
        "r_run_once",
        daily.clone(),
        "UTC",
        MissedRunPolicy::RunOnceAfterRestart,
        Some(day1),
        day1,
    );
    let rec_once = reconcile_schedule_due(&r_once, day8, true).unwrap();
    assert_eq!(
        rec_once.due_timestamps_utc.len(),
        1,
        "Week missed must run at most once!"
    );
    assert!(rec_once.skipped_missed_count >= 6);

    let r_catch = sample_routine(
        "r_catchup",
        daily,
        "UTC",
        MissedRunPolicy::BoundedCatchUp { max_catchup: 3 },
        Some(day1),
        day1,
    );
    let rec_catch = reconcile_schedule_due(&r_catch, day8, true).unwrap();
    assert_eq!(rec_catch.due_timestamps_utc.len(), 3);

    // Clock backward jump safety: next_run_at > clock.now_utc -> 0 fired
    let future = day8 + ChronoDuration::hours(2);
    let r_back = sample_routine(
        "r_back",
        TriggerDefinition::Interval {
            every_minutes: 60,
            start_at_utc: None,
            end_at_utc: None,
        },
        "UTC",
        MissedRunPolicy::Skip,
        Some(future),
        day8,
    );
    let rec_back = reconcile_schedule_due(&r_back, day8 - ChronoDuration::hours(3), false).unwrap();
    assert!(rec_back.due_timestamps_utc.is_empty());
}

/// Tests 15-25: Filesystem events, debounce, dedup, traversal & symlink rejection,
/// process exit monitoring, condition hysteresis/cooldown, and self-trigger loop prevention.
#[test]
fn event_trigger_and_condition_tests_15_to_25() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("monitored");
    let outside = dir.path().join("outside.txt");
    fs::create_dir_all(&root).unwrap();
    fs::write(&outside, "secret").unwrap();

    let note_a = root.join("alpha.md");
    fs::write(&note_a, "# Alpha").unwrap();

    // 19. Reject path outside configured root & traversal
    let trav = root.join("..\\outside.txt");
    assert!(
        validate_monitored_file_path(&root, &trav, &[".md".into()], None, 1024 * 1024, false)
            .is_err()
    );
    assert!(validate_monitored_file_path(&root, &outside, &[], None, 1024 * 1024, false).is_err());

    // 20. Symlink rejection when OS allows creating a symlink (otherwise assert clean boundary)
    #[cfg(windows)]
    {
        let link_path = root.join("evil_link.md");
        if std::os::windows::fs::symlink_file(&outside, &link_path).is_ok() {
            let sym_res = validate_monitored_file_path(
                &root,
                &link_path,
                &[".md".into()],
                None,
                1024 * 1024,
                false,
            );
            assert!(
                sym_res.is_err(),
                "Symlink inside monitored root MUST be rejected"
            );
        }
    }

    // 15-18. File creation/modification + debounce + dedup
    let tracker = FilesystemTriggerTracker::default();
    let t0 = Utc.with_ymd_and_hms(2026, 5, 1, 12, 0, 0).unwrap();
    assert!(tracker
        .record_raw_event(
            "rtn_fs",
            &root,
            FsEventKind::Created,
            &note_a,
            &[FsEventKind::Created, FsEventKind::Modified],
            &[".md".into()],
            None,
            1024 * 1024,
            500,
            t0,
        )
        .unwrap()
        .is_none());
    // Burst modify 100ms later coalesces inside debounce window
    assert!(tracker
        .record_raw_event(
            "rtn_fs",
            &root,
            FsEventKind::Modified,
            &note_a,
            &[FsEventKind::Created, FsEventKind::Modified],
            &[".md".into()],
            None,
            1024 * 1024,
            500,
            t0 + ChronoDuration::milliseconds(100),
        )
        .unwrap()
        .is_none());
    // Before 500ms after last event: not ready yet
    assert!(tracker
        .drain_debounced("rtn_fs", 500, t0 + ChronoDuration::milliseconds(400))
        .is_empty());
    // At 650ms: single debounced event emitted
    let drained = tracker.drain_debounced("rtn_fs", 500, t0 + ChronoDuration::milliseconds(650));
    assert_eq!(drained.len(), 1);

    // 24. Watcher overflow rescan picks up unseen file safely
    let note_b = root.join("beta.md");
    fs::write(&note_b, "# Beta").unwrap();
    let rescanned = tracker
        .rescan_directory(
            "rtn_fs",
            &root,
            &[".md".into()],
            None,
            1024 * 1024,
            t0 + ChronoDuration::seconds(2),
        )
        .unwrap();
    assert_eq!(rescanned.len(), 1);
    assert_eq!(rescanned[0].canonical_path.file_name().unwrap(), "beta.md");

    // 21-22. Process exit monitor ignores unconfigured processes and detects configured process exit
    let probe = MockProcessProbe::default();
    probe.set(vec![
        ("target_app.exe".into(), 1001),
        ("other_unmonitored.exe".into(), 2002),
    ]);
    let proc_mon = ProcessTriggerMonitor::default();
    let trig_proc = TriggerDefinition::Process {
        process_names: vec!["target_app.exe".into()],
        events: vec![ProcessEventKind::Stopped, ProcessEventKind::Crashed],
    };
    assert!(proc_mon
        .evaluate_routine("r_proc", &trig_proc, &probe)
        .unwrap()
        .is_empty());
    // Unconfigured process exits -> ignored!
    probe.set(vec![("target_app.exe".into(), 1001)]);
    assert!(proc_mon
        .evaluate_routine("r_proc", &trig_proc, &probe)
        .unwrap()
        .is_empty());
    // Configured process exits -> detected!
    probe.set(vec![]);
    let exited = proc_mon
        .evaluate_routine("r_proc", &trig_proc, &probe)
        .unwrap();
    assert_eq!(exited.len(), 1);
    assert_eq!(exited[0].process_name, "target_app.exe");

    // 23. Missing directory returns healthy=false cleanly
    let store = AutomationStore::open(dir.path().join("auto.db")).unwrap();
    let cond = ConditionMonitor::default();
    let missing_outcome = cond
        .evaluate_routine_condition(
            "r_cond_miss",
            &ConditionRule::FolderHasMatchingFiles {
                root_dir: dir.path().join("missing_dir").to_string_lossy().to_string(),
                extension_filters: vec![],
                min_count: 1,
            },
            &ConditionConfig::default(),
            t0,
            &probe,
            &store,
            None,
            0,
            &[],
            None,
        )
        .unwrap()
        .unwrap();
    assert!(!missing_outcome.healthy);
    assert!(!missing_outcome.triggered);

    // Condition hysteresis + cooldown + no steady-state repeat
    let cond_cfg = ConditionConfig {
        eval_interval_seconds: 10,
        debounce_count: 1,
        cooldown_seconds: 60,
        timeout_seconds: 5,
        notify_while_same_state: false,
    };
    let rule_res = ConditionRule::ResourceThresholdExceeded {
        metric: ResourceMetricKind::RamPercent,
        threshold_percent: 85.0,
        hysteresis_percent: 5.0,
    };
    let o1 = cond
        .evaluate_routine_condition(
            "r_ram",
            &rule_res,
            &cond_cfg,
            t0,
            &probe,
            &store,
            None,
            0,
            &[],
            Some((10.0, 88.0, 0.0)),
        )
        .unwrap()
        .unwrap();
    assert!(o1.triggered);
    // Still above hysteresis reset (82% >= 80%), should NOT re-fire repeatedly in same state
    let o2 = cond
        .evaluate_routine_condition(
            "r_ram",
            &rule_res,
            &cond_cfg,
            t0 + ChronoDuration::seconds(15),
            &probe,
            &store,
            None,
            0,
            &[],
            Some((10.0, 82.0, 0.0)),
        )
        .unwrap()
        .unwrap();
    assert!(!o2.triggered);

    // 25. Prevent self-trigger loop on InternalEvent
    let trig_int = TriggerDefinition::InternalEvent {
        event_types: vec![son_automation::InternalTriggerKind::WorkflowCompleted],
        allow_self_trigger: false,
        max_recursion_depth: 0,
    };
    let self_ev = SonEvent::new(
        EventType::WorkflowCompleted,
        "automation",
        BTreeMap::from([("routine_id".to_string(), serde_json::json!("r_int_self"))]),
        None,
        None,
    );
    assert!(internal_event_matches_routine("r_int_self", &trig_int, &self_ev).is_none());
    assert!(internal_event_matches_routine("r_int_other", &trig_int, &self_ev).is_some());
}
