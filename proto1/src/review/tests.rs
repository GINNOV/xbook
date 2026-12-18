use super::*;
use anyhow::{Context, bail};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde_json::{Value, json};
use std::io::Cursor;

const SETUP: &str = "Open a disposable repository with hello.txt edited.";
const COMMAND: &str = "git add -- hello.txt";
const RESULT: &str = "Check that git status shows 1 staged file.";
const URL: &str = "See https://docs.example.org/staging";
const IMAGE: &str = "![[assets/status.png]] Staged";
const GAP: &str = "No keyboard shortcut shown.";
const PAGE: &str = "Préface\nOpen a disposable repository with hello.txt edited.\ngit add -- hello.txt\nCheck that git status shows 1 staged file.\nSee https://docs.example.org/staging\nOther topic";
const AUTHOR: &str = "Example documentation";

struct Fixture {
    revision: LessonRevision,
    sections: Vec<SectionRecord>,
    claims: Vec<ClaimRecord>,
    page: EvidenceRecord,
    file: Vec<u8>,
    frame: EvidenceRecord,
    png: Vec<u8>,
    extra: String,
}

fn span(line: &str) -> Locator {
    let start = PAGE.find(line).unwrap();
    Locator::Text {
        start_byte: start as u64,
        end_byte: (start + line.len()) as u64,
    }
}

impl Fixture {
    fn new() -> Result<Self> {
        let run_id = RunId::new()?;
        let revision_id = RevisionId::new()?;
        let capture = Capture {
            run_id,
            source_id: SourceId::X("99".into()),
            kind: EvidenceKind::Page,
            locator: span(PAGE.split_once('\n').unwrap().1),
            parent: None,
            outcome: Outcome::Complete,
        };
        let page = EvidenceRecord::new(
            capture.clone(),
            PAGE.split_once('\n').unwrap().1.as_bytes(),
            "page.md".to_string().try_into()?,
        )?;
        let mut png = Cursor::new(vec![]);
        RgbImage::from_fn(8, 4, |x, _| Rgb([if x >= 4 { 255u8 } else { 0 }, 0, 0]))
            .write_to(&mut png, ImageFormat::Png)?;
        let png = png.into_inner();
        let frame = EvidenceRecord::new(
            Capture {
                kind: EvidenceKind::Frame,
                locator: Locator::Whole,
                ..capture
            },
            &png,
            "assets/status.png".to_string().try_into()?,
        )?;
        let setup = SectionRecord {
            schema_version: V1,
            section_id: SectionId::new()?,
            prerequisites: vec![],
            objective: "Prepare the repository".into(),
            evidence: vec![page.fields().evidence_id.clone()],
            visual_needs: vec![],
            completion: Outcome::Complete,
            gaps: vec![],
        };
        let step = SectionRecord {
            section_id: SectionId::new()?,
            prerequisites: vec![setup.section_id],
            objective: "Stage a single file".into(),
            visual_needs: vec!["Staging status".into()],
            evidence: vec![
                page.fields().evidence_id.clone(),
                frame.fields().evidence_id.clone(),
            ],
            ..setup.clone()
        };
        let mut claims = vec![];
        for statement in [SETUP, COMMAND, RESULT, URL, IMAGE] {
            let (fields, original_locator) = if statement == IMAGE {
                (
                    frame.fields(),
                    Locator::Region {
                        x: 4,
                        y: 0,
                        width: 4,
                        height: 4,
                    },
                )
            } else {
                (page.fields(), span(statement))
            };
            claims.push(ClaimRecord {
                schema_version: V1,
                claim_id: ClaimId::new()?,
                section_id: if statement == SETUP {
                    setup.section_id
                } else {
                    step.section_id
                },
                statement: statement.into(),
                citations: vec![Citation {
                    evidence_id: fields.evidence_id.clone(),
                    original_locator,
                    hash: fields.hash.clone(),
                    attribution: AUTHOR.into(),
                }],
                verdict: Verdict::Unchecked,
                revision_id,
            });
        }
        let revision = LessonRevision {
            schema_version: V1,
            lesson_id: LessonId::new()?,
            run_id,
            revision_id,
            title: "Stage a file".into(),
            topics: vec![],
            tools: vec!["Git".into()],
            sections: vec![setup.section_id, step.section_id],
            claims: claims.iter().map(|c| c.claim_id).collect(),
            asset_hashes: [(frame.fields().path.clone(), frame.fields().hash.clone())].into(),
            generated_hashes: Default::default(),
            publication: PublicationState::Draft,
        };
        Ok(Self {
            revision,
            sections: vec![setup, step],
            claims,
            page,
            file: PAGE.as_bytes().into(),
            frame,
            png,
            extra: String::new(),
        })
    }

