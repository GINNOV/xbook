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

pub fn identity(state: &RunState) {
    let name = state.run_dir.file_name().unwrap().to_string_lossy();
    let label = if state.kind == crate::model::LinkKind::Image {
        "Input label"
    } else {
        "Source"
    };
    println!("{label} {} · run {name}", state.link_id);
    if state.run_dir.join(".resume.json").is_file() && !state.artifact_path("note").is_file() {
        println!("Checkpoint · resume {name}");
    } else if name != state.link_id {
        println!("Repeat input · prior folders kept");
        for dir in state.previous_runs() {
            let previous = dir.file_name().unwrap().to_string_lossy();
            if dir.join(".resume.json").is_file()
                && !dir.join(format!("{}_note.md", state.link_id)).is_file()
            {
                println!("Previous checkpoint · resume {previous}");
                break;
            }
        }
    }
}

pub fn progress(state: &RunState) {
    println!("  -> {}", state.last_message.replace(char::is_control, " "));
    if !state
        .stages
        .iter()
        .any(|(_, status)| matches!(status, crate::model::StageStatus::Running))
    {
        state.jobs.show();
    }
}

pub fn run_interactive_tui(
    initial: Option<&str>,
    destination: &crate::Destination,
    mut settings: crate::ai::Settings,
) -> Result<()> {
    let runs_root = &destination.runs;
    crate::supervisor::listen();
    let mut default_backend = settings
        .default
        .backend
        .take()
        .unwrap_or_else(crate::ai::detect_default_backend);
    let mut state = initial
        .map(|input| crate::new_run(&expand_tilde(input), runs_root, default_backend))
        .transpose()?;
    let mut options = crate::profile::Options {
        profile: crate::profile::parse(settings.profile.as_deref().unwrap_or("auto"))?,
        ..Default::default()
    };
    if let Some(st) = &mut state {
        st.settings = settings.clone();
        options.apply(st);
    }

    loop {
        render_frame(state.as_ref(), default_backend, &options);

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

        let input = match cmd {
            "u" | "url" => prompt_line("Paste YouTube URL, X URL, or image URL/path: ")?,
            s if s.starts_with("http://")
                || s.starts_with("https://")
                || s.starts_with('/')
                || s.starts_with("~/")
                || Path::new(s).is_file() =>
            {
                s.into()
            }
            _ => String::new(),
        };
        if !input.is_empty() {
            let mut next = crate::new_run(&expand_tilde(&input), runs_root, default_backend)?;
            if state.is_some() {
                options.goal.clear();
            }
            next.settings = settings.clone();
            next.lesson_goal = options.goal.clone();
            options.apply(&mut next);
            state = Some(next);
            continue;
        }

        match cmd {
            "q" | "quit" | "exit" => break,
            "u" | "url" => continue,
            "b" => {
                default_backend = default_backend.next();
                if let Some(st) = state.as_mut() {
                    st.backend = default_backend;
                    st.last_message =
                        format!("Switched AI backend to `{}`.", default_backend.as_str());
                }
            }
            "l" | "f" | "c" | "g" | "p" | "profile" => {
                let profile_change = matches!(cmd, "p" | "profile" | "g");
                if let Some(st) = &mut state
                    && profile_change
                    && st.run_dir.exists()
                {
                    st.last_message =
                        "Profile locked for this run. Paste again to start fresh.".into();
                    continue;
                }
                match cmd {
                    "g" => {
                        options.goal =
                            prompt_line("Goal (triage, tutorial, dense demonstration or blank): ")?;
                        if let Some(st) = &mut state {
                            st.lesson_goal = options.goal.clone();
                        }
                    }
                    "p" | "profile" => {
                        let name = prompt_line("Profile (quick, deep, comprehensive or auto): ")?;
                        if let Ok(choice) = crate::profile::parse(&name) {
                            options.profile = choice;
                        } else {
                            if let Some(st) = &mut state {
                                st.last_message = "Unknown profile. Kept current selection.".into();
                            }
                            continue;
                        }
                    }
                    _ => {
                        let (name, cap) = match cmd {
                            "l" => ("links", &mut options.links),
                            "f" => ("frame candidates", &mut options.frames),
                            _ => ("comments", &mut options.comments),
                        };
                        let value = prompt_line(&format!(
                            "Max {name} (0 allowed, blank for profile limit): "
                        ))?;
                        if value.is_empty() {
                            *cap = None;
                        } else if let Ok(n) = value.parse() {
                            *cap = Some(n);
                        } else {
                            continue;
                        }
                    }
                }
                if let Some(st) = &mut state {
                    options.apply(st);
                    st.last_message = "Press Enter to run with these settings.".into();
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
            s if s.starts_with("resume ") => {
                let name = s["resume ".len()..].trim();
                if state
                    .as_ref()
                    .is_none_or(|st| st.run_dir != runs_root.join(name))
                {
                    match crate::restore(runs_root, name) {
                        Ok(mut saved) => {
                            default_backend = saved.backend;
                            options.links = Some(saved.budget.max_links);
                            options.comments = Some(saved.budget.max_comments);
                            options.frames = Some(saved.budget.max_frames);
                            if let Err(e) = crate::pipeline::continue_run(
                                &mut saved,
                                destination,
                                &mut progress,
                            ) {
                                saved.last_message = e.to_string();
                            }
                            state = Some(saved);
                        }
                        Err(e) => {
                            let _ = prompt_line(&format!("{e}. Press Enter to return."))?;
                        }
                    }
                } else if let Some(st) = &mut state
                    && let Err(e) = crate::pipeline::resume(st, destination, &mut progress)
                {
                    st.last_message = e.to_string();
                }
            }
            "r" | "resume" | "1" | "2" | "3" | "4" | "5" | "6" => {
                if let Some(st) = &mut state {
                    if matches!(cmd, "r" | "1") {
                        if st.artifact_path("note").is_file() {
                            let mut next = crate::new_run(&st.input, runs_root, default_backend)?;
                            options.goal.clear();
                            options.apply(&mut next);
                            next.settings = settings.clone();
                            *st = next;
                        }
                        match crate::repeat::handle(st, destination, None, None, true) {
                            Ok(false) => (),
                            handled => {
                                if let Err(e) = handled {
                                    println!("{e:#}");
                                }
                                prompt_line("Press Enter to return.")?;
                                state = None;
                                options.goal.clear();
                                continue;
                            }
                        }
                    }
                    let result = match cmd {
                        "resume" => crate::pipeline::resume(st, destination, &mut progress),
                        "r" => run_all_stages(st, destination, &mut progress),
                        _ => run_stage(
                            st,
                            StageId::ALL[cmd.parse::<usize>()? - 1],
                            destination,
                            &mut progress,
                        ),
                    };
                    if let Err(e) = result {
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
    options: &crate::profile::Options,
) {
    print!("{CLEAR}");
    println!("{BOLD}{CYAN}XBook{RESET}  Bookmark to Obsidian");
    println!("{DIM}Ego Lite  ·  {}{RESET}", backend.as_str());
    if let Some(st) = state {
        identity(st);
        options.describe(st);
        st.jobs.show();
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
                crate::fetch::truncate_str(status.detail(), 50).replace(char::is_control, " ")
            );
        }
        if st.artifact_path("note").is_file() {
            println!("\n{GREEN}Note ready{RESET} · Press Enter to read it");
            println!("{DIM}{}{RESET}", st.artifact_path("note").display());
        } else {
            println!(
                "\n{}",
                crate::fetch::truncate_str(&st.last_message, 200).replace(char::is_control, " ")
            );
        }
        println!(
            "\n{BOLD}r{RESET} run   {BOLD}1–6{RESET} step   {BOLD}x{RESET} add context   {BOLD}v{RESET} evidence   {BOLD}d{RESET} debug   {BOLD}o{RESET} folder"
        );
    } else {
        println!("{BOLD}Paste a YouTube or X link, an image URL, or a local image path.{RESET}");
        println!("{DIM}Review the source, then press Enter to create your note.{RESET}\n");
    }
    println!(
        "{DIM}u new bookmark   b model   p profile   g goal   l links   c comments   f frames   q quit{RESET}"
    );
    println!("Enter accepts · resume <folder> verifies a checkpoint");
    println!("During work: pause · inspect · resume · stop (press Enter)");
    let _ = io::stdout().flush();
}

fn view_file_modal(path: &Path) -> Result<()> {
    display_note(path);
    let _ = prompt_line("\nPress Enter to return...");
    Ok(())
}

pub(crate) fn display_note(path: &Path) {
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
}

pub(crate) fn prompt_line(prompt: &str) -> Result<String> {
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
