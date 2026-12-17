use super::*;
use crate::model::{BudgetConfig, StageId};
use chrono::Duration;
use serde_json::json;

struct Fixture {
    root: PathBuf,
    run: RunRecord,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new() -> Result<Self> {
        let run = RunRecord {
            schema_version: V1,
            run_id: RunId::new()?,
            source_id: SourceRecord::bookmark("https://youtu.be/abcd1234_-0", time())?.source_id,
            profile: "sample".into(),
            goal: "Compare two pages".into(),
            preferences: vec![],
            model_versions: [("summary".into(), "stub-v1".into())].into(),
            prompt_versions: [("summary".into(), "prompt-v1".into())].into(),
            limits: BudgetConfig::default(),
            usage: Usage {
                input_tokens: 0,
                output_tokens: 0,
                elapsed_ms: 0,
            },
            stage_attempts: vec![],
        };
        let root = std::env::temp_dir().join(format!("checkpoint-{}", String::from(run.run_id)));
        fs::create_dir(&root)?;
        Store::create(&root, run.clone())?;
        Ok(Self { root, run })
    }

    fn open(&self) -> Result<Store> {
        Store::open(&self.root, self.run.run_id, &self.run.source_id)
    }
}

fn time() -> DateTime<Utc> {
    DateTime::from_timestamp(1_750_000_000, 0).unwrap()
}

fn plan() -> Vec<Request> {
    let request = |name: &str, parent: Option<&str>, offset| Request {
        name: name.into(),
        parents: parent.into_iter().map(String::from).collect(),
        fresh_since: None,
        recipe: Recipe {
            operation: if parent.is_some() {
                "summary"
            } else {
                "capture"
            }
            .into(),
            input_hash: ContentHash::of(name.as_bytes()),
            attribution: format!("Credit for {name}"),
            settings_hash: ContentHash::of(b"concise"),
            rules: "v1".into(),
            prompt_version: "prompt-v1".into(),
            model: "stub-v1".into(),
            kind: if parent.is_some() {
                EvidenceKind::Description
            } else {
                EvidenceKind::Page
            },
            locator: Locator::Text {
                start_byte: offset,
                end_byte: offset + 1,
            },
        },
    };
    vec![
        request("a", None, 0),
        request("a-summary", Some("a"), 0),
        request("a-review", Some("a-summary"), 0),
        request("b", None, 1),
        request("b-summary", Some("b"), 1),
    ]
}

fn stub(req: &Request, inputs: &[&Verified], run: &RunRecord) -> Result<Option<Output>> {
    assert_eq!(inputs.len(), req.parents.len());
    let mut run = run.clone();
    run.usage.input_tokens += 2;
    run.usage.output_tokens += 1;
    run.usage.elapsed_ms += 10;
    Ok(Some(Output {
        bytes: format!("synthetic {}", req.name).into_bytes(),
        outcome: Outcome::Complete,
        captured_at: time(),
        run,
    }))
}

fn probe(store: &mut Store, requests: &[Request]) -> Result<Vec<String>> {
    Ok(store
        .resume(requests, |_, _, _| Ok(None))?
        .into_keys()
        .collect())
}

#[test]
fn inspect_checkpoint() -> Result<()> {
    let f = Fixture::new()?;
    let requests = plan();
    let mut store = f.open()?;
    let saved = store.resume(&requests, stub)?;
    let run = store.run().clone();
    drop(store);
    let mut reopened = f.open()?;
    assert_eq!(reopened.run(), &run);
    assert_eq!(run.usage.input_tokens, 10);
    assert_eq!(probe(&mut reopened, &requests)?.len(), 5);
    println!("Reopened both branches, usage {:?}", run.usage);

    let path = f
        .root
        .join(blob_name(&saved["a"].evidence.fields().hash, 0));
    fs::write(&path, "tampered")?;
    println!("Changed a on disk");
    assert_eq!(probe(&mut reopened, &requests)?, ["b", "b-summary"]);
    let mut reopened = f.open()?;
    assert_eq!(probe(&mut reopened, &requests)?, ["b", "b-summary"]);
    assert_eq!(reopened.run(), &run);
    let repaired = reopened.resume(&requests, stub)?;
    assert_eq!(repaired.len(), 5);
    assert_eq!(reopened.run().usage.input_tokens, 16);
    assert_eq!(fs::read(path)?, b"tampered");
    assert_eq!(probe(&mut f.open()?, &requests)?.len(), 5);

    let head = f.root.join(HEAD);
    let mut future: serde_json::Value = serde_json::from_slice(&fs::read(&head)?)?;
    future["snapshot"]["schema_version"] = json!(2);
    let bytes = serde_json::to_vec(&future)?;
    fs::write(&head, &bytes)?;
    let warning = f.open().err().unwrap().to_string();
    assert!(warning.contains("warning"));
    assert!(probe(&mut reopened, &requests).is_err());
    assert!(reopened.save_progress(reopened.run().clone()).is_err());
    assert!(Store::create(&f.root, run).is_err());
    assert_eq!(fs::read(head)?, bytes);
    println!("v2 {warning} (unchanged bytes)");
    Ok(())
}

