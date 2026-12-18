//! Resolve a repeat before allocating work. A private checkpoint supplies
//! evidence only, never the reader's current Markdown or a model response.
use super::{lookup::Index, *};
use crate::{
    model::{LinkKind, RunState, v1::PublicUrl},
    pipeline,
    supervisor::recovery,
    tui,
};
use chrono::{DateTime, Utc};
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize)]
pub struct Reuse {
    pub captures: Vec<RunId>,
    pub retry: bool,
    pub images: BTreeMap<String, RunId>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Baseline {
    pub(super) lesson: LessonId,
    pub(super) path: String,
    pub(super) stamp: super::super::directory::Stamp,
}

struct Prior {
    note: PathBuf,
    baseline: Option<Baseline>,
    revision: RevisionId,
    run: RunId,
    captured: DateTime<Utc>,
}

fn published(
    dest: &Destination,
    index: &Index,
    state: &RunState,
    requested: Option<LessonId>,
    interactive: bool,
) -> Result<Option<Prior>> {
    let source = if state.kind != LinkKind::Image {
        SourceId::bookmark(&state.input)
    } else if Path::new(&state.input).is_file() {
        let mut data = Vec::new();
        super::super::input(Path::new(&state.input))?.read_to_end(&mut data)?;
        Some(SourceId::Image(ContentHash::of(&data)))
    } else {
        None
    };
    let url = PublicUrl::try_from(state.input.clone()).ok();
    let matches_source = |a: &&Archive| {
        a.revision.publication == PublicationState::Published
            && (Some(&a.source.source_id) == source.as_ref()
                || url.as_ref().is_some_and(|url| {
                    a.source.url.as_ref() == Some(url) || a.source.aliases.contains(url)
                }))
    };
    let mut choices: BTreeSet<_> = index
        .archives
        .iter()
        .filter(matches_source)
        .map(|a| String::from(a.revision.lesson_id))
        .collect();
    let requested = if requested.is_none() && choices.len() > 1 {
        println!(
            "Published versions · {}",
            choices.iter().cloned().collect::<Vec<_>>().join(", ")
        );
        ensure!(interactive, "Choose --lesson LESSON_ID");
        Some(tui::prompt_line("Lesson ID: ")?.try_into()?)
    } else {
        requested
    };
    let lesson = if let Some(id) = requested {
        ensure!(
            choices.contains(&String::from(id)),
            "Lesson does not match this bookmark"
        );
        id
    } else if let Some(id) = choices.pop_first() {
        id.try_into()?
    } else {
        return Ok(None);
    };
    let path = index.note(lesson)?.context("Missing published lesson")?;
    let (parent, name) = path.rsplit_once('/').context("Missing note directory")?;
    let (stamp, bytes) = index.dirs[parent].reopen()?.stamped(name)?;
    let revision = delivery::revision(&bytes).context("Missing revision")?;
    let mut matches = index
        .archives
        .iter()
        .filter(matches_source)
        .filter(|a| a.revision.lesson_id == lesson && a.revision.revision_id == revision);
    let active = matches.next().context("Unknown published revision")?;
    ensure!(matches.next().is_none(), "Ambiguous revision");
    index.verify(
        active,
        dest.prefix.to_str().context("Invalid prefix")?,
        lookup::Check::Stored,
    )?;
    Ok(Some(Prior {
        note: dest.root.join(path),
        baseline: Some(Baseline {
            lesson,
            path: path.into(),
            stamp,
        }),
        revision,
        run: active.revision.run_id,
        captured: active.source.captured_at,
    }))
}

fn local(state: &RunState) -> Result<Option<Prior>> {
    for root in state.previous_runs() {
        let note = root.join(format!("{}_note.md", state.link_id));
        if !note.try_exists()? {
            continue;
        }
        let (run, saved, _) = recovery::read_checkpoint(&root)?;
        ensure!(note.symlink_metadata()?.is_file(), "Unsafe local note");
        let report: crate::review::Review = serde_json::from_slice(&std::fs::read(
            saved.artifact_path("claims").with_extension("json"),
        )?)?;
        ensure!(saved.link_id == state.link_id, "Checkpoint source mismatch");
        return Ok(Some(Prior {
            note,
            baseline: None,
            revision: report.revision_id,
            run,
            captured: saved
                .captured_at
                .unwrap_or(root.join(".resume.json").metadata()?.modified()?.into()),
        }));
    }
    Ok(None)
}

fn checkpoint(dest: &Destination, prior: &Prior) -> Result<PathBuf> {
    if prior.baseline.is_none() {
        return Ok(prior.note.parent().unwrap().into());
    }
    for (name, dir) in dest.workspace.entries()? {
        if !dir {
            continue;
        }
        let root = dest.runs.join(name);
        if recovery::read_checkpoint(&root).is_ok_and(|(id, _, _)| id == prior.run) {
            return Ok(root);
        }
    }
    bail!("Missing private evidence checkpoint. No recapture")
}

const MENU: &str = "Open [open] · offline, no model
Improve from evidence [improve] · redraft and review offline, same check dates
Retry gaps [retry] · only missing units and affected sections, including failed pages
Refresh [refresh] · recheck the origin and supplementary evidence
Create a separate version [separate] · offline draft and review, keep the original";

pub fn handle(
    state: &mut RunState,
    dest: &Destination,
    action: Option<&str>,
    lesson: Option<LessonId>,
    interactive: bool,
) -> Result<bool> {
    let parents = &dest.configuration.parents;
    let book = Directory::verified(&dest.root, &parents[..parents.len() - 1])?;
    let index = Index::scan(&book)?;
    let mut prior = match published(dest, &index, state, lesson, interactive)? {
        Some(p) => p,
        None => {
            let Some(p) = local(state)? else {
                ensure!(action.is_none(), "No earlier lesson. No capture started");
                return Ok(false);
            };
            p
        }
    };
    println!(
        "{} · revision {} · origin checked {}\n{MENU}",
        prior.note.display(),
        String::from(prior.revision),
        prior.captured
    );
    let choice;
    let action = if interactive {
        choice = tui::prompt_line("Repeat action (blank cancels): ")?;
        if choice.is_empty() {
            return Ok(true);
        }
        choice.as_str()
    } else {
        action.context("Choose --repeat ACTION. No capture started")?
    };
    if action == "open" {
        if interactive {
            tui::display_note(&prior.note);
        }
        println!("Obsidian note: {}", prior.note.display());
        return Ok(true);
    }
    ensure!(
        matches!(action, "improve" | "retry" | "refresh" | "separate"),
        "Unknown repeat action"
    );
    ensure!(state.lesson_goal.len() <= 1024, "Lesson goal too long");
    let published = prior.baseline.is_some();
    let target = prior
        .baseline
        .as_ref()
        .map(|b| b.lesson)
        .filter(|_| action != "separate");
    let previous = checkpoint(dest, &prior);
    state.replace = prior.baseline.take().filter(|_| target.is_some());
    if action == "refresh" {
        // A refresh retains previously approved supplementary targets even
        // when the origin no longer links to them. Never import reader text.
        if let Ok(root) = previous
            && let Ok((id, previous, _)) = recovery::read_checkpoint(&root)
            && id == prior.run
        {
            state.refresh_links = previous.link_plan.pursue;
            if state.extra_urls.is_empty() {
                state.extra_urls = previous.extra_urls;
            }
        }
        if !published && !interactive {
            return Ok(false);
        }
        pipeline::run_all_stages(state, dest, &mut tui::progress)?;
    } else {
        ensure!(
            state.extra_notes.is_empty() && state.extra_urls.is_empty(),
            "Extra inputs require Refresh"
        );
        let root = previous?;
        recovery::reuse(
            state,
            dest,
            &root,
            prior.run,
            prior.revision,
            prior.captured,
            action == "retry",
        )?;
        pipeline::continue_run(state, dest, &mut tui::progress)?;
    }
    if !state.artifact_path("note").is_file() {
        println!("No recovered gaps. Earlier revision unchanged.");
        return Ok(true);
    }
    let folder = state
        .run_dir
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    println!("Reviewed run · {folder}");
    if published {
        state.jobs = Default::default();
        let mut args = vec![folder];
        args.extend(target.map(String::from));
        command(dest, "publish", &args).context("Delivery pending. Local checkpoint retained")?;
    } else {
        println!("Obsidian note: {}", state.artifact_path("note").display());
    }
    Ok(true)
}
