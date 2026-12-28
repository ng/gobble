use indicatif::{ProgressBar, ProgressStyle};
use std::{
    io::{self, IsTerminal},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Copy)]
pub enum Mode {
    ReadOnly,
    Write,
}

impl Mode {
    pub fn for_action(action: &crate::Action) -> Self {
        // Batch mode remains a read-only preview until the user confirms.
        if matches!(action, crate::Action::Clean { apply: true, .. }) {
            Self::Write
        } else {
            Self::ReadOnly
        }
    }

    pub fn label(self) -> console::StyledObject<&'static str> {
        match self {
            Self::ReadOnly => console::style("READ ONLY").green().bold(),
            Self::Write => console::style("WRITE").red().bold(),
        }
    }
}

// The hippo faces left. Round the distance down so it only finishes at 100%.
fn chomp(width: usize, completed: usize, total: usize) -> String {
    let travel = width.saturating_sub(console::measure_text_width("🦛"));
    let remaining = travel - travel * completed / total;
    let mut line: String = "·  ".chars().cycle().take(remaining).collect();
    line.push('🦛');
    line
}

const MAX_WORKERS: usize = 4;

#[derive(Default)]
pub struct Activity {
    operation: String,
    active: std::collections::VecDeque<(usize, String)>,
    completed: usize,
    total: usize,
}

fn short_path(path: &Path) -> String {
    let cwd = std::env::current_dir().ok();
    let short = cwd
        .as_ref()
        .and_then(|dir| path.strip_prefix(dir).ok())
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path);
    short.to_string_lossy().escape_debug().to_string()
}

// Keep the output directory visible even when the project path is long.
fn path_tail(path: &str, width: usize) -> String {
    let mut cells = console::measure_text_width(path);
    if cells <= width {
        return path.to_owned();
    }
    for (i, ch) in path.char_indices() {
        cells = cells.saturating_sub(console::measure_text_width(&path[i..i + ch.len_utf8()]));
        if cells < width {
            return format!("…{}", &path[i + ch.len_utf8()..]);
        }
    }
    String::new()
}

impl Activity {
    fn draw(&self, mode: Mode, elapsed: Duration, width: usize, height: usize) -> String {
        let mut lines = Vec::new();
        let badge = mode.label().for_stderr();
        let mut status = if self.total > 0 {
            if height >= 3 && width >= 3 {
                let track = chomp(width, self.completed, self.total);
                lines.push(console::style(track).for_stderr().cyan().to_string());
            }
            let percent = self.completed * 100 / self.total;
            format!(
                "{badge}  {percent}%  {} · {}/{} done",
                self.operation, self.completed, self.total
            )
        } else {
            let dot = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]
                [(elapsed.as_millis() / 100 % 10) as usize];
            format!("{badge}  {dot} {}", self.operation)
        };
        let timed = format!("{status} · {}s", elapsed.as_secs());
        if console::measure_text_width(&timed) <= width {
            status = timed;
        }
        lines.push(console::truncate_str(&status, width, "…").into_owned());
        // Keep the oldest active path in view while shorter jobs come and go.
        if let Some((_, path)) = self.active.front()
            && !path.is_empty()
            && height >= 2
        {
            let more = if self.active.len() > 1 && width >= 32 {
                format!("  +{} more", self.active.len() - 1)
            } else {
                String::new()
            };
            lines.push(format!(
                "{}{more}",
                path_tail(path, width.saturating_sub(more.len()))
            ));
        }
        lines.join("\n")
    }
}

pub enum Progress {
    Hidden,
    Log(Mode),
    Live(ProgressBar, Arc<Mutex<Activity>>),
}

impl Progress {
    pub fn new(cli: &crate::Cli) -> Self {
        let mode = cli.action.as_ref().map_or(Mode::ReadOnly, Mode::for_action);
        if cli.verbose {
            Self::Log(mode)
        } else if cli.quiet || cli.json {
            Self::Hidden
        } else if io::stderr().is_terminal() && io::stdout().is_terminal() {
            let activity = Arc::new(Mutex::new(Activity::default()));
            let active = activity.clone();
            let bar = ProgressBar::new_spinner().with_style(
                ProgressStyle::with_template("{activity}")
                    .unwrap()
                    .with_key(
                        "activity",
                        move |state: &indicatif::ProgressState, out: &mut dyn std::fmt::Write| {
                            let (height, width) = console::Term::stderr().size();
                            let frame = active.lock().unwrap().draw(
                                mode,
                                state.elapsed(),
                                width.into(),
                                height.into(),
                            );
                            let _ = out.write_str(&frame);
                        },
                    ),
            );
            bar.enable_steady_tick(Duration::from_millis(100));
            Self::Live(bar, activity)
        } else {
            Self::Hidden
        }
    }

