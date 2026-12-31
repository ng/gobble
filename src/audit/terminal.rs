use super::Report;
use crate::{
    Action, Progress,
    platform::{self, TRASH, Trash},
    progress::Mode,
};
use console::{Term, measure_text_width, style};
use indicatif::HumanBytes;
use std::path::Path;

fn location(path: &Path) -> String {
    let mut text = String::new();
    let home = std::env::home_dir();
    let path = match home.as_ref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(relative) => {
            text.push('~');
            text.push(std::path::MAIN_SEPARATOR);
            relative
        }
        None => path,
    };
    text.push_str(&platform::printable(&path.to_string_lossy()));
    text
}

fn meter(bytes: u64, largest: u64) -> String {
    let filled = (12.0 * bytes as f64 / largest.max(1) as f64).round() as usize;
    let filled = filled.clamp(usize::from(bytes > 0), 12);
    format!(
        "{}{}",
        style("━".repeat(filled)).cyan(),
        style("─".repeat(12 - filled)).dim()
    )
}

// Only print a command if the shell can reproduce the original path exactly.
fn shell_path(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    platform::shell_quote(text)
}

fn size_label(bytes: u64) -> console::StyledObject<String> {
    style(format!("{:>11}", HumanBytes(bytes).to_string()))
}

/// A fixed-width column, so the paths after it stay aligned.
fn age_label(size: &super::Size) -> String {
    format!("{:<13}", size.age().unwrap_or_default())
}

fn display_path(path: &Path, cwd: Option<&Path>) -> std::path::PathBuf {
    let short = cwd.and_then(|base| path.strip_prefix(base).ok());
    match short {
        Some(p) if p.as_os_str().as_encoded_bytes().starts_with(b"-") => Path::new(".").join(p),
        Some(p) if !p.as_os_str().is_empty() => p.to_owned(),
        _ => path.to_owned(),
    }
}

