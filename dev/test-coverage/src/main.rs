//! Runs every test and measures the lines they cover: the server's Rust with
//! LLVM's instrumentation, and the browser's scripts in src/public with copies
//! that count their lines. Fails below 100%. See docs/development/coverage.md.
mod scripts;

use aws_lc_rs::digest;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// How often each line that can run did.
type Lines = BTreeMap<usize, u64>;

const REPORTS: &str = "coverage/unit";

/// Only in builds for the test suite, which it lets stand in for Reddit.
const NOT_MEASURED: &str = "src/test_hooks.rs";

fn main() -> ExitCode {
    let update_badge = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [option] if option == "--update-badge" => true,
        _ => {
            eprintln!("Usage: cargo coverage [--update-badge]");
            return ExitCode::FAILURE;
        }
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("the repository exists");
    match measure(&root, update_badge) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn measure(root: &Path, update_badge: bool) -> Result<()> {
    let reports = root.join(REPORTS);
    let raw = reports.join("raw");
    if reports.exists() {
        fs::remove_dir_all(&reports)?;
    }
    fs::create_dir_all(&raw)?;

    let cargo = Cargo::new(root)?;
    // Counts left from other source, or from the last run, would be added in.
    cargo.run("Cleaning", &["llvm-cov", "clean", "--workspace"])?;
    cargo.run("Building", &["test", "--locked", "--no-run"])?;

    // The checkout's own scripts never count: the tests get copies that do.
    let copies = raw.join("scripts");
    fs::create_dir_all(copies.join("public"))?;
    let mut lines: BTreeMap<String, Lines> = BTreeMap::new();
    let browser = source_files(root, "src/public", "js")?;
    for name in &browser {
        let (code, counted) = scripts::counting(name, &fs::read_to_string(root.join(name))?);
        fs::write(copies.join(name.strip_prefix("src/").unwrap()), code)?;
        // Every script starts at zero, including ones no test ever loads.
        lines.insert(name.clone(), counted.into_iter().map(|line| (line, 0)).collect());
    }

    let passed = cargo.test(&copies)?;
    for hit in fs::read_to_string(copies.join("hits"))?.lines() {
        let (name, line) = hit.rsplit_once(':').ok_or("a script's count has no line")?;
        let count = lines.get_mut(name).and_then(|lines| lines.get_mut(&line.parse().ok()?));
        *count.ok_or_else(|| format!("{hit} isn't a line that counts"))? += 1;
    }
    let lcov = raw.join("rust.info");
    cargo.run("Reporting", &["llvm-cov", "report", "--lcov", "--output-path", lcov.to_str().unwrap()])?;
    lines.extend(rust_lines(root, &fs::read_to_string(lcov)?)?);

    // Every source file is in the total, unless it has nothing to run.
    let files: Vec<String> = source_files(root, "src", "rs")?.into_iter().chain(browser.clone()).collect();
    let has_function = Regex::new(r"\bfn \w")?;
    let mut hash = digest::Context::new(&digest::SHA256);
    for name in &files {
        let source = fs::read_to_string(root.join(name))?;
        for part in [name, "\0", &source, "\0"] {
            hash.update(part.as_bytes());
        }
        if !lines.contains_key(name) && has_function.is_match(&source) {
            return Err(format!("{name} was not measured").into());
        }
    }
    // Reached only by the programs the tests start, which are separate processes.
    if !lines.get("src/main.rs").is_some_and(|lines| lines.values().any(|count| *count > 0)) {
        return Err("The programs' coverage was not collected".into());
    }

    let measured: Vec<(&String, &Lines)> = files.iter().filter_map(|name| Some((name, lines.get(name)?))).collect();
    let all = Total::of(measured.iter().map(|(_, lines)| *lines));
    let rust = Total::of(measured.iter().filter(|(name, _)| name.ends_with(".rs")).map(|(_, lines)| *lines));
    let scripts = Total::of(browser.iter().map(|name| &lines[name]));
    let hash: String = hash.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
    let by_file: Map<String, Value> =
        measured.iter().map(|(name, lines)| (name.to_string(), Total::of([*lines]).json())).collect();
    let summary = json!({
        "metric": "Line coverage",
        "covered": all.covered,
        "total": all.total,
        "percent": all.percent(),
        "rust": rust.json(),
        "browser": scripts.json(),
        "tests": { "passed": passed, "skipped": 0, "failed": 0 },
        "sourceSha256": hash,
        "files": by_file,
    });
    let summary = format!("{}\n", serde_json::to_string_pretty(&summary)?);
    fs::write(reports.join("summary.json"), &summary)?;
    fs::write(
        reports.join("lcov.info"),
        measured.iter().map(|(name, lines)| lcov_record(name, lines)).collect::<String>(),
    )?;

    println!("\nLine coverage: {all} ({} files, {passed} tests)", measured.len());
    println!("  Rust: {rust}\n  Browser scripts: {scripts}\nReports: {REPORTS}/");
    // Compare the counts: a rounded percentage can say 100.00 with a line missed.
    if all.covered < all.total {
        let missed = measured.iter().filter_map(|(name, lines)| {
            let missed: Vec<String> =
                lines.iter().filter(|(_, count)| **count == 0).map(|(line, _)| line.to_string()).collect();
            (!missed.is_empty()).then(|| format!("\n  {name}: {}", missed.join(", ")))
        });
        return Err(format!("100% line coverage is required. Not covered:{}", missed.collect::<String>()).into());
    }
    if update_badge {
        publish(root, all.percent(), &summary)?;
    }
    Ok(())
}

/// Lines covered, of those that can run.
#[derive(Clone, Copy)]
struct Total {
    covered: usize,
    total: usize,
}

impl Total {
    fn of<'a>(files: impl IntoIterator<Item = &'a Lines>) -> Total {
        let add = |sum: Total, lines: &Lines| Total {
            covered: sum.covered + lines.values().filter(|count| **count > 0).count(),
            total: sum.total + lines.len(),
        };
        files.into_iter().fold(Total { covered: 0, total: 0 }, add)
    }

    fn percent(self) -> f64 {
        (10000.0 * self.covered as f64 / self.total as f64).round() / 100.0
    }

    fn json(self) -> Value {
        json!({ "covered": self.covered, "total": self.total })
    }
}

