#![allow(dead_code)]

mod ai;
mod annotate;
mod debug_log;
mod fetch;
mod model;
mod pipeline;
mod tui;

use anyhow::Result;
use model::{AiBackend, BudgetConfig, RunState};
use std::env;
use std::path::PathBuf;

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

fn run_cli_mode(args: &[String], runs_root: &PathBuf) -> Result<()> {
    let mut backend = ai::detect_default_backend();
    let mut budget = BudgetConfig::default();
    let mut extra_urls: Vec<String> = Vec::new();
    let mut extra_notes: Vec<String> = Vec::new();
    let mut input: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--backend" | "-b" => {
                if let Some(val) = args.get(i + 1) {
                    backend = AiBackend::from_str_loose(val).unwrap_or(backend);
                    i += 1;
                }
            }
            "--max-links" => {
                if let Some(val) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                    budget.max_links = val;
                    i += 1;
                }
            }
            "--max-comments" => {
                if let Some(val) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                    budget.max_comments = val;
                    i += 1;
                }
            }
            "--max-frames" => {
                if let Some(val) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                    budget.max_frames = val;
                    i += 1;
                }
            }
            "--extra-url" => {
                if let Some(val) = args.get(i + 1) {
                    extra_urls.push(val.clone());
                    i += 1;
                }
            }
            "--note" => {
                if let Some(val) = args.get(i + 1) {
                    extra_notes.push(val.clone());
                    i += 1;
                }
            }
            val if !val.starts_with('-') && input.is_none() => {
                input = Some(val.to_string());
            }
            _ => {}
        }
        i += 1;
    }

    let Some(target) = input else {
        print_usage();
        anyhow::bail!("missing bookmark URL or image path");
    };

    let mut state = RunState::new(&target, runs_root, backend, budget);
    state.extra_urls = extra_urls;
    state.extra_notes = extra_notes;

    println!(
        "proto1 run | link_id={} | kind={} | backend={}",
        state.link_id,
        state.kind.as_str(),
        state.backend.as_str()
    );
    println!("output dir | {}\n", state.run_dir.display());

    pipeline::run_all_stages(&mut state, &mut |s| {
        println!("  -> {}", s.last_message);
    })?;

    println!("\nDone!");
    println!("  Obsidian note: {}", state.artifact_path("note").display());
    println!("  Debug trace:   {}", state.artifact_path("debug").display());
    Ok(())
}

fn resolve_runs_root() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("Cargo.toml").exists() {
        cwd.join("runs")
    } else if cwd.join("proto1").join("Cargo.toml").exists() {
        cwd.join("proto1").join("runs")
    } else {
        cwd.join("runs")
    }
}

fn print_usage() {
    println!(
        r#"proto1 — Bookmark (YouTube / X / Image) to Grounded Obsidian Note Prototype

USAGE:
  cargo run                                     Launch interactive step-by-step TUI
  cargo run -- <URL_OR_IMAGE_PATH>              Launch TUI preloaded with bookmark
  cargo run -- run [OPTIONS] <URL_OR_PATH>      Run all 6 stages non-interactively

OPTIONS (for `run`):
  --backend <claude|codex|gemini>   Local AI CLI backend (default: auto-detected)
  --max-links <N>                   Max depth-1 links to pursue (default: 3)
  --max-comments <N>                Max top comments/replies to capture (default: 30)
  --max-frames <N>                  Max YouTube keyframes to extract (default: 4)
  --extra-url <URL>                 Optional extra X thread/reply URL (repeatable)
  --note <TEXT>                     Optional attached text context (repeatable)"#
    );
}