    // Bounded workers share a queue. Collect in input order so timing can't change candidate numbers.
    pub fn parallel<T: Sync, R: Send>(
        &self,
        items: &[T],
        operation: &str,
        path: impl Fn(&T) -> &Path + Sync,
        work: impl Fn(&Path) -> R + Sync,
    ) -> Vec<R> {
        let mut results: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
        let jobs = Mutex::new(items.iter().zip(&mut results));
        if let Self::Live(_, activity) = self {
            *activity.lock().unwrap() = Activity {
                operation: operation.to_owned(),
                total: items.len(),
                ..Activity::default()
            };
        }
        std::thread::scope(|scope| {
            for worker in 0..items.len().min(MAX_WORKERS) {
                let (jobs, path, work) = (&jobs, &path, &work);
                scope.spawn(move || {
                    loop {
                        let job = jobs.lock().unwrap().next();
                        let Some((item, slot)) = job else { break };
                        let input = path(item);
                        if let Self::Live(bar, activity) = self {
                            activity
                                .lock()
                                .unwrap()
                                .active
                                .push_back((worker, short_path(input)));
                            bar.tick();
                        } else {
                            self.show(operation, input);
                        }
                        *slot = Some(work(input));
                        if let Self::Live(bar, activity) = self {
                            let mut activity = activity.lock().unwrap();
                            activity.completed += 1;
                            activity.active.retain(|(id, _)| *id != worker);
                            let finished = activity.completed == activity.total;
                            drop(activity);
                            if finished {
                                bar.force_draw();
                            } else {
                                bar.tick();
                            }
                        }
                    }
                });
            }
        });
        results.into_iter().map(Option::unwrap).collect()
    }

    pub fn counted(&self, index: usize, total: usize, operation: &str, path: &Path) {
        self.show(&format!("{operation} [{index}/{total}]"), path);
    }

    pub fn show(&self, operation: &str, path: &Path) {
        if matches!(self, Self::Hidden) {
            return;
        }
        let path_text = path.to_string_lossy().escape_debug().to_string();
        match self {
            Self::Live(bar, activity) => {
                *activity.lock().unwrap() = Activity {
                    operation: operation.to_owned(),
                    active: [(0, short_path(path))].into(),
                    ..Activity::default()
                };
                bar.tick();
            }
            Self::Log(mode) if io::stderr().is_terminal() => eprintln!(
                "  {} {}  {path_text}",
                mode.label().for_stderr(),
                console::style(operation).for_stderr().bold()
            ),
            Self::Log(_) => eprintln!("{operation}  {path_text}"),
            Self::Hidden => {}
        }
    }
}

#[test]
fn chomp_matches_completed_work_without_looping() {
    for width in [20, 80, 160] {
        for done in 0..=4 {
            let frame = chomp(width, done, 4);
            assert_eq!(
                console::measure_text_width(&frame),
                width - (width - 2) * done / 4
            );
        }
        assert_eq!(chomp(width, 4, 4), "🦛");
        assert_ne!(chomp(width, 99, 100), "🦛");
    }
}

#[test]
fn parallel_results_preserve_input_order() {
    let paths: Vec<_> = (0..12)
        .map(|i| std::path::PathBuf::from(i.to_string()))
        .collect();
    let results =
        Progress::Hidden.parallel(&paths, "Testing", std::path::PathBuf::as_path, |path| {
            if path == Path::new("0") {
                std::thread::sleep(Duration::from_millis(10));
            }
            path.to_owned()
        });
    assert_eq!(results, paths);
}

#[test]
fn one_hippo_keeps_the_oldest_active_path_visible() {
    let mut a = Activity {
        operation: "Measuring".into(),
        active: [(0, "app/node_modules".into()), (1, "docs/.next".into())].into(),
        completed: 0,
        total: 2,
    };
    let start = a.draw(Mode::ReadOnly, Duration::ZERO, 80, 24);
    let next = a.draw(Mode::ReadOnly, Duration::from_millis(250), 80, 24);
    assert_eq!(start.matches('🦛').count(), 1);
    assert_eq!(start.lines().next(), next.lines().next());
    assert!(start.contains("READ ONLY") && start.contains("0%"));
    assert!(start.lines().skip(1).eq(next.lines().skip(1)));
    assert!(start.ends_with("app/node_modules  +1 more"));
    a.active.pop_front();
    a.completed += 1;
    let halfway = a.draw(Mode::ReadOnly, Duration::from_secs(5), 80, 24);
    assert!(halfway.contains("50%") && halfway.contains("1/2 done"));
    let narrow = a.draw(Mode::ReadOnly, Duration::ZERO, 20, 2);
    assert!(!narrow.contains('🦛'));
    assert!(narrow.ends_with("docs/.next"));
    assert_eq!(path_tail("project/target", 0), "");
    assert_eq!(
        path_tail("very/long/project/node_modules", 14),
        "…/node_modules"
    );
}

#[test]
fn unknown_work_has_no_percentage_or_track() {
    let a = Activity {
        operation: "Checking open files".into(),
        ..Activity::default()
    };
    let frame = a.draw(Mode::Write, Duration::from_secs(9), 80, 24);
    assert!(frame.contains("WRITE"));
    assert!(!frame.contains('%') && !frame.contains('🦛'));
}