#[test]
fn each_recipe_change_recomputes_only_its_descendants() -> Result<()> {
    let f = Fixture::new()?;
    let original = f.open()?.resume(&plan(), stub)?;
    for dimension in ["operation", "input", "settings", "rules", "prompt", "model"] {
        let mut requests = plan();
        let recipe = &mut requests[1].recipe;
        match dimension {
            "operation" => recipe.operation.push('2'),
            "input" => recipe.input_hash = ContentHash::of(b"new input"),
            "settings" => recipe.settings_hash = ContentHash::of(b"verbose"),
            "rules" => recipe.rules.push('2'),
            "prompt" => recipe.prompt_version.push('2'),
            "model" => recipe.model.push('2'),
            _ => unreachable!(),
        }
        let mut store = f.open()?;
        assert_eq!(probe(&mut store, &requests)?, ["a", "b", "b-summary"]);
        let mut calls = vec![];
        let updated = store.resume(&requests, |req, inputs, run| {
            calls.push(req.name.clone());
            stub(req, inputs, run)
        })?;
        assert_eq!(calls, ["a-summary", "a-review"], "{dimension}");
        assert_ne!(original["a-review"].revision, updated["a-review"].revision);
        assert_eq!(probe(&mut f.open()?, &requests)?.len(), 5);
        assert_eq!(probe(&mut f.open()?, &plan())?.len(), 5);
    }
    Ok(())
}

#[test]
fn refresh_recaptures_dated_input_and_reuses_fresh_result() -> Result<()> {
    let f = Fixture::new()?;
    let mut requests = plan();
    f.open()?.resume(&requests, stub)?;
    let later = time() + Duration::days(1);
    requests[0].fresh_since = Some(later);
    assert_eq!(probe(&mut f.open()?, &requests)?, ["b", "b-summary"]);
    let mut calls = vec![];
    f.open()?.resume(&requests, |req, inputs, run| {
        calls.push(req.name.clone());
        let mut output = stub(req, inputs, run)?.unwrap();
        output.captured_at = later;
        Ok(Some(output))
    })?;
    assert_eq!(calls, ["a", "a-summary", "a-review"]);
    assert_eq!(probe(&mut f.open()?, &requests)?.len(), 5);
    Ok(())
}

#[test]
fn identical_assets_keep_both_locators_and_all_parent_dependencies() -> Result<()> {
    let f = Fixture::new()?;
    let mut requests = plan();
    requests[4].parents.push("a".into());
    f.open()?.resume(&requests, |req, inputs, run| {
        let mut output = stub(req, inputs, run)?.unwrap();
        if inputs.is_empty() {
            output.bytes = b"shared".to_vec();
        }
        Ok(Some(output))
    })?;
    let results = f.open()?.resume(&requests, |_, _, _| Ok(None))?;
    assert_eq!(results["a"].citation.attribution, "Credit for a");
    assert_eq!(results["b"].citation.attribution, "Credit for b");
    let a = results["a"].evidence.fields();
    let b = results["b"].evidence.fields();
    assert_eq!(a.path, b.path);
    assert_ne!(a.capture.locator, b.capture.locator);
    assert_ne!(a.evidence_id, b.evidence_id);
    requests[0].recipe.rules.push('2');
    assert_eq!(probe(&mut f.open()?, &requests)?, ["b"]);
    Ok(())
}

