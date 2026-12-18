#![allow(dead_code)]

mod ai;
mod annotate;
mod budget;
mod checkpoint;
mod coverage;
mod debug_log;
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

use anyhow::Result;
use model::{AiBackend, BudgetConfig, RunState};
use std::env;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let runs_root = resolve_runs_root();

    if args.is_empty() {
        return tui::run_interactive_tui(None, &runs_root);
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        "run" => run_cli_mode(&args[1..], &runs_root),
        "resume" => {
            let name = args.get(1).map_or("", String::as_str);
            supervisor::listen();
            let mut state = restore(&runs_root, name)?;
            profile::Options::default().describe(&state);
            tui::identity(&state);
            pipeline::continue_run(&mut state, &mut tui::progress)?;
            println!("Obsidian note: {}", state.artifact_path("note").display());
            Ok(())
        }
        "tui" => {
            let initial = args.get(1).map(|input| {
                RunState::new(
                    input,
                    &runs_root,
                    ai::detect_default_backend(),
                    BudgetConfig::default(),
                )
            });
            tui::run_interactive_tui(initial, &runs_root)
        }
        other => {
            // Convenience: `cargo run -- <url>` opens TUI preloaded with that URL
            let state = RunState::new(
                other,
                &runs_root,
                ai::detect_default_backend(),
                BudgetConfig::default(),
            );
            tui::run_interactive_tui(Some(state), &runs_root)
        }
    }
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

fn run_cli_mode(args: &[String], runs_root: &Path) -> Result<()> {
    if std::io::stdin().is_terminal() {
        supervisor::listen();
    }
    let mut backend = None;
    let mut settings = ai::Settings::default();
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
            "--control" => supervisor::listen(),
            "--backend" | "-b" => {
                backend = Some(
                    AiBackend::from_str_loose(value()?)
                        .ok_or_else(|| anyhow::anyhow!("Choose codex, claude or gemini"))?,
                )
            }
            "--settings" => settings = ai::Settings::read(std::fs::File::open(value()?)?)?,
            "--lesson-goal" => lesson_goal = Some(value()?.clone()),
            "--profile" => options.profile = profile::parse(value()?)?,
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

    let backend = backend
        .or(settings.default.backend.take())
        .unwrap_or_else(ai::detect_default_backend);
    let mut state = RunState::new(&target, runs_root, backend, BudgetConfig::default());
    options.apply(&mut state);
    state.settings = settings;
    state.lesson_goal = lesson_goal.unwrap_or_else(|| options.goal.clone());
    anyhow::ensure!(state.lesson_goal.len() <= 1024, "Lesson goal too long");
    for &role in state.settings.roles.keys() {
        state.settings.route(role, backend)?;
    }
    if state.kind == model::LinkKind::Image {
        state.settings.route(ai::Role::Vision, backend)?;
    }
    anyhow::ensure!(
        (24576..=65536).contains(&window),
        "Choose 24576–65536 analysis bytes"
    );
    state.budget.analysis_bytes = window;
    state.extra_urls = extra_urls;
    state.extra_notes = extra_notes;

    println!(
        "XBook · {} · {} · Ego Lite + {}",
        state.link_id,
        state.kind.as_str(),
        state.backend.as_str()
    );
    options.describe(&state);
    tui::identity(&state);
    println!("Run folder · {}\n", state.run_dir.display());

    if let Err(error) = pipeline::run_all_stages(&mut state, &mut tui::progress) {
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

fn resolve_runs_root() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("Cargo.toml").exists() {
        cwd.join("runs")
    } else if cwd.join("proto1").join("Cargo.toml").exists() {
        cwd.join("proto1").join("runs")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("runs")
    }
}

fn print_usage() {
    println!(
        r#"XBook · Bookmark to Obsidian with Ego Lite

USAGE:
  ./proto1/note                                Paste a bookmark interactively
  ./proto1/note [OPTIONS] <URL_OR_PATH>        Create a note from the repository root
  cargo run -- <URL_OR_IMAGE_PATH>              Launch TUI preloaded with bookmark
  cargo run -- run [OPTIONS] <URL_OR_PATH>      Run all 6 stages non-interactively
  cargo run -- resume <RUN_FOLDER_NAME>         Verify and resume an interrupted run

While running, type pause, inspect, resume or stop and press Enter.
Resume retries the interrupted stage after checkpoint verification.
Profile ceilings (links / comments / frame candidates / vision images)
  Quick 3/10/8/4     Deep 8/30/40/20     Comprehensive 8/30/100/40
Frames are a sample. Research stops at depth 1 in Quick or 2 otherwise. Failed pages count.
OPTIONS:
  --control                         Read control lines from piped stdin
  --backend <claude|codex>          Local AI CLI backend (default: auto-detected)
  --settings <JSON_FILE>            Read default, roles and learning preferences
                                    Named vision models need vision=true (Codex only)
                                    Claude supports text. Gemini is blocked without tool isolation
                                    Offline example in proto1/tests/roles.test.mjs
  --lesson-goal <TEXT>              Override preferences only for writing this lesson
  --profile <NAME>                  quick, deep, comprehensive or auto (default)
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