impl Report {
    pub(crate) fn print_terminal(&self, action: &Action, root: &Path, progress: Progress) {
        let cwd = std::env::current_dir().ok();
        let relative = |path: &Path| display_path(path, cwd.as_deref());
        let scan = matches!(action, Action::Scan | Action::Caches);
        let mut previews = Vec::new();
        let mut skipped = Vec::new();
        if scan {
            for (d, check) in self.candidates(&progress) {
                let path = location(&relative(&d.path));
                match check {
                    Ok(()) => previews.push((d.bytes, age_label(d), path)),
                    Err(reason) => skipped.push((d.bytes, age_label(d), path, reason.to_string())),
                }
            }
        }
        let compact = !matches!(progress, Progress::Log(_))
            && std::io::IsTerminal::is_terminal(&std::io::stderr());
        drop(progress);
        if matches!(action, Action::All { .. }) {
            self.print_warnings(compact);
        }
        let total = self.directories.iter().map(|d| d.bytes).sum::<u64>();
        let title = style("Gobble").bold().cyan();
        println!("🦛  {title}  ·  {}", Mode::for_action(action).label());
        let mut metrics = Vec::new();
        let label = match action {
            Action::Scan | Action::Caches => Some("Build folders".to_owned()),
            Action::All { .. } => Some(format!("Eligible for {TRASH}")),
            Action::Scratch => Some("Scratchpads".into()),
            Action::Clean { apply: true, .. } => Some(format!("Moved to {TRASH}")),
            Action::Clean { apply: false, .. } => Some("Selected folder".into()),
            Action::Inspect { .. } => Some("Inspected folder".into()),
            Action::Trees => None,
        };
        if let Some(label) = label
            && !self.directories.is_empty()
        {
            metrics.push(format!(
                "{label}  {}",
                style(HumanBytes(total)).bold().cyan()
            ));
        }
        if let Some(disk) = &self.disk {
            metrics.push(format!(
                "Available  {}",
                style(HumanBytes(disk.available_bytes)).bold().green()
            ));
            metrics.push(format!(
                "Total  {}",
                style(HumanBytes(disk.total_bytes)).bold()
            ));
        }
        if !metrics.is_empty() {
            let line = metrics.join("  ·  ");
            if measure_text_width(&line) + 2 <= usize::from(Term::stdout().size().1) {
                println!("  {line}");
            } else {
                println!("  {}", metrics.join("\n  "));
            }
        }

        if !self.trees.is_empty() {
            println!(
                "\n  {}  {}",
                style("Git worktrees · information only").bold(),
                style(self.trees.len()).dim()
            );
            for tree in &self.trees {
                let state = tree.state();
                let status = style(format!("{state:<9}"));
                let status = match state {
                    "clean" => status.green(),
                    "changed" => status.yellow(),
                    "locked" => status.magenta(),
                    "stale registration" => status.red(),
                    _ => status.dim(),
                };
                let branch = tree.branch.as_deref().unwrap_or("detached");
                let base = tree
                    .contained_in
                    .as_ref()
                    .map(|b| format!("  in {b}"))
                    .unwrap_or_default();
                println!(
                    "  {status}  {}{}  {}",
                    style(branch).bold(),
                    style(base).dim(),
                    location(&relative(&tree.path))
                );
            }
        }

        if let Some((largest, ..)) = previews.first() {
            let width = usize::from(Term::stdout().size().1);
            let bars = previews.len() > 1
                && previews
                    .iter()
                    .all(|(.., path)| 44 + measure_text_width(path) <= width);
            let subtotal = previews.iter().map(|(bytes, ..)| bytes).sum::<u64>();
            println!(
                "\n  {}  {}",
                style("Build folders to check").bold(),
                style(HumanBytes(subtotal)).cyan()
            );
            for (bytes, age, path) in &previews {
                let bar = if bars {
                    format!("{}  ", meter(*bytes, *largest))
                } else {
                    String::new()
                };
                println!(
                    "  {}  {bar}{}  {path}",
                    size_label(*bytes).cyan().bold(),
                    style(age).dim()
                );
            }
        }
        if !skipped.is_empty() {
            println!("\n  {}", style("Skipped").yellow().bold());
            let longest = skipped
                .iter()
                .map(|(_, _, path, _)| measure_text_width(path))
                .max()
                .unwrap_or_default();
            for (bytes, age, path, reason) in &skipped {
                let padding = " ".repeat(longest - measure_text_width(path));
                println!(
                    "  {}  {}  {path}{padding}  {}",
                    size_label(*bytes).dim(),
                    style(age).dim(),
                    style(reason).dim()
                );
            }
        }
        if !scan && !self.directories.is_empty() {
            let heading = match action {
                Action::All { apply: true } => format!("Move to {TRASH} if you confirm"),
                Action::All { apply: false } => "Passed cleanup checks".into(),
                Action::Clean { apply: false, .. } => "Cleanup preview".into(),
                Action::Clean { apply: true, .. } => format!("Moved to {TRASH}"),
                Action::Inspect { .. } => "Measured only".into(),
                _ => "Scratchpads".into(),
            };
            println!("\n  {}", style(heading).bold());
            for d in &self.directories {
                println!(
                    "  {}  {}  {}",
                    size_label(d.bytes).cyan().bold(),
                    style(age_label(d)).dim(),
                    if matches!(action, Action::All { apply: true }) {
                        location(&d.path)
                    } else {
                        location(&relative(&d.path))
                    }
                );
            }
        }
        if !matches!(action, Action::Scratch | Action::Clean { apply: true, .. }) {
            for (name, note) in self.notes() {
                println!("\n  {}  {note}.", style(name).yellow().bold());
            }
        }
        match action {
            Action::Clean { apply: false, .. } => {
                println!(
                    "\n  Preview only. Nothing was moved. Review the contents before proceeding."
                );
                if let Err(reason) = Trash::system().require() {
                    println!("  {reason}.");
                } else if let Some(path) =
                    self.directories.first().and_then(|d| shell_path(&d.path))
                {
                    println!(
                        "  To move this directory to {TRASH}, run\n\n    {} {path} --apply",
                        style("gobble clean").bold()
                    );
                }
            }
            Action::All { apply: true } if !self.directories.is_empty() => {}
            Action::Inspect { .. } | Action::All { .. } | Action::Clean { apply: true, .. } => {
                if let Some(message) = &self.action {
                    println!("\n  {}", platform::printable(message));
                }
            }
            Action::Trees => {
                println!("\n  Run gobble caches with the same --root to find build directories.")
            }
            Action::Scratch if self.directories.is_empty() => println!("  No scratchpads found."),
            Action::Scratch => {
                println!("  Scratchpads can contain active work. Gobble leaves them alone.")
            }
            _ if self.directories.is_empty() && !self.warnings.is_empty() => {
                println!("  No build folders were measured. Check the warnings.");
            }
            _ if self.directories.is_empty() => {
                println!("  No build folders found.")
            }
            _ if previews.is_empty() => {
                println!("\n  All measured folders were skipped.")
            }
            _ => {}
        }
        let suffix = if root == Path::new(".") {
            String::new()
        } else if let Some(arg) = shell_path(root) {
            format!(" --root={arg}")
        } else {
            return;
        };
        if !previews.is_empty() {
            println!(
                "\n  {}  Check all folders without moving files",
                style(format!("gobble all{suffix}")).cyan().bold()
            );
        }
        if cfg!(any(target_os = "macos", windows))
            && (!previews.is_empty()
                || (matches!(action, Action::All { apply: false }) && !self.directories.is_empty()))
        {
            let cmd =
                if std::env::current_exe().is_ok_and(|p| p.with_file_name("gobble!").is_file()) {
                    "gobble!"
                } else {
                    "gobble all --apply"
                };
            let spacing = if previews.is_empty() { "\n  " } else { "  " };
            println!(
                "{spacing}{}  Review and confirm before moving to {TRASH}",
                style(format!("{cmd}{suffix}")).bold()
            );
        }
    }
}

