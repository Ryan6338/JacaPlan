use jacaplan_core::{
    Command, Session,
    engineering::{
        Edit,
        handoff::{Check, Decision, Disposition, Person, Request, Submission},
        verification::{EvidenceLink, Outcome},
    },
};

#[test]
fn scoped_verification_exception_keeps_the_reviewed_revision_and_prior_results() {
    let initial =
        jacaplan_formats::parse_native(include_bytes!("fixtures/kestrel-hardware.jplan")).unwrap();
    let mut session = Session::new(initial.clone()).unwrap();
    let (&activity, _) = initial
        .engineering
        .verification_activities()
        .first_key_value()
        .unwrap();
    let scope = initial
        .evidence_scope(&Check::Verification(activity))
        .unwrap();
    let reviewer = Person {
        name: "Test lead".into(),
        account: None,
    };
    let author = Person {
        name: "Test engineer".into(),
        account: None,
    };
    let date = chrono::NaiveDate::from_ymd_opt(2026, 7, 7).unwrap();
    let key = "b".repeat(32);
    let submit = Request::Submit(Box::new(Submission {
        key: key.clone(),
        scope: scope.clone(),
        reviewer: reviewer.clone(),
        evidence: EvidenceLink {
            label: "Verified continuity record".into(),
            url: "https://example.invalid/retest/evt-c".into(),
            observation: None,
        },
        note: "Pin measurements, revision C".into(),
    }));
    let edit = |r, actor| {
        Command::Engineering(Edit::EvidenceHandoff {
            request: Box::new(r),
            actor,
            date,
        })
    };
    session
        .execute(edit(submit.clone(), author.clone()))
        .unwrap();
    session.execute(edit(submit, author.clone())).unwrap();
    assert_eq!(session.plan().engineering.handoffs().len(), 1);
    assert_eq!(
        session.plan().engineering.verification_runs(),
        initial.engineering.verification_runs()
    );
    let decision = Decision {
        submission: key.clone(),
        scope: Some(scope.clone()),
        evidence_revision: session.plan().evidence_revision(&scope.check),
        disposition: Disposition::Exception,
        rationale: "Test lead accepts the recorded continuity deviation for revision C".into(),
    };
    let first = session.plan().clone();
    assert!(
        session
            .execute(edit(Request::Review(Box::new(decision.clone())), author))
            .is_err()
    );
    let mut stale = decision.clone();
    stale.evidence_revision = "older comparison".into();
    assert!(
        session
            .execute(edit(Request::Review(Box::new(stale)), reviewer.clone()))
            .is_err()
    );
    assert_eq!(session.plan(), &first);
    let review = Request::Review(Box::new(decision));
    session
        .execute(edit(review.clone(), reviewer.clone()))
        .unwrap();
    let after = session.plan().clone();
    session.execute(edit(review, reviewer)).unwrap();
    assert_eq!(session.plan(), &after);
    let receipt = after.engineering.handoffs()[&key]
        .reviewed
        .as_ref()
        .unwrap();
    let result = &after.engineering.verification_runs()[&receipt.result.unwrap()];
    assert!(
        matches!(&result.outcome,Outcome::Exception{approved_by,..} if approved_by=="Test lead")
    );
    assert_eq!(result.activity, activity);
    assert_eq!(
        scope.verification,
        Some(initial.engineering.verification_activities()[&activity].scope)
    );
    for (id, run) in initial.engineering.verification_runs() {
        assert_eq!(after.engineering.verification_runs().get(id), Some(run));
    }
    assert_eq!(after.engineering.gates(), initial.engineering.gates());
    assert_eq!(after.baseline, initial.baseline);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("review.jplan");
    jacaplan_formats::save_native(&path, &after).unwrap();
    let native: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(native["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(jacaplan_formats::open_native(&path).unwrap(), after);
}
