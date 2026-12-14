use crate::model::{RunState, StageId};
use crate::pipeline::{run_all_stages, run_stage};
use anyhow::Result;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;

const CLEAR: &str = "\x1b[2J\x1b[H";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";

pub fn run_interactive_tui(mut state: Option<RunState>, runs_root: &Path) -> Result<()> {
    let mut default_backend = crate::ai::detect_default_backend();
    let mut default_budget = crate::model::BudgetConfig::default();

    loop {
        render_frame(state.as_ref(), default_backend, &default_budget);

        print!("\n{BOLD}command>{RESET} ");
        io::stdout().flush()?;

        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            break;
        }
        let cmd = line.trim();
        if cmd.is_empty() {
            continue;
        }

        // Allow pasting a URL or file path directly at the prompt!
        if cmd.starts_with("http://")
            || cmd.starts_with("https://")
            || cmd.starts_with('/')
            || cmd.starts_with("~/")
        {
            let expanded = expand_tilde(cmd);
            state = Some(RunState::new(
                &expanded,
                runs_root,
                default_backend,
                default_budget.clone(),
            ));
            continue;
        }

        match cmd {
            "q" | "quit" | "exit" => break,
            "u" | "url" => {
                let raw = prompt_line("Paste YouTube URL, X URL, or image URL/path: ")?;
                if !raw.is_empty() {
                    let expanded = expand_tilde(&raw);
                    state = Some(RunState::new(
                        &expanded,
                        runs_root,
                        default_backend,
                        default_budget.clone(),
                    ));
                }
            }
            "b" => {
                default_backend = default_backend.next();
                if let Some(st) = state.as_mut() {
                    st.backend = default_backend;
                    st.last_message = format!("Switched AI backend to `{}`.", default_backend.as_str());
                }
            }
            "l" => {
                let v = prompt_line("Max depth-1 links to pursue (0-5): ")?;
                if let Ok(n) = v.parse::<usize>() {
                    default_budget.max_links = n.min(5);
                    if let Some(st) = state.as_mut() {
                        st.budget.max_links = default_budget.max_links;
                        st.last_message = format!("Updated max_links = {}.", default_budget.max_links);
                    }
                }
            }
            "f" => {
                let v = prompt_line("Max YouTube frames to extract (0-6): ")?;
                if let Ok(n) = v.parse::<usize>() {
                    default_budget.max_frames = n.min(6);
                    if let Some(st) = state.as_mut() {
                        st.budget.max_frames = default_budget.max_frames;
                        st.last_message = format!("Updated max_frames = {}.", default_budget.max_frames);
                    }
                }
            }
            "x" => {
                if let Some(st) = state.as_mut() {
                    let extra = prompt_line("Extra X post/reply URL (or plain text note): ")?;
                    if !extra.is_empty() {
                        if extra.starts_with("http://") || extra.starts_with("https://") {
                            st.extra_urls.push(extra);
                            st.last_message =
                                format!("Added extra URL (total: {}). Re-run [1] to include.", st.extra_urls.len());
                        } else {
                            st.extra_notes.push(extra);
                            st.last_message = format!(
                                "Added attached context note (total: {}). Re-run [1] to include.",
                                st.extra_notes.len()
                            );
                        }
                    }
                }
            }
            "r" => {
                if let Some(st) = state.as_mut() {
                    let _ = run_all_stages(st, &mut |s| {
                        render_frame(Some(s), s.backend, &s.budget);
                    });
                }
            }
            "1" | "2" | "3" | "4" | "5" | "6" => {
                if let Some(st) = state.as_mut() {
                    let idx: usize = cmd.parse().unwrap_or(1) - 1;
                    let stage = StageId::ALL[idx];
                    let _ = run_stage(st, stage, &mut |s| {
                        render_frame(Some(s), s.backend, &s.budget);
                    });
                }
            }
            "n" => {
                if let Some(st) = state.as_ref() {
                    view_file_modal(&st.artifact_path("note"))?;
                }
            }
            "d" => {
                if let Some(st) = state.as_ref() {
                    view_file_modal(&st.artifact_path("debug"))?;
                }
            }
            "v" => {
                if let Some(st) = state.as_ref() {
                    let artifacts = st.list_artifacts();
                    let names: Vec<String> = artifacts
                        .iter()
                        .filter(|a| a.exists)
                        .map(|a| a.suffix.clone())
                        .collect();
                    let pick = prompt_line(&format!("Inspect suffix ({}): ", names.join(", ")))?;
                    if !pick.is_empty() {
                        view_file_modal(&st.artifact_path(pick.trim()))?;
                    }
                }
            }
            "o" => {
                if let Some(st) = state.as_mut() {
                    if st.run_dir.exists() {
                        let _ = Command::new("open").arg(&st.run_dir).spawn();
                        st.last_message = format!("Opened {} in Finder.", st.run_dir.display());
                    } else {
                        st.last_message = "Run folder does not exist yet — run [1] or [r] first.".to_string();
                    }
                }
            }
            _ => {
                if let Some(st) = state.as_mut() {
                    st.last_message = format!("Unknown command `{}` — see shortcuts below.", cmd);
                }
            }
        }
    }

    Ok(())
}