impl std::fmt::Display for Total {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} / {} = {:.2}%", self.covered, self.total, self.percent())
    }
}

/// Cargo, with the settings of an instrumented build, kept apart from the usual
/// one.
struct Cargo {
    root: PathBuf,
    settings: Vec<(String, String)>,
}

impl Cargo {
    fn new(root: &Path) -> Result<Cargo> {
        let target = root.join("target/coverage").to_str().ok_or("the repository's path is not text")?.to_string();
        let mut cargo = Cargo { root: root.into(), settings: vec![("CARGO_TARGET_DIR".into(), target)] };
        let shown = cargo.command(&["llvm-cov", "show-env"]).output()?;
        if !shown.status.success() {
            let reason = String::from_utf8_lossy(&shown.stderr);
            return Err(format!("cargo-llvm-cov is needed (cargo install --locked cargo-llvm-cov):\n{reason}").into());
        }
        for line in String::from_utf8(shown.stdout)?.lines() {
            let (name, value) = line.split_once('=').ok_or("cargo-llvm-cov shows no settings")?;
            cargo.settings.push((name.into(), value.trim_matches('\'').into()));
        }
        Ok(cargo)
    }

    /// With only what builds need from this environment: no credentials,
    /// services or data folder.
    fn command(&self, args: &[&str]) -> Command {
        let is_needed = |name: &str| {
            ["PATH", "HOME", "TMPDIR"].contains(&name) || name.starts_with("CARGO_") || name.starts_with("RUSTUP_")
        };
        let mut command = Command::new("cargo");
        command.args(args).current_dir(&self.root).env_clear();
        command.envs(std::env::vars().filter(|(name, _)| is_needed(name))).env("TZ", "UTC").envs(self.settings.clone());
        command
    }

    fn run(&self, what: &str, args: &[&str]) -> Result<()> {
        println!("{what}…");
        match self.command(args).stdout(Stdio::null()).status()?.success() {
            true => Ok(()),
            false => Err(format!("{what} failed; the coverage badge was not updated").into()),
        }
    }

