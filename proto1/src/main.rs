#![allow(dead_code)]

mod ai;
mod annotate;
mod budget;
mod checkpoint;
mod coverage;
mod debug_log;
mod destination;
mod drafting;
mod evidence;
mod fetch;
mod model;
mod pipeline;
mod profile;
mod review;
mod revision;
mod sampling;
mod supervisor;
mod synthesis;
mod tui;
mod visual;

use anyhow::{Context, Result, ensure};
use destination::{Destination, archive::repeat};
use model::{AiBackend, BudgetConfig, RunState};
use std::env;
use std::io::IsTerminal;
use std::path::Path;

fn main() -> Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(|a| {
            a.into_string()
                .map_err(|_| anyhow::anyhow!("Expected UTF-8 arguments"))
        })
        .collect::<Result<Vec<_>>>()?;
    let command = args.first().map_or("tui", String::as_str);
    let mut rest = args.get(1..).unwrap_or_default();
    match command {
        "-h" | "--help" | "help" => {
            print_usage();
            return Ok(());
        }
        "run" => return run_cli_mode(rest),
        "setup" => {
            let [flag, root, option, prefix] = rest else {
                anyhow::bail!("setup --xbook-root PATH --vault-prefix PREFIX")
            };
            ensure!(
                flag == "--xbook-root" && option == "--vault-prefix",
                "setup --xbook-root PATH --vault-prefix PREFIX"
            );
            destination::setup(Path::new(root), Path::new(prefix))
                .with_context(|| format!("Cannot configure {root}"))?;
            println!("Configured {root}");
            return Ok(());
        }
        _ => (),
    }
    let mut flag = None;
    if let [key, path, tail @ ..] = rest
        && key == "--xbook-root"
    {
        flag = Some(Path::new(path));
        rest = tail;
    }
    ensure!(
        !rest.iter().any(|a| a == "--xbook-root"),
        "Expected --xbook-root PATH immediately after the command"
    );
    if command == "publish" {
        return Destination::resolve(flag)
            .and_then(|dest| destination::archive::command(&dest, command, rest))
            .context("Delivery pending. Local checkpoint retained");
    }
    let destination = Destination::resolve(flag)?;
    let settings = destination.preferences()?;
    match command {
        "archive" | "resolve" => destination::archive::command(&destination, command, rest),
        "check-root" => {
            ensure!(rest.is_empty(), "Unexpected check-root arguments");
            println!(
                "XBook {} · prefix {} · profile {}",
                destination.root.display(),
                destination.prefix.display(),
                settings.profile.as_deref().unwrap_or("auto")
            );
            Ok(())
        }
        "configure" => {
            let [key, file] = rest else {
                anyhow::bail!("configure --settings FILE")
            };
            ensure!(key == "--settings", "configure --settings FILE");
            destination.save(&ai::Settings::read(destination::input(Path::new(file))?)?)?;
            println!(
                "Preferences saved in {}/Configuration",
                destination.root.display()
            );
            Ok(())
        }
        "resume" => {
            let [name] = rest else {
                anyhow::bail!("Expected a run folder name")
            };
            supervisor::listen();
            let mut state = restore(&destination.runs, name)?;
            profile::Options::default().describe(&state);
            tui::identity(&state);
            pipeline::continue_run(&mut state, &destination, &mut tui::progress)?;
            println!("Obsidian note: {}", state.artifact_path("note").display());
            Ok(())
        }
        _ => {
            let initial = if command == "tui" {
                ensure!(rest.len() <= 1, "Expected one bookmark");
                rest.first().map(String::as_str)
            } else {
                ensure!(
                    !command.starts_with('-') && rest.is_empty(),
                    "Unexpected arguments. Use --help"
                );
                Some(command)
            };
            tui::run_interactive_tui(initial, &destination, settings)
        }
    }
}

// A resumed image capture must not reinterpret a relative input in a new cwd.
fn new_run(target: &str, runs: &Path, backend: AiBackend) -> Result<RunState> {
    let target = target.trim();
    let absolute;
    let input = if target.starts_with("https://") || target.starts_with("http://") {
        target
    } else {
        absolute = env::current_dir()?.join(target);
        absolute.to_str().context("Expected a UTF-8 image path")?
    };
    Ok(RunState::new(input, runs, backend, BudgetConfig::default()))
}

fn restore(root: &Path, name: &str) -> Result<RunState> {
    anyhow::ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        "Expected a run folder name"
    );
    supervisor::recovery::restore(&root.join(name))
}

