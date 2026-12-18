use super::*;
use std::sync::Mutex;

const ZERO: Duration = Duration::ZERO;
const CALL: Request = Request {
    estimated_input: 1,
    max_output: 1,
    images: 0,
};
const PROFILES: [Profile; 3] = [Profile::Quick, Profile::Deep, Profile::Comprehensive];

fn optional(id: u32) -> Work {
    Work::Supplement(id.to_string())
}

fn restore(ledger: &Ledger) -> Ledger {
    serde_json::from_slice(&serde_json::to_vec(ledger).unwrap()).unwrap()
}

#[test]
fn research_boundaries() {
    for (profile, comments, pages, depth, candidates, kept, retries, recovery, edits) in [
        (Profile::Quick, 10, 3, 1, 8, 1, 1, 60, 1),
        (Profile::Deep, 30, 8, 2, 40, 2, 2, 180, 2),
        (Profile::Comprehensive, 30, 8, 2, 100, 4, 3, 360, 3),
    ] {
        let mut l = Ledger::new(profile, 0, CALL, ZERO);
        let skip = Err(Denied::SkipOptional);
        assert_eq!(l.charge(ZERO, Research::Page { depth: depth + 1 }), skip);
        for _ in 0..pages {
            l.charge(ZERO, Research::Page { depth }).unwrap();
        }
        assert_eq!(l.charge(ZERO, Research::Page { depth: 1 }), skip);
        l.charge(ZERO, Research::Comments(comments)).unwrap();
        assert_eq!(l.charge(ZERO, Research::Comments(1)), skip);
        l.charge(ZERO, Research::Candidates(candidates)).unwrap();
        assert_eq!(l.charge(ZERO, Research::Candidates(1)), skip);
        for _ in 0..kept {
            l.charge(ZERO, Research::Keep("a")).unwrap();
        }
        assert_eq!(l.charge(ZERO, Research::Keep("a")), skip);
        l.charge(ZERO, Research::Keep("b")).unwrap();
        for _ in 0..retries {
            l.charge(ZERO, Research::Retry("seek")).unwrap();
        }
        assert_eq!(l.charge(ZERO, Research::Retry("seek")), skip);
        l.charge(ZERO, Research::Retry("other")).unwrap();
        for _ in 0..edits {
            l.charge(ZERO, Research::ExtraEdit).unwrap();
        }
        assert_eq!(l.charge(ZERO, Research::ExtraEdit), skip);
        let wait = Duration::from_secs(recovery);
        l.charge(ZERO, Research::Recovery(wait)).unwrap();
        l.tick(wait).unwrap();
        assert_eq!(l.active(), wait);
        assert_eq!(
            l.charge(wait, Research::Recovery(Duration::from_secs(1))),
            skip
        );
        for work in [Work::Annotation("a".into()), Work::Freshness("x".into())] {
            let result = l.reserve(wait, &[(work, CALL)]);
            if profile == Profile::Quick {
                assert_eq!(result, Err(Denied::SkipOptional));
            } else {
                result.unwrap();
            }
        }
        assert!(!l.incomplete());
    }
}

#[test]
fn calls_tokens_images_and_review_share_one_balance() {
    for (profile, calls, tokens, images) in [
        (Profile::Quick, 16, 60_000, 4),
        (Profile::Deep, 64, 240_000, 20),
        (Profile::Comprehensive, 128, 480_000, 40),
    ] {
        let review = Request { images: 1, ..CALL };
        let mut l = Ledger::new(profile, 0, review, ZERO);
        let batch: Vec<_> = (0..calls).map(|id| (optional(id), CALL)).collect();
        assert_eq!(l.reserve(ZERO, &batch), Err(Denied::SkipOptional));
        l.reserve(ZERO, &batch[1..]).unwrap();
        assert_eq!(l.with_review().calls, calls);
        let mut l = Ledger::new(profile, 0, review, ZERO);
        let exact = Request {
            estimated_input: tokens - 102,
            max_output: 100,
            images: images - 1,
        };
        for over in [
            Request {
                max_output: 101,
                ..exact
            },
            Request { images, ..exact },
            Request {
                estimated_input: u64::MAX,
                ..exact
            },
        ] {
            assert_eq!(
                l.reserve(ZERO, &[(optional(0), over)]),
                Err(Denied::SkipOptional)
            );
            assert_eq!(l.usage(), Usage::default());
        }
        let t = l.reserve(ZERO, &[(optional(0), exact)]).unwrap()[0];
        l.finish(ZERO, t, true, None, Price::Unknown).unwrap();
        let r = l.reserve_review(ZERO).unwrap();
        assert!(!l.reviewed());
        l.finish(ZERO, r, true, None, Price::Unknown).unwrap();
        assert!(l.reviewed());
        assert_eq!(
            l.usage(),
            Usage {
                calls: 2,
                tokens,
                images
            }
        );
        assert_eq!(l.usage(), l.with_review());
    }
}

