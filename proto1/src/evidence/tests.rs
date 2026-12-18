use super::*;
use serde_json::{Value, json};

fn fixture(docs: &[Document], mut ask: impl FnMut(&str) -> Result<String>) -> Result<Outline> {
    index(
        docs,
        RunId::new()?,
        SourceId::X("1".into()),
        24576,
        None,
        false,
        |prompt, _| ask(prompt),
    )
}

#[test]
fn natural_topics_chapters_and_observed_pauses() {
    let text = "[0:05] uno\n[0:09] due\n[0:12] tre\n[0:18] Topic: quattro\n[4:02] cinque";
    let chapters = partition::chapters("0:00 Intro\n0:11 Capitolo");
    let groups = partition::sections(text, true, &chapters);
    assert_eq!(
        groups.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
        [
            "[0:05] uno\n[0:09] due\n",
            "[0:12] tre\n",
            "[0:18] Topic: quattro\n",
            "[4:02] cinque"
        ]
    );
    assert_eq!(partition::cut("a sentence. another sentence.", 19), 12);
    assert_eq!(partition::cut("🦀🦀🦀", 9), 8);
}

#[test]
fn long_sources_cover_every_byte_and_resolve_only_owned_quotes() -> Result<()> {
    let docs: Vec<_> = SOURCES
        .into_iter()
        .map(|(source, kind)| Document {
            name: format!("{source}.md"),
            source,
            kind,
            text: format!("{}終わり🦀", "È un esempio. 例\n\n".repeat(6100)),
        })
        .collect();
    let mut previous = String::new();
    let mut overlap = false;
    let outline = fixture(&docs, |prompt| {
        assert!(prompt.len() + OUTPUT + 1024 <= 24576);
        let mut answers = vec![];
        for line in prompt.strip_prefix(TASK).unwrap().lines() {
            let row: Value = serde_json::from_str(line)?;
            let context = row["context"].as_str().unwrap();
            assert!(previous.ends_with(context));
            overlap |= !context.is_empty();
            previous = row["owned"].as_str().unwrap().into();
            let phrase = if previous.contains("終わり") {
                "終わり🦀"
            } else {
                "esempio"
            };
            let item = json!({"category":"objective","text":phrase});
            answers.push(json!({"id":row["id"],"findings":[item,item]}));
        }
        Ok(serde_json::to_string(&answers)?)
    })?;
    assert!(overlap && outline.gaps.is_empty());
    assert_eq!(outline.sections.len(), docs.len());
    for (doc, section) in docs.iter().zip(&outline.sections) {
        let segments = &outline.segments[section.segments.clone()];
        let mut pos = 0;
        for segment in segments {
            assert!(segment.analysed);
            assert_eq!(segment.range()?.start, pos);
            pos = segment.range()?.end;
        }
        assert_eq!(pos, doc.text.len());
        assert_eq!(section.findings.len(), 2);
        assert_eq!(section.findings[0].originals.len(), segments.len() - 1);
        let reference = &section.findings[1].originals[0];
        let last = segments.last().unwrap();
        assert!(reference.bytes.start > 100_000);
        assert_eq!(last.lookup(&doc.text, reference, 32)?, "終わり🦀");
        assert!(last.lookup(&doc.text, reference, 2).is_err());
        assert!(
            last.lookup(&doc.text.replace('🦀', "🐱"), reference, 32)
                .is_err()
        );
        assert!(segments[0].lookup(&doc.text, reference, 32).is_err());
        let split = Original {
            evidence_id: reference.evidence_id.clone(),
            bytes: reference.bytes.start + 1..reference.bytes.end,
        };
        assert!(last.lookup(&doc.text, &split, 32).is_err());
    }
    Ok(())
}