#[test]
fn incomplete_attempts_persist_usage_only() -> Result<()> {
    let f = Fixture::new()?;
    let requests = plan();
    for outcome in [
        Outcome::Partial,
        Outcome::Failed,
        Outcome::Blocked,
        Outcome::Skipped,
    ] {
        let mut store = f.open()?;
        let results = store.resume(&requests[..3], |req, inputs, run| {
            assert_eq!(req.name, "a");
            let mut output = stub(req, inputs, run)?.unwrap();
            output.outcome = outcome.clone();
            output.run.stage_attempts.push(StageAttempt {
                stage: StageId::Ingest,
                attempt: run.stage_attempts.len() as u32 + 1,
                outcome: outcome.clone(),
                usage: Usage {
                    input_tokens: 2,
                    output_tokens: 1,
                    elapsed_ms: 10,
                },
            });
            Ok(Some(output))
        })?;
        assert!(results.is_empty());
    }
    let mut store = f.open()?;
    assert_eq!(store.run().usage.input_tokens, 8);
    assert_eq!(store.run().stage_attempts.len(), 4);
    assert!(probe(&mut store, &requests)?.is_empty());
    assert!(store.save_progress(f.run.clone()).is_err());
    assert_eq!(fs::read_dir(&f.root)?.count(), 1);
    Ok(())
}

#[test]
fn interruption_either_side_of_rename_selects_only_committed_work() -> Result<()> {
    let f = Fixture::new()?;
    let requests = plan();
    let mut store = f.open()?;
    store.resume(&requests[..1], stub)?;
    let head = f.root.join(HEAD);
    let old = fs::read(&head)?;
    store.resume(&requests[..2], stub)?;
    let pending = f.root.join(".pending.tmp");
    fs::rename(&head, &pending)?;
    fs::write(&head, old)?;
    // The complete new blob and sibling exist, but the commit has not happened.
    assert_eq!(probe(&mut f.open()?, &requests)?, ["a"]);
    assert_eq!(f.open()?.run().usage.input_tokens, 2);
    fs::rename(pending, head)?;
    assert_eq!(probe(&mut f.open()?, &requests)?, ["a", "a-summary"]);
    assert_eq!(f.open()?.run().usage.input_tokens, 4);
    Ok(())
}

#[test]
fn refuse_wrong_identity_corrupt_manifest_and_invalid_plan() -> Result<()> {
    let f = Fixture::new()?;
    assert!(Store::open(&f.root, RunId::new()?, &f.run.source_id).is_err());
    assert!(Store::open(&f.root, f.run.run_id, &SourceId::X("123".into())).is_err());
    let mut requests = plan();
    requests[0].parents = vec!["a-review".into()];
    assert!(f.open()?.resume(&requests, stub).is_err());
    let path = f.root.join(HEAD);
    let mut changed: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    changed["snapshot"]["run"]["usage"]["input_tokens"] = json!(100);
    fs::write(&path, serde_json::to_vec(&changed)?)?;
    assert!(f.open().is_err());
    fs::write(&path, b"{")?;
    assert!(f.open().is_err());
    assert_eq!(fs::read(path)?, b"{");
    Ok(())
}

#[cfg(unix)]
#[test]
fn never_follow_links_or_use_request_names_as_paths() -> Result<()> {
    use std::os::unix::fs::symlink;
    let f = Fixture::new()?;
    let outside = Fixture::new()?;
    let target = outside.root.join("outside");
    fs::write(&target, b"synthetic ../outside")?;
    let mut requests = plan();
    requests[0].name = "../outside".into();
    let path = f
        .root
        .join(blob_name(&ContentHash::of(&fs::read(&target)?), 0));
    symlink(&target, &path)?;
    assert!(f.open()?.resume(&requests[..1], stub).is_err());
    fs::remove_file(&path)?;
    f.open()?.resume(&requests[..1], stub)?;
    fs::remove_file(&path)?;
    symlink(&target, &path)?;
    assert!(probe(&mut f.open()?, &requests[..1]).is_err());
    let head = f.root.join(HEAD);
    fs::remove_file(&head)?;
    symlink(&target, &head)?;
    assert!(f.open().is_err());
    assert!(Store::create(&f.root, f.run.clone()).is_err());
    assert_eq!(fs::read(target)?, b"synthetic ../outside");
    Ok(())
}