fn run_cli_mode(args: &[String]) -> Result<()> {
    if std::io::stdin().is_terminal() {
        supervisor::listen();
    }
    let mut backend = None;
    let mut settings_file = None;
    let mut root = None;
    let mut repeat_action = None;
    let mut lesson = None;
    let mut profile_override = None;
    let mut lesson_goal = None;
    let mut options = profile::Options::default();
    let mut window = evidence::default_window();
    let mut extra_urls: Vec<String> = Vec::new();
    let mut extra_notes: Vec<String> = Vec::new();
    let mut input: Option<String> = None;

    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| anyhow::anyhow!("Missing value for {arg}"))
        };
        match arg.as_str() {
            "--repeat" => {
                ensure!(repeat_action.is_none(), "Choose one repeat action");
                repeat_action = Some(value()?.as_str());
            }
            "--lesson" => {
                ensure!(lesson.is_none(), "Choose one lesson");
                lesson = Some(value()?.clone().try_into()?);
            }
            "--control" => supervisor::listen(),
            "--backend" | "-b" => {
                backend = Some(
                    AiBackend::from_str_loose(value()?)
                        .ok_or_else(|| anyhow::anyhow!("Choose codex, claude or gemini"))?,
                )
            }
            "--xbook-root" => {
                ensure!(root.is_none(), "Supply one --xbook-root");
                root = Some(Path::new(value()?));
            }
            "--settings" => settings_file = Some(Path::new(value()?)),
            "--lesson-goal" => lesson_goal = Some(value()?.clone()),
            "--profile" => profile_override = Some(value()?.as_str()),
            "--goal" => options.goal = value()?.clone(),
            "--analysis-bytes" => window = value()?.parse()?,
            "--max-links" => options.links = Some(value()?.parse()?),
            "--max-comments" => options.comments = Some(value()?.parse()?),
            "--max-frames" => options.frames = Some(value()?.parse()?),
            "--extra-url" => extra_urls.push(value()?.clone()),
            "--note" => extra_notes.push(value()?.clone()),
            "--help" | "-h" => {
                print_usage();
                return Ok(());
            }
            s if !s.starts_with('-') && input.is_none() => input = Some(s.to_string()),
            _ => anyhow::bail!("Unexpected argument {arg}. Pass one bookmark or use --help."),
        }
    }

    let Some(target) = input else {
        print_usage();
        anyhow::bail!("missing bookmark URL or image path");
    };

    let destination = Destination::resolve(root)?;
    let mut settings = destination.preferences()?;
    if let Some(file) = settings_file {
        settings = ai::Settings::read(destination::input(file)?)?;
    }
    options.profile = profile::parse(
        profile_override
            .or(settings.profile.as_deref())
            .unwrap_or("auto"),
    )?;
    let backend = backend
        .or(settings.default.backend.take())
        .unwrap_or_else(ai::detect_default_backend);
    let mut state = new_run(&target, &destination.runs, backend)?;
    options.apply(&mut state);
    state.settings = settings;
    state.lesson_goal = lesson_goal.unwrap_or_else(|| options.goal.clone());
    anyhow::ensure!(state.lesson_goal.len() <= 1024, "Lesson goal too long");
    state.extra_urls = extra_urls;
    state.extra_notes = extra_notes;
    for &role in state.settings.roles.keys() {
        state.settings.route(role, backend)?;
    }
    if state.kind == model::LinkKind::Image && matches!(repeat_action, None | Some("refresh")) {
        state.settings.route(ai::Role::Vision, backend)?;
    }
    anyhow::ensure!(
        (24576..=65536).contains(&window),
        "Choose 24576–65536 analysis bytes"
    );
    state.budget.analysis_bytes = window;
    if repeat::handle(&mut state, &destination, repeat_action, lesson, false)? {
        return Ok(());
    }

    println!(
        "XBook · {} · {} · Ego Lite + {}",
        state.link_id,
        state.kind.as_str(),
        state.backend.as_str()
    );
    options.describe(&state);
    tui::identity(&state);
    println!("Run folder · {}\n", state.run_dir.display());

    if let Err(error) = pipeline::run_all_stages(&mut state, &destination, &mut tui::progress) {
        tui::identity(&state);
        return Err(error);
    }

    println!("\nDone!");
    println!("  Obsidian note: {}", state.artifact_path("note").display());
    println!(
        "  Debug trace:   {}",
        state.artifact_path("debug").display()
    );
    Ok(())
}

