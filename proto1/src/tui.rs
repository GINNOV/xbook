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
    crate::supervisor::listen();
    let mut default_backend = crate::ai::detect_default_backend();
    let mut default_budget = crate::model::BudgetConfig::default();

    loop {
        render_frame(state.as_ref(), default_backend, &default_budget);

        print!("\n{BOLD}›{RESET} ");
        io::stdout().flush()?;

        let Some(line) = crate::supervisor::line() else {
            break;
        };
        let cmd = line.trim();
        let cmd = if cmd.is_empty() {
            match state.as_ref() {
                Some(st) if st.artifact_path("note").is_file() => "n",
                Some(_) => "r",
                None => continue,
            }
        } else {
            cmd
        };

        // Allow pasting a URL or file path directly at the prompt!
        if cmd.starts_with("http://")
            || cmd.starts_with("https://")
            || cmd.starts_with('/')
            || cmd.starts_with("~/")
            || Path::new(cmd).is_file()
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
                    st.last_message =
                        format!("Switched AI backend to `{}`.", default_backend.as_str());
                }
            }
            "l" => {
                let v = prompt_line("Max depth-1 links to pursue (0-5): ")?;
                if let Ok(n) = v.parse::<usize>() {
                    default_budget.max_links = n.min(5);
                    if let Some(st) = state.as_mut() {
                        st.budget.max_links = default_budget.max_links;
                        st.last_message =
                            format!("Updated max_links = {}.", default_budget.max_links);
                    }
                }
            }
            "f" => {
                let v = prompt_line("Max YouTube frames to extract (0-6): ")?;
                if let Ok(n) = v.parse::<usize>() {
                    default_budget.max_frames = n.min(6);
                    if let Some(st) = state.as_mut() {
                        st.budget.max_frames = default_budget.max_frames;
                        st.last_message =
                            format!("Updated max_frames = {}.", default_budget.max_frames);
                    }
                }
            }
            "x" => {
                if let Some(st) = state.as_mut() {
                    let extra = prompt_line("Extra X post/reply URL (or plain text note): ")?;
                    if !extra.is_empty() {
                        if st.kind == crate::model::LinkKind::X
                            && crate::model::extract_x_status_id(&extra).is_some()
                        {
                            st.extra_urls.push(extra);
                            st.last_message = format!(
                                "Added extra URL (total: {}). Re-run [1] to include.",
                                st.extra_urls.len()
                            );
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
            "resume" => {
                if let Some(st) = state.as_mut()
                    && let Err(e) = crate::pipeline::resume(st, &mut |s| {
                        render_frame(Some(s), s.backend, &s.budget)
                    })
                {
                    st.last_message = e.to_string();
                }
            }
            "r" => {
                if let Some(st) = state.as_mut()
                    && let Err(e) = run_all_stages(st, &mut |s| {
                        render_frame(Some(s), s.backend, &s.budget);
                    })
                {
                    st.last_message = e.to_string();
                }
            }
            "1" | "2" | "3" | "4" | "5" | "6" => {
                if let Some(st) = state.as_mut() {
                    let idx: usize = cmd.parse().unwrap_or(1) - 1;
                    let stage = StageId::ALL[idx];
                    if let Err(e) = run_stage(st, stage, &mut |s| {
                        render_frame(Some(s), s.backend, &s.budget);
                    }) {
                        st.last_message = e.to_string();
                    }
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
                    if names.contains(&pick) {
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
                        st.last_message =
                            "Run folder does not exist yet — run [1] or [r] first.".to_string();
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
    println!("{BOLD}{CYAN}XBook{RESET}  Bookmark to Obsidian");
    println!(
        "{DIM}Ego Lite  ·  {}  ·  {} links  ·  {} comments  ·  {} frames{RESET}\n",
        backend.as_str(),
        budget.max_links,
        budget.max_comments,
        budget.max_frames
    );
    if let Some(st) = state {
        println!(
            "{BOLD}{}{RESET}",
            crate::fetch::truncate_str(st.title.as_deref().unwrap_or(&st.input), 76)
                .replace(char::is_control, " ")
        );
        if let Some(author) = &st.author {
            println!("{DIM}{}{RESET}", author.replace(char::is_control, " "));
        }
        println!();
        for (stage, status) in &st.stages {
            let color = match status {
                crate::model::StageStatus::Done(_) => GREEN,
                crate::model::StageStatus::Running => YELLOW,
                crate::model::StageStatus::Failed(_) => RED,
                _ => DIM,
            };
            println!(
                "{DIM}{}{RESET}  {color}{}{RESET}  {:<22} {DIM}{}{RESET}",
                stage.number(),
                status.symbol(),
                stage.label(),
                crate::fetch::truncate_str(status.detail(), 50)
            );
        }
        if st.artifact_path("note").is_file() {
            println!("\n{GREEN}Note ready{RESET} · Press Enter to read it");
            println!("{DIM}{}{RESET}", st.artifact_path("note").display());
        } else {
            println!("\n{}", crate::fetch::truncate_str(&st.last_message, 200));
        }
        println!(
            "\n{BOLD}r{RESET} run   {BOLD}1–6{RESET} step   {BOLD}x{RESET} add context   {BOLD}v{RESET} evidence   {BOLD}d{RESET} debug   {BOLD}o{RESET} folder"
        );
    } else {
        println!("{BOLD}Paste a YouTube or X link, an image URL, or a local image path.{RESET}");
        println!("{DIM}Review the source, then press Enter to create your note.{RESET}\n");
    }
    println!("{DIM}u new bookmark   b model   l links   f frames   q quit{RESET}");
    let _ = io::stdout().flush();
}

fn view_file_modal(path: &Path) -> Result<()> {
    print!("{CLEAR}");
    println!("{BOLD}{CYAN}Viewing:{RESET} {}\n", path.display());
    match fs::read_to_string(path) {
        Ok(content) => {
            let lines: Vec<&str> = content.lines().collect();
            let show_cap = 120usize;
            for l in lines.iter().take(show_cap) {
                let safe = l.replace(char::is_control, " ");
                if let Some(heading) = safe.strip_prefix("## ") {
                    println!("{BOLD}{CYAN}{heading}{RESET}");
                } else {
                    println!("{safe}");
                }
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
    let s = crate::supervisor::line().unwrap_or_default();
    Ok(s.trim().to_string())
}

fn expand_tilde(input: &str) -> String {
    if let Some(rest) = input.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{}/{}", home, rest);
    }
    input.to_string()
}