#[test]
fn meters_scale_to_the_largest_directory() {
    for (bytes, largest, expected) in [(0, 0, 0), (1, 100, 1), (50, 100, 6), (100, 100, 12)] {
        assert_eq!(meter(bytes, largest).matches('━').count(), expected);
    }
}

#[cfg(unix)]
#[test]
fn preview_paths_are_single_shell_arguments() {
    let path = Path::new("/tmp/it's a $project/target");
    let command = format!("printf %s {}", shell_path(path).unwrap());
    let output = std::process::Command::new("sh")
        .args(["-c", &command])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, path.as_os_str().as_encoded_bytes());
    assert!(shell_path(Path::new("/tmp/line\nbreak/target")).is_none());
}

#[test]
fn displayed_paths_are_relative_only_inside_the_current_directory() {
    let cwd = Some(Path::new("/workspace"));
    for (input, expected) in [
        ("/workspace/app/target", "app/target"),
        ("/workspace/-app/target", "./-app/target"),
        ("/workspace-other/target", "/workspace-other/target"),
    ] {
        let shown = display_path(Path::new(input), cwd);
        assert_eq!(shown.to_str().unwrap().replace('\\', "/"), expected);
    }
}

#[test]
fn home_paths_are_abbreviated_only_for_display() {
    let home = std::env::home_dir().unwrap();
    assert_eq!(
        location(&home.join("project").join("target")).replace('\\', "/"),
        "~/project/target"
    );
    assert_eq!(
        shell_path(Path::new("project/target")).unwrap(),
        "project/target"
    );
}

#[test]
fn scratch_reports_handle_empty_and_populated_namespaces() {
    let mut report = Report::default();
    let render =
        |report: &Report| report.print_terminal(&Action::Scratch, Path::new("."), Progress::Hidden);
    render(&report);
    report.directories.push(super::Size {
        path: "/tmp/test/scratchpad".into(),
        bytes: 1024,
        last_used_unix: None,
        note: None,
    });
    render(&report);
    assert!(report.action.is_none());
}