#[test]
fn retries_charge_every_attempt_once_and_reconcile_usage() {
    for (profile, retries) in PROFILES.into_iter().zip([1, 2, 3]) {
        let mut l = Ledger::new(profile, 0, CALL, ZERO);
        let batch = [(
            optional(0),
            Request {
                estimated_input: 100,
                max_output: 50,
                images: 1,
            },
        )];
        for i in 0..=retries {
            let t = l.reserve(ZERO, &batch).unwrap()[0];
            assert_eq!(l.reserve(ZERO, &batch), Err(Denied::AlreadyStartedOrDone));
            assert_eq!(l.usage().tokens, i * 60 + 150);
            assert_eq!(l.attempts()[i as usize].price, Price::Unknown);
            l.finish(ZERO, t, false, Some((55, 5)), Price::EstimatedMicrousd(1))
                .unwrap();
            assert_eq!(
                l.finish(ZERO, t, false, None, Price::Unknown),
                Err(Denied::InvalidTicket)
            );
            assert_eq!(l.usage().tokens, (i + 1) * 60);
            assert_eq!(l.usage().images, (i + 1) as u32);
        }
        assert_eq!(l.reserve(ZERO, &batch), Err(Denied::SkipOptional));
        let review = l.reserve_review(ZERO).unwrap();
        l.finish(ZERO, review, false, None, Price::Unknown).unwrap();
        assert_eq!(l.with_review().calls, retries as u32 + 3);
        assert!(!l.reviewed());
        let retry = l.reserve_review(ZERO).unwrap();
        l.finish(ZERO, retry, true, None, Price::Unknown).unwrap();
        assert!(l.reviewed());
    }
}