fn render_frame(
    state: Option<&RunState>,
    backend: crate::model::AiBackend,
    budget: &crate::model::BudgetConfig,
) {
    print!("{CLEAR}");
    println!(
        "{BOLD}{CYAN}proto1{RESET} {DIM}— Bookmark -> Grounded Obsidian Note Prototype (throwaway){RESET}"
    );
    println!(
        "{DIM}Backend:{RESET} {BOLD}{}{RESET}   {DIM}Budget:{RESET} links={}, comments={}, frames={}, depth=1",
        backend.as_str(),
        budget.max_links,
        budget.max_comments,
        budget.max_frames
    );
    println!("{DIM}────────────────────────────────────────────────────────────────────────────{RESET}");

    match state {
        None => {
            println!("\n{BOLD}No bookmark loaded.{RESET}");
            println!("{DIM}Paste a YouTube URL, X URL, or image URL/path directly below, or press [u].{RESET}\n");
        }
        Some(st) => {
            println!(
                "{BOLD}link_id:{RESET} {}   {BOLD}kind:{RESET} {}   {DIM}dir:{RESET} {}",
                st.link_id,
                st.kind.as_str(),
                st.run_dir.display()
            );
            println!(
                "{BOLD}input:{RESET}   {}",
                crate::fetch::truncate_str(&st.input, 72)
            );
            if let Some(title) = &st.title {
                println!(
                    "{BOLD}title:{RESET}   {} {DIM}({}){RESET}",
                    crate::fetch::truncate_str(title, 58),
                    st.author.as_deref().unwrap_or("unknown")
                );
            }

            println!("\n{BOLD}Pipeline Stages{RESET}");
            for (stage, status) in &st.stages {
                let color = match status {
                    crate::model::StageStatus::Done(_) => GREEN,
                    crate::model::StageStatus::Running => YELLOW,
                    crate::model::StageStatus::Failed(_) => RED,
                    crate::model::StageStatus::Skipped(_) => DIM,
                    crate::model::StageStatus::Pending => DIM,
                };
                println!(
                    "  {BOLD}[{}]{RESET} {color}{}{RESET} {:<32} {DIM}{}{RESET}",
                    stage.number(),
                    status.symbol(),
                    stage.label(),
                    status.detail()
                );
            }

            println!("\n{BOLD}Temp & Output Files{RESET} {DIM}(proto1/runs/{}/){RESET}", st.link_id);
            let artifacts = st.list_artifacts();
            for chunk in artifacts.chunks(2) {
                let mut row = String::from("  ");
                for a in chunk {
                    let entry = if a.exists {
                        format!(
                            "{GREEN}●{RESET} {:<26} {DIM}{:>4}L{:>6}B{RESET}",
                            a.filename, a.lines, a.bytes
                        )
                    } else {
                        format!("{DIM}○ {:<26}      —{RESET}", a.filename)
                    };
                    row.push_str(&format!("{:<44} ", entry));
                }
                println!("{}", row);
            }

            if !st.visuals.is_empty() {
                let ann_count = st
                    .visuals
                    .iter()
                    .filter(|v| v.annotated_rel_path.is_some())
                    .count();
                println!(
                    "\n{BOLD}Visuals:{RESET} {} real asset(s) ({} annotated)   {BOLD}Links:{RESET} {} candidate -> {} pursued",
                    st.visuals.len(),
                    ann_count,
                    st.candidates.len(),
                    st.link_plan.pursue.len()
                );
            }

            if let Some(last_dbg) = st.debug_entries.last() {
                println!(
                    "\n{BOLD}Last Trace:{RESET} {DIM}[{}]{RESET} {}",
                    last_dbg.stage, last_dbg.title
                );
            }
            println!("{BOLD}Status:{RESET}     {}", st.last_message);
        }
    }

    println!("{DIM}────────────────────────────────────────────────────────────────────────────{RESET}");
    println!(
        "{BOLD}[u]{RESET} {DIM}load URL/img{RESET}  {BOLD}[r]{RESET} {DIM}run all{RESET}  {BOLD}[1-6]{RESET} {DIM}step stage{RESET}  {BOLD}[n]{RESET} {DIM}view note{RESET}  {BOLD}[d]{RESET} {DIM}view debug{RESET}"
    );
    println!(
        "{BOLD}[v]{RESET} {DIM}view file{RESET}     {BOLD}[b]{RESET} {DIM}backend{RESET}  {BOLD}[l/f]{RESET} {DIM}limits{RESET}      {BOLD}[x]{RESET} {DIM}add extra{RESET}  {BOLD}[o]{RESET} {DIM}open dir{RESET}  {BOLD}[q]{RESET} {DIM}quit{RESET}"
    );
    let _ = io::stdout().flush();
}

fn view_file_modal(path: &Path) -> Result<()> {
    print!("{CLEAR}");
    println!("{BOLD}{CYAN}Viewing:{RESET} {}\n", path.display());
    match fs::read_to_string(path) {
        Ok(content) => {
            let lines: Vec<&str> = content.lines().collect();
            let show_cap = 120usize;
            for (i, l) in lines.iter().take(show_cap).enumerate() {
                println!("{DIM}{:>4} │{RESET} {}", i + 1, l);
            }
            if lines.len() > show_cap {
                println!(
                    "\n{DIM}... ({} more lines — open {} in your editor or Obsidian to read all){RESET}",
                    lines.len() - show_cap,
                    path.display()
                );
            }
        }
        Err(_) => {
            println!("{YELLOW}File not generated yet: {}{RESET}", path.display());
        }
    }
    let _ = prompt_line("\nPress Enter to return...");
    Ok(())
}

fn prompt_line(prompt: &str) -> Result<String> {
    print!("{BOLD}{}{RESET}", prompt);
    io::stdout().flush()?;
    let mut s = String::new();
    io::stdin().read_line(&mut s)?;
    Ok(s.trim().to_string())
}

fn expand_tilde(input: &str) -> String {
    if let Some(rest) = input.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{}/{}", home, rest);
        }
    }
    input.to_string()
}