#[test]
fn omitted_duplicate_out_of_owner_and_failed_results_have_gaps() -> Result<()> {
    let doc = Document {
        source: "thread",
        name: "thread.md".into(),
        kind: EvidenceKind::Post,
        text: "## A\nfirst\n## B\nsecond\n## C\nthird".into(),
    };
    for raw in [
        "[]",
        "bad response",
        r#"[{"id":0,"findings":[]},{"id":0,"findings":[]},{"id":1,"findings":[{"category":"fact","text":"first"}]}]"#,
    ] {
        let outline = fixture(std::slice::from_ref(&doc), |_| Ok(raw.into()))?;
        assert_eq!(outline.gaps.len(), 3);
        assert!(outline.segments.iter().all(|s| !s.analysed));
        assert!(outline.sections.iter().all(|s| s.findings.is_empty()));
    }
    Ok(())
}

#[test]
fn denied_batch_keeps_only_observed_times_and_names_every_gap() -> Result<()> {
    let doc = Document {
        source: "transcript",
        name: "transcript.md".into(),
        kind: EvidenceKind::Transcript,
        text: format!("[0:01] Uno\n{}\n[8:17] Due", "語".repeat(9000)),
    };
    let outline = fixture(&[doc], |_| anyhow::bail!("Run budget: SkipOptional"))?;
    assert_eq!(
        outline
            .segments
            .iter()
            .flat_map(|s| &s.timeline)
            .collect::<Vec<_>>(),
        ["[0:01]", "[8:17]"]
    );
    assert_eq!(outline.gaps.len(), outline.segments.len());
    for (i, gap) in outline.gaps.iter().enumerate() {
        assert!(
            matches!(gap,Gap::Analysis{segment,reason} if *segment==i && reason.contains("budget"))
        );
        assert!(!outline.segments[i].analysed);
    }
    Ok(())
}

#[test]
fn repeated_ids_and_missing_assessments_still_get_one_decision() -> Result<()> {
    use comments::{Conversation, Role, Status};
    let mut log = Conversation::new(Status::Collected, "boundary");
    let mut text = String::from("# Comments\n");
    for id in ["one", "two", "one"] {
        log.record(
            "comments",
            text.len(),
            id.into(),
            Role::Comment,
            "Sam".into(),
        );
        text.push_str("## Sam\n\n");
        text.push_str(&"é".repeat(4_000));
    }
    let outline = index(
        &[Document {
            source: "comments",
            name: "comments.md".into(),
            kind: EvidenceKind::Comment,
            text,
        }],
        RunId::new()?,
        SourceId::YouTube("12345678901".into()),
        24576,
        Some(&log),
        true,
        |_, _| Ok("[]".into()),
    )?;
    assert_eq!(outline.gaps.len(), outline.segments.len());
    let report = json!(outline.comments);
    let rows = report["dispositions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], "one");
    assert_eq!(rows[0]["sections"], json!([1, 3]));
    assert_eq!(rows[1]["id"], "two");
    for row in rows {
        assert_eq!(row["included"], false);
        assert_eq!(row["usefulness"], "unknown");
        assert!(row["reason"].as_str().unwrap().contains("incomplete"));
    }
    Ok(())
}

#[test]
fn reject_unsupported_comment_timelines() {
    for text in [
        "1:23 single timestamp",
        "0:00 Intro\n0:00 Another intro",
        "0:00 Intro\n1:40 End\n0:45 Middle",
        "0:00 Intro\n1:41 Beyond captions",
        "0:00 Intro\n1:65 Invalid",
    ] {
        assert!(partition::timeline(text, 100).is_empty());
    }
    assert_eq!(
        partition::timeline("0:00 Intro\n1:40 Finish", 100),
        [0, 100]
    );
}

#[test]
fn retry_keeps_only_unchanged_caption_identity() -> Result<()> {
    let run = RunId::new()?;
    let analyse = |last: &str| {
        index(
            &[Document {
                name: "transcript.md".into(),
                source: "transcript",
                kind: EvidenceKind::Transcript,
                text: format!("[0:01] Stage one file\n[5:00] {last}"),
            }],
            run,
            SourceId::YouTube("12345678901".into()),
            24576,
            None,
            true,
            |_, _| Ok("[]".into()),
        )
    };
    let first = analyse("Initial")?;
    let mut retry = analyse("Revised")?;
    retry.reuse_caption_ids(&first);
    assert_eq!(retry.sections[0].section_id, first.sections[0].section_id);
    assert_ne!(retry.sections[1].section_id, first.sections[1].section_id);
    Ok(())
}