    /// Runs every test with these scripts, and returns how many passed.
    fn test(&self, scripts: &Path) -> Result<u64> {
        println!("Testing…");
        let mut command = self.command(&["test", "--locked"]);
        let tested = command.env("REDDONT_TEST_SCRIPTS", scripts).stderr(Stdio::inherit()).output()?;
        let output = String::from_utf8_lossy(&tested.stdout);
        if !tested.status.success() {
            return Err(format!("{output}\nTests failed; the coverage badge was not updated").into());
        }
        let result =
            Regex::new(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; \d+ measured; (\d+) filtered")?;
        let count = |index: usize| -> u64 {
            result.captures_iter(&output).filter_map(|found| found[index].parse::<u64>().ok()).sum()
        };
        if count(1) == 0 {
            return Err("No completed tests were reported".into());
        }
        if count(2) + count(3) > 0 {
            return Err("Tests were skipped; do not publish partial coverage".into());
        }
        Ok(count(1))
    }
}

/// The source files with this extension, sorted, as paths from the root.
fn source_files(root: &Path, dir: &str, extension: &str) -> Result<BTreeSet<String>> {
    let mut files = BTreeSet::new();
    for entry in fs::read_dir(root.join(dir))? {
        let path = entry?.path();
        let name = path.strip_prefix(root)?.to_str().ok_or("a file's name is not text")?.to_string();
        if path.is_dir() {
            files.extend(source_files(root, &name, extension)?);
        } else if path.extension().is_some_and(|found| found == extension) && name != NOT_MEASURED {
            files.insert(name);
        }
    }
    Ok(files)
}

/// Each line's count by file, from LLVM's report. A file's own unit tests, at
/// its end, aren't application code.
fn rust_lines(root: &Path, lcov: &str) -> Result<BTreeMap<String, Lines>> {
    let mut files = BTreeMap::new();
    for record in lcov.split("end_of_record") {
        let fields = |field: &'static str| record.lines().filter_map(move |line| line.strip_prefix(field));
        let Some(path) = fields("SF:").next().map(Path::new) else { continue };
        let Some(name) = path.strip_prefix(root).ok().and_then(Path::to_str) else { continue };
        if !name.starts_with("src/") || name == NOT_MEASURED {
            continue;
        }
        let source = fs::read_to_string(path)?;
        let source: Vec<&str> = source.lines().collect();
        let tests = source
            .windows(2)
            .position(|lines| lines[0] == "#[cfg(test)]" && ["mod tests {", "pub mod tests {"].contains(&lines[1]));
        let counts = fields("DA:").filter_map(|count| {
            let (line, count) = count.split_once(',')?;
            Some((line.parse::<usize>().ok()?, count.parse::<u64>().ok()?))
        });
        let counts = counts.filter(|(line, _)| tests.is_none_or(|tests| *line <= tests));
        files.insert(name.to_string(), counts.collect());
    }
    Ok(files)
}

fn lcov_record(name: &str, lines: &Lines) -> String {
    let counts: String = lines.iter().map(|(line, count)| format!("DA:{line},{count}\n")).collect();
    let Total { covered, total } = Total::of([lines]);
    format!("SF:{name}\n{counts}LH:{covered}\nLF:{total}\nend_of_record\n")
}

/// Updates the README badge and the published summary.
fn publish(root: &Path, percent: f64, summary: &str) -> Result<()> {
    let color = match percent {
        80.0.. => "brightgreen",
        60.0.. => "yellow",
        _ => "red",
    };
    // Only the number and color, so the badge's style query survives.
    let badge = Regex::new(r"https://img\.shields\.io/badge/coverage-[^?)\s]+")?;
    let updated = format!("https://img.shields.io/badge/coverage-{percent:.2}%25-{color}");
    for name in ["readme.md", "docs/development/coverage.md"] {
        let markdown = fs::read_to_string(root.join(name))?;
        if !badge.is_match(&markdown) {
            return Err(format!("Coverage badge not found in {name}").into());
        }
        fs::write(root.join(name), badge.replace(&markdown, &updated).as_ref())?;
    }
    fs::write(root.join("docs/assets/coverage-summary.json"), summary)?;
    println!("Updated the README badge and published coverage summary.");
    Ok(())
}