#[test]
fn concurrent_batches_cannot_spend_the_same_review_balance() {
    let ledger = Mutex::new(Ledger::new(Profile::Quick, 0, CALL, ZERO));
    std::thread::scope(|s| {
        let reserve = |i| {
            ledger.lock().unwrap().reserve(
                ZERO,
                &[
                    (optional(i), Request { images: 2, ..CALL }),
                    (optional(i + 1), Request { images: 1, ..CALL }),
                ],
            )
        };
        let a = s.spawn(move || reserve(1));
        let b = s.spawn(move || reserve(3));
        let results = [a.join().unwrap(), b.join().unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(results.contains(&Err(Denied::SkipOptional)));
    });
    let ledger = ledger.into_inner().unwrap();
    assert_eq!(ledger.usage().images, 3);
    assert_eq!(ledger.usage().calls, 2);
}

#[test]
fn waits_count_once_and_paused_or_offline_time_is_free() {
    for (profile, minutes) in PROFILES.into_iter().zip([8, 25, 50]) {
        let mut l = Ledger::new(profile, 0, CALL, ZERO);
        let sec = Duration::from_secs;
        l.pause(sec(30)).unwrap();
        assert_eq!(l.reserve_review(sec(32)), Err(Denied::Paused));
        l.resume(profile, sec(4000)).unwrap();
        l.tick(sec(4030)).unwrap();
        assert_eq!(l.active(), sec(60));
        let mut l = restore(&l);
        assert_eq!(l.tick(ZERO), Err(Denied::Paused));
        l.resume(profile, ZERO).unwrap();
        let remaining = sec(minutes * 60 - 60);
        let almost = remaining - sec(1);
        assert_eq!(
            l.charge(almost, Research::Recovery(sec(2))),
            Err(Denied::SkipOptional)
        );
        l.tick(remaining).unwrap();
        assert_eq!(l.active(), sec(minutes * 60));
        assert_eq!(
            l.tick(remaining + Duration::from_millis(1)),
            Err(Denied::CheckpointRequired)
        );
        assert!(l.incomplete());
    }
}

#[test]
fn overruns_and_failed_mandatory_retries_cannot_bypass_review() {
    let mut l = Ledger::new(Profile::Quick, 0, Request { images: 5, ..CALL }, ZERO);
    assert!(l.incomplete());
    l.resume(Profile::Deep, ZERO).unwrap();
    let t = l.reserve(ZERO, &[(optional(1), CALL)]).unwrap()[0];
    assert_eq!(
        l.finish(
            ZERO,
            t,
            true,
            Some((240_000, 1)),
            Price::ReportedMicrousd(90)
        ),
        Err(Denied::CheckpointRequired)
    );
    assert_eq!(l.usage().tokens, 240_001);
    assert_eq!(l.reserve_review(ZERO), Err(Denied::CheckpointRequired));
    let mut l = Ledger::new(Profile::Quick, 0, CALL, ZERO);
    let r = l.reserve_review(ZERO).unwrap();
    l.finish(ZERO, r, false, None, Price::Unknown).unwrap();
    let r = l.reserve_review(ZERO).unwrap();
    assert_eq!(
        l.finish(ZERO, r, false, None, Price::Unknown),
        Err(Denied::CheckpointRequired)
    );
    assert_eq!(l.reserve_review(ZERO), Err(Denied::CheckpointRequired));
    assert!(!l.reviewed());
}

#[test]
fn inspect_quick_ledger() {
    let review = Request {
        estimated_input: 8_000,
        max_output: 2_000,
        images: 1,
    };
    let mut l = Ledger::new(Profile::Quick, 2, review, ZERO);
    println!("Quick review held: {:?}", l.with_review());
    let first = (
        Work::Transcript(0),
        Request {
            estimated_input: 38_000,
            max_output: 2_000,
            images: 0,
        },
    );
    let t = l.reserve(ZERO, std::slice::from_ref(&first)).unwrap()[0];
    l.finish(ZERO, t, true, Some((39_000, 1_000)), Price::Unknown)
        .unwrap();
    let request = Request {
        estimated_input: 5_000,
        max_output: 1,
        images: 1,
    };
    let batch = [(optional(1), request), (optional(2), request)];
    assert_eq!(l.reserve(ZERO, &batch), Err(Denied::SkipOptional));
    println!("Optional batch declined: 10002 tokens requested, 10000 available");
    assert_eq!(l.reserve_review(ZERO), Err(Denied::NotReadyForReview));
    let last = [(
        Work::Transcript(1),
        Request {
            estimated_input: 10_000,
            ..CALL
        },
    )];
    assert_eq!(l.reserve(ZERO, &last), Err(Denied::CheckpointRequired));
    let mut l = restore(&l);
    assert!(l.incomplete());
    assert_eq!(l.usage().tokens, 40_000);
    assert_eq!(
        l.resume(Profile::Quick, ZERO),
        Err(Denied::HigherProfileRequired)
    );
    println!("Restart incomplete: {:?}, same budget refused", l.usage());
    l.resume(Profile::Deep, ZERO).unwrap();
    assert_eq!(l.reserve(ZERO, &[first]), Err(Denied::AlreadyStartedOrDone));
    let t = l.reserve(ZERO, &last).unwrap()[0];
    l.finish(ZERO, t, true, None, Price::Unknown).unwrap();
    let review = l.reserve_review(ZERO).unwrap();
    l.finish(ZERO, review, true, None, Price::Unknown).unwrap();
    assert!(l.reviewed());
    assert_eq!(
        l.usage(),
        Usage {
            calls: 3,
            tokens: 60_001,
            images: 1
        }
    );
    println!(
        "Deep: finished only remaining transcript and review. {:?}",
        l.usage()
    );
}

#[test]
fn restored_inflight_work_keeps_its_charge_and_blocks_early_review() {
    let mut l = Ledger::new(Profile::Quick, 0, CALL, ZERO);
    let work = Work::Required("lesson".into());
    let batch = [(work.clone(), CALL)];
    assert_eq!(
        l.reserve(ZERO, &[(work.clone(), CALL), (optional(0), CALL)]),
        Err(Denied::InvalidWork)
    );
    assert_eq!(
        l.reserve(ZERO, &[(work.clone(), CALL), (work, CALL)]),
        Err(Denied::AlreadyStartedOrDone)
    );
    assert_eq!(l.usage(), Usage::default());
    l.charge(ZERO, Research::Comments(10)).unwrap();
    l.reserve(ZERO, &batch).unwrap();
    let mut l = restore(&l);
    let pending = l.pending().next().unwrap().0;
    assert_eq!(l.usage().calls, 1);
    l.resume(Profile::Quick, ZERO).unwrap();
    assert_eq!(
        l.charge(ZERO, Research::Comments(1)),
        Err(Denied::SkipOptional)
    );
    assert_eq!(l.reserve_review(ZERO), Err(Denied::NotReadyForReview));
    l.finish(ZERO, pending, false, None, Price::Unknown)
        .unwrap();
    assert_eq!(l.attempts()[0].tokens, Tokens::Estimated);
    assert_eq!(l.reserve_review(ZERO), Err(Denied::NotReadyForReview));
    let retry = l.reserve(ZERO, &batch).unwrap()[0];
    l.finish(ZERO, retry, true, Some((1, 1)), Price::ReportedMicrousd(5))
        .unwrap();
    assert_eq!(
        l.attempts()[1].tokens,
        Tokens::Reported {
            input: 1,
            output: 1
        }
    );
    assert_eq!(l.attempts()[1].price, Price::ReportedMicrousd(5));
    let review = l.reserve_review(ZERO).unwrap();
    assert_eq!(
        l.finish(Duration::from_secs(481), review, true, None, Price::Unknown),
        Err(Denied::CheckpointRequired)
    );
    assert!(!l.reviewed());
    assert_eq!(l.usage().calls, 3);
}

#[test]
fn frame_waits_and_retries_survive_restart_without_blocking_healthy_probes() {
    let mut ledger = Ledger::new(Profile::Quick, 0, CALL, ZERO);
    let initial = ledger.reserve_frame(ZERO, None).unwrap();
    assert_eq!(initial, Duration::from_secs(60));
    ledger.settle_frame(initial, Duration::from_secs(10));
    let retry = ledger.reserve_frame(ZERO, Some("502")).unwrap();
    assert_eq!(retry, Duration::from_secs(50));
    ledger.settle_frame(retry, Duration::from_secs(45));
    let mut resumed = restore(&ledger);
    resumed.resume(Profile::Quick, ZERO).unwrap();
    assert_eq!(
        resumed.reserve_frame(ZERO, Some("502")),
        Err(Denied::SkipOptional)
    );
    assert_eq!(
        resumed.reserve_frame(ZERO, None),
        Ok(Duration::from_secs(5))
    );
    // A crash before settlement must not grant the reserved wait again.
    let mut interrupted = restore(&resumed);
    interrupted.resume(Profile::Quick, ZERO).unwrap();
    assert_eq!(
        interrupted.reserve_frame(ZERO, Some("681")),
        Err(Denied::SkipOptional)
    );
    assert_eq!(interrupted.reserve_frame(ZERO, None), Ok(ZERO));
    let mut near_limit = Ledger::new(Profile::Quick, 0, CALL, ZERO);
    let now = Profile::Quick.limits().active - Duration::from_millis(100);
    assert_eq!(
        near_limit.reserve_frame(now, None),
        Ok(Duration::from_millis(100))
    );
}

#[test]
fn charge_actual_review_size_and_retry_unpublished_draft() {
    let mut l = Ledger::new(Profile::Quick, 0, CALL, ZERO);
    let review = Request {
        estimated_input: 300,
        max_output: 100,
        images: 0,
    };
    let ticket = l.reserve(ZERO, &[(Work::Review, review)]).unwrap()[0];
    l.finish(ZERO, ticket, true, None, Price::Unknown).unwrap();
    assert!(l.reviewed());
    l.discard_unpublished_review();
    assert!(!l.reviewed());
    assert_eq!(l.usage().tokens, 400);
    let retry = l.reserve(ZERO, &[(Work::Review, review)]).unwrap()[0];
    l.finish(ZERO, retry, true, None, Price::Unknown).unwrap();
    assert!(l.reviewed());
    assert_eq!(l.usage().tokens, 800);

    let mut l = Ledger::new(Profile::Quick, 0, CALL, ZERO);
    let oversized = Request {
        estimated_input: 60_000,
        ..review
    };
    assert_eq!(
        l.reserve(ZERO, &[(Work::Review, oversized)]),
        Err(Denied::CheckpointRequired)
    );
    assert!(l.attempts().is_empty());
}

#[test]
fn restored_pages_pay_recovery_and_never_reset_the_lower_cap() {
    let mut ledger = Ledger::new(Profile::Quick, 0, CALL, ZERO);
    let key = "https://docs.example.org/setup";
    assert_eq!(ledger.reserve_page(ZERO, key, 1, 1), Ok(None));
    let mut resumed = restore(&ledger);
    resumed.resume(Profile::Quick, ZERO).unwrap();
    let denied = Err(Denied::SkipOptional);
    assert_eq!(resumed.reserve_page(ZERO, "another", 1, 1), denied);
    assert_eq!(resumed.reserve_page(ZERO, key, 2, 1), denied);
    let held = resumed.reserve_page(ZERO, key, 1, 1).unwrap().unwrap();
    resumed.settle_frame(held, Duration::from_secs(2));
    assert_eq!(resumed.research.recovery, Duration::from_secs(2));
    assert_eq!(resumed.reserve_page(ZERO, key, 1, 1), denied);
    assert_eq!(resumed.research.pages, 1);
}