    fn run(&self, dir: &Path, ask: impl FnMut(&str) -> Result<String>) -> Result<Review> {
        let texts: Vec<_> = self
            .sections
            .iter()
            .map(|s| {
                let mut lines = self
                    .claims
                    .iter()
                    .filter(|c| c.section_id == s.section_id)
                    .map(|c| c.statement.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if Some(&s.section_id) == self.revision.sections.last() {
                    lines.push_str(&self.extra);
                }
                lines
            })
            .collect();
        let sections: Vec<_> = self
            .sections
            .iter()
            .zip(&texts)
            .map(|(record, text)| Section {
                record,
                text,
                optional_gaps: &[GAP],
            })
            .collect();
        let originals = [
            Original {
                record: &self.page,
                attribution: AUTHOR,
                file: &self.file,
            },
            Original {
                record: &self.frame,
                attribution: AUTHOR,
                file: &self.png,
            },
        ];
        let result = review(
            dir,
            Draft {
                source: &SourceId::X("99".into()),
                revision: &self.revision,
                sections: &sections,
                claims: &self.claims,
            },
            &originals,
            read_region,
            ask,
        )?;
        let stored: Value = serde_json::from_slice(&fs::read(dir.join("claims.json"))?)?;
        assert_eq!(stored, serde_json::to_value(&result)?);
        let report = fs::read_to_string(dir.join("x_99_quality_review.md"))?;
        for failure in result
            .factual
            .failures
            .iter()
            .chain(&result.educational.failures)
        {
            assert!(report.contains(failure) && failure.contains(" → "));
        }
        Ok(result)
    }
}

fn read_region(crop: &DynamicImage) -> Result<String> {
    ensure!(crop.width() == 4 && crop.height() == 4, "wrong crop");
    Ok(if crop.to_rgb8().pixels().all(|p| p.0 == [255, 0, 0]) {
        "Staged"
    } else {
        "Unstaged"
    }
    .into())
}

fn assessment(prompt: &str) -> Result<Value> {
    assert!(!prompt.contains("verdict"));
    let data: Value =
        serde_json::from_str(prompt.split_once("Data: ").context("missing input")?.1)?;
    let lesson = data["lesson"].as_str().unwrap();
    let setup_missing = lesson.contains(COMMAND) && data["earlier_objectives"] == json!([]);
    let observations = [
        ("accuracy", "Named file matches the example"),
        ("completeness", "Setup precedes staging"),
        ("readability", "Short actions"),
        ("reproducibility", "Result can be checked with status"),
        ("visuals", "Status caption at the step"),
        ("currency", "No version-specific UI dependency"),
        ("organisation", "Action precedes result"),
        ("attribution", "Documentation credited"),
        ("safety", "Disposable repository"),
    ];
    let checks: Vec<_> = observations
        .into_iter()
        .map(|(dimension, evidence)| {
            if setup_missing && dimension == "completeness" {
                json!({
                    "dimension": dimension, "passed": false,
                    "evidence": "No repository setup", "action": "Introduce the repository"
                })
            } else {
                json!({"dimension":dimension,"passed":true,"evidence":evidence,"action":""})
            }
        })
        .collect();
    let gaps = if lesson.contains(GAP) {
        vec![GAP]
    } else {
        vec![]
    };
    Ok(json!({"checks":checks,"nonessential_gaps":gaps}))
}
fn reviewer(prompt: &str) -> Result<String> {
    Ok(assessment(prompt)?.to_string())
}

struct Scratch(std::path::PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("review-{}", String::from(RunId::new()?)));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn disposable_lesson() -> Result<()> {
    let root = Scratch::new()?;
    let run = |case: &str,
               f: &Fixture,
               ask: fn(&str) -> Result<String>,
               facts: bool,
               teaches: bool,
               decision: Decision|
     -> Result<()> {
        let dir = root.0.join(case);
        let r = f.run(&dir, ask)?;
        println!(
            "{case}: factual={} educational={} decision={:?}",
            r.factual.passed(),
            r.educational.passed(),
            r.decision
        );
        assert_eq!(
            (r.factual.passed(), r.educational.passed(), r.decision),
            (facts, teaches, decision)
        );
        Ok(())
    };
    let mut missing = Fixture::new()?;
    missing.sections.remove(0);
    missing.claims.remove(0);
    missing.revision.sections.remove(0);
    missing.revision.claims.remove(0);
    run(
        "missing-setup",
        &missing,
        reviewer,
        true,
        false,
        Decision::Withheld,
    )?;
    let mut f = Fixture::new()?;
    f.claims[1].statement = "git add .".into();
    run(
        "altered-command",
        &f,
        reviewer,
        false,
        true,
        Decision::Withheld,
    )?;
    f.claims[1].statement = COMMAND.into();
    f.claims[4].statement = "![[invented.png]] Staged".into();
    run(
        "invented-image",
        &f,
        reviewer,
        false,
        true,
        Decision::Withheld,
    )?;
    f.claims[4].statement = IMAGE.into();
    run("complete", &f, reviewer, true, true, Decision::Reviewed)?;
    run(
        "unavailable",
        &f,
        |_| bail!("unavailable"),
        true,
        false,
        Decision::Withheld,
    )?;
    f.sections[1].completion = Outcome::Partial;
    f.sections[1].gaps.push(GAP.into());
    run("hidden-gap", &f, reviewer, true, false, Decision::Withheld)?;
    f.extra = format!("\nGap: {GAP}");
    run(
        "optional-gap",
        &f,
        reviewer,
        true,
        true,
        Decision::ReviewedWithDisclosures,
    )?;
    let optional = fs::read_to_string(root.0.join("optional-gap/x_99_quality_review.md"))?;
    assert!(optional.contains(GAP));
    let first = root.0.join("missing-setup");
    assert!(f.run(&first, reviewer).is_err());
    assert!(
        fs::read_to_string(first.join("x_99_quality_review.md"))?.contains("No repository setup")
    );
    if std::env::var("KEEP_REVIEW").as_deref() == Ok("1") {
        println!("Review artifacts: {}", root.0.display());
        std::mem::forget(root);
    }
    Ok(())
}

#[test]
fn citations_must_still_resolve_to_the_exact_original() -> Result<()> {
    let root = Scratch::new()?;
    let reject = |case: &str, change: fn(&mut Fixture), reason: &str| -> Result<()> {
        let mut f = Fixture::new()?;
        for c in &mut f.claims {
            c.verdict = Verdict::Supported;
        }
        change(&mut f);
        let result = f.run(&root.0.join(case), reviewer)?;
        assert_eq!(result.decision, Decision::Withheld, "{case}");
        assert!(
            result.factual.failures.iter().any(|s| s.contains(reason)),
            "{case} {:?}",
            result.factual
        );
        assert!(
            result
                .claims
                .iter()
                .any(|c| c.verdict == Verdict::Unsupported)
        );
        Ok(())
    };
    reject(
        "flag",
        |f| f.claims[1].statement = "git add --force hello.txt".into(),
        "differs",
    )?;
    reject(
        "number",
        |f| f.claims[2].statement = RESULT.replace('1', "2"),
        "differs",
    )?;
    reject(
        "url",
        |f| f.claims[3].statement = format!("{URL}?more"),
        "differs",
    )?;
    reject(
        "unrelated",
        |f| f.claims[1].citations[0].original_locator = span(URL),
        "differs",
    )?;
    reject(
        "hash",
        |f| f.claims[0].citations[0].hash = ContentHash::of(b"stale"),
        "hash mismatch",
    )?;
    reject("stale", |f| f.file[15] = b'x', "Evidence changed")?;
    reject(
        "author",
        |f| f.claims[0].citations[0].attribution = "Other".into(),
        "Attribution",
    )?;
    reject(
        "missing",
        |f| f.claims[0].citations.clear(),
        "Missing citation",
    )?;
    reject(
        "id",
        |f| {
            f.claims[0].citations[0].evidence_id =
                serde_json::from_value(json!("0".repeat(64))).unwrap()
        },
        "Missing original",
    )?;
    reject(
        "range",
        |f| f.claims[1].citations[0].original_locator = span("Préface"),
        "Outside",
    )?;
    reject(
        "clip",
        |f| {
            f.claims[1].statement = "git add".into();
            f.claims[1].citations[0].original_locator = span("git add");
        },
        "Clipped",
    )?;
    reject(
        "stale-revision",
        |f| f.claims[1].revision_id = RevisionId::new().unwrap(),
        "Stale claim",
    )?;
    reject("image-bytes", |f| f.png.push(0), "image changed")?;
    reject(
        "caption",
        |f| f.claims[4].statement = IMAGE.replace("Staged", "Committed"),
        "Caption",
    )?;
    reject(
        "wrong-region",
        |f| {
            f.claims[4].citations[0].original_locator = Locator::Region {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            }
        },
        "Caption",
    )?;
    reject(
        "outside",
        |f| {
            f.claims[4].citations[0].original_locator = Locator::Region {
                x: u32::MAX,
                y: 0,
                width: 4,
                height: 4,
            }
        },
        "outside",
    )?;
    Ok(())
}

#[test]
fn mandatory_review_cannot_be_bypassed() -> Result<()> {
    let root = Scratch::new()?;
    let mut f = Fixture::new()?;
    for (case, reply) in [
        ("identity", "VERDICT: PASS"),
        ("incomplete", r#"{"checks":[],"nonessential_gaps":[]}"#),
    ] {
        let result = f.run(&root.0.join(case), |_| Ok(reply.into()))?;
        assert_eq!(result.decision, Decision::Withheld);
        assert!(result.factual.passed() && !result.educational.passed());
    }
    for dimension in [
        "safety",
        "accuracy",
        "currency",
        "readability",
        "reproducibility",
        "visuals",
        "organisation",
        "attribution",
    ] {
        let result = f.run(&root.0.join(dimension), |prompt| {
            let mut answer = assessment(prompt)?;
            let check = answer["checks"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["dimension"] == dimension)
                .unwrap();
            check["passed"] = json!(false);
            check["evidence"] = json!("Instructions omit a warning");
            check["action"] = json!("Add the warning before the command");
            Ok(answer.to_string())
        })?;
        assert_eq!(result.decision, Decision::Withheld);
        assert!(result.factual.passed());
        assert!(result.educational.failures[0].contains("Add the warning"));
    }
    f.claims[1].verdict = Verdict::Disputed;
    let disputed = f.run(&root.0.join("conflict"), reviewer)?;
    assert_eq!(disputed.decision, Decision::Withheld);
    assert_eq!(disputed.claims[1].verdict, Verdict::Disputed);
    f.claims[1].verdict = Verdict::Unchecked;
    f.extra = "\ngit add .".into();
    let result = f.run(&root.0.join("uncited"), reviewer)?;
    assert!(!result.factual.passed());
    assert_eq!(result.decision, Decision::Withheld);
    f.extra = "\nGap: No setup available.".into();
    f.sections[1].gaps = vec!["No setup available.".into()];
    let result = f.run(&root.0.join("essential"), |prompt| {
        let mut reply = assessment(prompt)?;
        if prompt.contains("No setup available.") {
            reply["nonessential_gaps"] = json!(["No setup available."]);
        }
        Ok(reply.to_string())
    })?;
    assert!(result.factual.passed() && !result.educational.passed());
    assert_eq!(result.decision, Decision::Withheld);
    Ok(())
}