fn print_usage() {
    println!(
        r#"XBook · Bookmark to Obsidian with Ego Lite

SETUP (existing XBook folder, once per machine):
  cargo run -- setup --xbook-root <ABSOLUTE_PATH> --vault-prefix <RELATIVE_PATH>
  cargo run -- check-root [--xbook-root <PATH>]
  cargo run -- configure --settings <JSON_FILE>  Replace stored preferences
Use a physical path ending in the prefix, e.g. Shared/XBook. Keep credentials out.
--xbook-root overrides XBOOK_ROOT, then the saved pointer. Only the pinned root is allowed.
Use an existing private XBOOK_CONFIG_DIR or let setup create $HOME/.xbook.

USAGE:
  ./proto1/note                                Paste a bookmark interactively
  ./proto1/note [OPTIONS] <URL_OR_PATH>        Create a note from the repository root
  cargo run -- <URL_OR_IMAGE_PATH>              Launch TUI preloaded with bookmark
  cargo run -- run [OPTIONS] <URL_OR_PATH>      Run all 6 stages non-interactively
  cargo run -- resume <RUN_FOLDER_NAME>         Verify and resume an interrupted run

REPEAT BOOKMARKS:
  ./proto1/note --repeat <ACTION> [--lesson <LESSON_ID>] [--goal <TEXT>] <URL_OR_PATH>
  Paste again in the menu and press Enter to choose. No automatic recapture.
  open       Locate the current note offline, no model
  improve    Rewrite and review from stored evidence, keeping check dates
  retry      Retry missing units and revise affected sections only
  refresh    Recheck the origin and supplementary sources with Ego Lite
  separate   Write and review another version offline, preserving the original
  Choose --lesson when several published versions match. Earlier snapshots stay intact.
  See tests/repeat.test.mjs for the disposable repeat-1 fixture.

LOCAL DELIVERY:
  cargo run -- publish <RUN_FOLDER_NAME> [LESSON_ID]
      Deliver a completed reviewed run to Inbox. Supply an existing lesson ID
      to regenerate it. Retry the same command after an interruption.
      Conflicts leave a separate Research proposal. Verifies local files only.
      See tests/delivery.test.mjs for the disposable delivery-1 fixture.

OFFLINE DRAFTS (no model, publication or replacement):
  cargo run -- archive <RUN_FOLDER_NAME> <JSON_FILE> [--history]
      Import selected evidence from local runs. --history adds only a revision.
      See tests/archive-fixture.mjs for the descriptor and disposable Git lesson.
  cargo run -- resolve <LESSON_ID> [REVISION_ID]
      Verify the moved draft or a historical snapshot and its managed links.

While running, type pause, inspect, resume or stop and press Enter.
Resume verifies evidence and usage before the first unfinished stage.
Only a confirmed missing Ego Lite space offers replacement. Type replace
at that prompt to continue in the background, or Enter to stay stopped.
Profile ceilings (links / comments / frame candidates / vision images)
  Quick 3/10/8/4     Deep 8/30/40/20     Comprehensive 8/30/100/40
Frames are a sample. Research stops at depth 1 in Quick or 2 otherwise. Failed pages count.
OPTIONS:
  --xbook-root <PATH>               Check the configured root for this invocation
  --control                         Read control lines from piped stdin
  --backend <claude|codex>          Local AI CLI backend (default: auto-detected)
  --settings <JSON_FILE>            Read default, roles and learning preferences
                                    Named vision models need vision=true (Codex only)
                                    Claude supports text. Gemini is blocked without tool isolation
                                    Offline example in proto1/tests/roles.test.mjs
  --lesson-goal <TEXT>              Override preferences only for writing this lesson
  --profile <NAME>                  quick, deep, comprehensive or auto (stored default)
  --goal <TEXT>                     Guide auto selection and set the one-run lesson goal
                                    Uncertain sources default to Deep
  --analysis-bytes <N>              Evidence window including reserves (24576–65536, default 32768)
  --max-links <N>                   Lower the link cap (0 disables link following)
  --max-comments <N>                Lower the comment cap (0 allowed)
  --max-frames <N>                  Lower the frame candidate cap (0 allowed)
  --extra-url <URL>                 Optional extra X thread/reply URL (repeatable)
  --note <TEXT>                     Optional attached text context (repeatable)"#
    );
}
