//! A build from the source (`packaging/install.sh`) updates itself: in the folder it was built
//! from, it fetches the new state and runs `packaging/install.sh` again, in the background.
//!
//! Only where that cannot go wrong: no changes of the user's own to tracked files, a branch that
//! follows another (`@{u}`), and a fetch that only fast-forwards. Otherwise nothing changes and the
//! window says why, beside the command to run by hand. The installed copy stays as it is until
//! `install.sh` installs, at the very end of its build; until then the build can be stopped.

use std::path::{Path, PathBuf};

use semver::Version;

use super::net::Progress;

/// `MESHGROVE_UPDATE_SOURCE=<folder>`: the source folder for a test run with a feed
/// (`MESHGROVE_UPDATE_FEED`), instead of the one this program was built from.
const SOURCE: &str = "MESHGROVE_UPDATE_SOURCE";
/// The line `install.sh` writes before it installs: from then on the build is not stopped.
#[cfg(target_os = "linux")]
pub const INSTALLING: &str = "==> Installing into";
/// The script that builds and installs.
const SCRIPT: &str = "packaging/install.sh";

/// The folder this program was built from, if it can still update from there: a git checkout
/// with `packaging/install.sh`.
pub fn folder() -> Option<PathBuf> {
    let test = std::env::var_os(super::FEED).and(std::env::var_os(SOURCE)).map(PathBuf::from);
    let dir = match test {
        Some(dir) => dir,
        None => Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.parent()?.to_owned(),
    };
    usable(&dir).then_some(dir)
}

fn usable(dir: &Path) -> bool {
    dir.join(".git").exists() && dir.join(SCRIPT).is_file()
}

/// The command for the user to run by hand, in `dir` when it is known.
pub fn command(dir: Option<&Path>) -> String {
    match dir {
        Some(dir) => format!("cd {} && git pull && {SCRIPT}", quoted(&dir.to_string_lossy())),
        None => format!("git pull && {SCRIPT}"),
    }
}

/// `text` for a POSIX shell: as it is where that is safe, else in single quotes.
fn quoted(text: &str) -> String {
    let plain = !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+:@%,".contains(c));
    if plain { text.to_owned() } else { format!("'{}'", text.replace('\'', r"'\''")) }
}

/// The workspace version in `dir/Cargo.toml` (`[workspace.package] version`).
#[cfg(target_os = "linux")]
fn version(dir: &Path) -> Result<Version, String> {
    let path = dir.join("Cargo.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{}: {e}", path.display()))?;
    let version = doc
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("{} names no workspace version", path.display()))?;
    Version::parse(version).map_err(|e| format!("{}: {e}", path.display()))
}

/// The last lines of `text` that say something, for an error message.
#[cfg(target_os = "linux")]
fn tail(text: &str, lines: usize) -> String {
    let said: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    said[said.len().saturating_sub(lines)..].join("\n")
}

#[cfg(target_os = "linux")]
mod run {
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use semver::Version;

    use super::super::net::{CANCELLED, Progress, Stage};
    use super::{INSTALLING, SCRIPT, tail};

    /// How long the fetch may take at most (a slow network, or a passphrase asked for).
    const FETCH_WAIT: Duration = Duration::from_secs(180);
    const GIT_WAIT: Duration = Duration::from_secs(30);

    /// What `git` answered, or why it did not.
    fn git(dir: &Path, args: &[&str], wait: Duration) -> Result<String, String> {
        let child = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("git: {e}"))?;
        let pid = child.id();
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(child.wait_with_output());
        });
        let output = match rx.recv_timeout(wait) {
            Ok(output) => output.map_err(|e| format!("git: {e}"))?,
            Err(_) => {
                // SAFETY: kill(2) on the child we started; it has not been waited for yet.
                unsafe { libc::kill(pid as i32, libc::SIGTERM) };
                return Err(format!("git {} took longer than {} s", args.join(" "), wait.as_secs()));
            }
        };
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        } else {
            let said = String::from_utf8_lossy(&output.stderr);
            Err(tail(&said, 3))
        }
    }

    /// Fast-forwards the checkout in `dir` to what its branch follows, when it is clean and can.
    pub fn fetch(dir: &Path) -> Result<(), String> {
        let changed = git(dir, &["status", "--porcelain", "--untracked-files=no"], GIT_WAIT)?;
        if !changed.is_empty() {
            return Err(t!("update.source_changed", folder = dir.display()).into());
        }
        if git(dir, &["symbolic-ref", "-q", "--short", "HEAD"], GIT_WAIT).is_err() {
            return Err(t!("update.source_no_branch", folder = dir.display()).into());
        }
        let Ok(upstream) = git(dir, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"], GIT_WAIT) else {
            return Err(t!("update.source_no_upstream", folder = dir.display()).into());
        };
        git(dir, &["fetch", "--quiet"], FETCH_WAIT)
            .map_err(|e| String::from(t!("update.source_fetch", message = e)))?;
        git(dir, &["merge", "--ff-only", "--quiet", "@{u}"], GIT_WAIT)
            .map_err(|e| String::from(t!("update.source_diverged", upstream = upstream, message = e)))?;
        Ok(())
    }

    /// `PATH` with Cargo's folders in front: a program started from the menu often lacks
    /// `~/.cargo/bin`, where rustup puts `cargo`.
    fn path_with_cargo() -> OsString {
        let mut dirs: Vec<PathBuf> = Vec::new();
        match std::env::var_os("CARGO_HOME") {
            Some(home) => dirs.push(PathBuf::from(home).join("bin")),
            None => dirs.extend(dirs::home_dir().map(|h| h.join(".cargo").join("bin"))),
        }
        if let Some(built_with) = option_env!("CARGO").map(Path::new).and_then(Path::parent) {
            dirs.push(built_with.to_owned());
        }
        dirs.retain(|d| d.is_dir());
        dirs.extend(
            std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default(),
        );
        let mut seen = Vec::new();
        dirs.retain(|d| {
            let new = !seen.contains(d);
            seen.push(d.clone());
            new
        });
        std::env::join_paths(dirs).unwrap_or_default()
    }

    /// Runs `packaging/install.sh` in `dir`, its output into `log`, until it is done or stopped.
    pub fn build(dir: &Path, log: &Path, progress: &Progress) -> Result<(), String> {
        let out = File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        progress.enter(Stage::Build);
        *progress.started.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        let mut child = Command::new("bash")
            .arg(SCRIPT)
            .current_dir(dir)
            .env("PATH", path_with_cargo())
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .process_group(0)
            .spawn()
            .map_err(|e| format!("{SCRIPT}: {e}"))?;
        let mut reader = File::open(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let mut seen = String::new();
        loop {
            let status = child.try_wait().map_err(|e| e.to_string())?;
            follow(&mut reader, &mut seen, progress);
            if let Some(status) = status {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("{SCRIPT} stopped ({status}):\n{}\n{}", tail(&seen, 6), log.display()))
                };
            }
            if progress.cancel.load(Ordering::Relaxed) && !progress.installing.load(Ordering::Relaxed) {
                stop(&mut child);
                return Err(CANCELLED.to_owned());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Reads what the build wrote since the last look: its last line becomes the step shown,
    /// and the line before installing ends the time it may be stopped.
    fn follow(reader: &mut File, seen: &mut String, progress: &Progress) {
        let mut new = Vec::new();
        if reader.read_to_end(&mut new).is_err() || new.is_empty() {
            return;
        }
        seen.push_str(&String::from_utf8_lossy(&new));
        if seen.lines().any(|l| l.starts_with(INSTALLING)) {
            progress.installing.store(true, Ordering::Relaxed);
        }
        // Only finished lines: the last one may still be written.
        let done = seen.rfind('\n').map_or("", |end| &seen[..end]);
        if let Some(line) = done.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
            *progress.step.lock().unwrap_or_else(|e| e.into_inner()) = line.chars().take(120).collect();
        }
        // Keep what an error message needs, not a whole build's output.
        if seen.len() > 64 * 1024 {
            let cut = seen.len() - 16 * 1024;
            let cut = (cut..seen.len()).find(|&i| seen.is_char_boundary(i)).unwrap_or(seen.len());
            seen.drain(..cut);
        }
    }

    /// Ends the build and everything it started (cargo, rustc).
    fn stop(child: &mut Child) {
        // SAFETY: kill(2) on the process group the build leads (`process_group(0)`).
        unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM) };
        let _ = child.wait();
    }

    pub fn rebuild(dir: &Path, wanted: &Version, progress: &Progress) -> Result<(), String> {
        fetch(dir)?;
        let have = super::version(dir)?;
        if have < *wanted {
            return Err(t!("update.source_old", have = have.to_string(), wanted = wanted.to_string()).into());
        }
        let log = super::super::install::private_dir()?.join(super::LOG);
        build(dir, &log, progress)
    }
}

/// Fetches the new state into `dir` and builds and installs it with `packaging/install.sh`; the
/// new version must be `wanted` or newer.
pub fn rebuild(dir: &Path, wanted: &Version, progress: &Progress) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    return run::rebuild(dir, wanted, progress);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (dir, wanted, progress);
        Err(format!("{SCRIPT} is for Linux"))
    }
}

/// The build's log, beside a package waiting for the package manager.
const LOG: &str = "build.log";

/// Where the build writes what it does (shown while it runs).
pub fn log_file() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("meshgrove").join("update").join(LOG))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    fn sh(dir: &Path, script: &str) {
        let status = Command::new("sh").arg("-c").arg(script).current_dir(dir).status().unwrap();
        assert!(status.success(), "{script}");
    }

    fn head(dir: &Path) -> String {
        let out = Command::new("git").arg("-C").arg(dir).args(["rev-parse", "HEAD"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    const IDENTITY: &str = "-c user.name=test -c user.email=test@example.invalid";

    /// An "origin" with two commits (0.1.0, then 0.2.0) and a clone of it at the first, with an
    /// `install.sh` that says `say` and ends with `code`.
    fn repos(root: &Path, say: &str, code: i32) -> (PathBuf, PathBuf) {
        let work = root.join("work");
        let origin = root.join("origin.git");
        let clone = root.join("clone");
        std::fs::create_dir_all(work.join("packaging")).unwrap();
        let script = format!("#!/bin/sh\n{say}\nexit {code}\n");
        std::fs::write(work.join(SCRIPT), script).unwrap();
        std::fs::write(work.join("Cargo.toml"), "[workspace.package]\nversion = \"0.1.0\"\n").unwrap();
        sh(&work, &format!("git init -q -b main && git add -A && git {IDENTITY} commit -q -m one"));
        sh(root, "git clone -q --bare work origin.git && git clone -q origin.git clone");
        std::fs::write(work.join("Cargo.toml"), "[workspace.package]\nversion = \"0.2.0\"\n").unwrap();
        sh(&work, &format!("git {IDENTITY} commit -q -am two && git push -q {} main", origin.display()));
        (origin, clone)
    }

    #[test]
    fn a_clean_checkout_is_fast_forwarded_and_built() {
        let root = tempfile::tempdir().unwrap();
        let (_, clone) = repos(root.path(), "echo '   Compiling meshgrove v0.2.0'; echo '==> Installing into /x'", 0);
        // Files git does not track do not stand in the way.
        std::fs::write(clone.join("notes.txt"), "mine").unwrap();
        let before = head(&clone);
        run::fetch(&clone).unwrap();
        assert_ne!(head(&clone), before);
        assert_eq!(version(&clone).unwrap(), Version::new(0, 2, 0));
        let progress = Progress::default();
        let log = root.path().join("build.log");
        run::build(&clone, &log, &progress).unwrap();
        assert!(progress.installing.load(Ordering::Relaxed));
        assert_eq!(*progress.step.lock().unwrap(), "==> Installing into /x");
        assert!(std::fs::read_to_string(&log).unwrap().contains("Compiling meshgrove"));
    }

    #[test]
    fn changes_of_ones_own_stop_it() {
        let root = tempfile::tempdir().unwrap();
        let (_, clone) = repos(root.path(), "true", 0);
        std::fs::write(clone.join("Cargo.toml"), "[workspace.package]\nversion = \"0.1.0\" # mine\n").unwrap();
        let before = head(&clone);
        assert!(run::fetch(&clone).is_err());
        assert_eq!(head(&clone), before);
    }

    #[test]
    fn no_branch_or_no_upstream_stops_it() {
        let root = tempfile::tempdir().unwrap();
        let (_, clone) = repos(root.path(), "true", 0);
        sh(&clone, "git checkout -q --detach");
        assert!(run::fetch(&clone).is_err());
        sh(&clone, "git checkout -q -b own");
        assert!(run::fetch(&clone).is_err());
    }

    #[test]
    fn commits_of_ones_own_are_not_merged() {
        let root = tempfile::tempdir().unwrap();
        let (_, clone) = repos(root.path(), "true", 0);
        std::fs::write(clone.join("mine.txt"), "x").unwrap();
        sh(&clone, &format!("git add mine.txt && git {IDENTITY} commit -q -m mine"));
        let before = head(&clone);
        assert!(run::fetch(&clone).is_err());
        assert_eq!(head(&clone), before);
    }

    #[test]
    fn a_branch_without_the_new_version_is_not_built() {
        let root = tempfile::tempdir().unwrap();
        let (_, clone) = repos(root.path(), "touch built", 0);
        let wanted = Version::new(0, 3, 0);
        assert!(rebuild(&clone, &wanted, &Progress::default()).is_err());
        assert!(!clone.join("built").exists());
    }

    #[test]
    fn a_failed_build_says_its_last_lines() {
        let root = tempfile::tempdir().unwrap();
        let (_, clone) = repos(root.path(), "echo 'error[E0425]: cannot find value'", 101);
        let log = root.path().join("build.log");
        let e = run::build(&clone, &log, &Progress::default()).unwrap_err();
        assert!(e.contains("cannot find value") && e.contains("build.log"), "{e}");
    }

    #[test]
    fn a_build_stops_until_it_installs() {
        let root = tempfile::tempdir().unwrap();
        let (_, clone) = repos(root.path(), "echo '   Compiling x'; sleep 30; touch built", 0);
        let progress = std::sync::Arc::new(Progress::default());
        let shared = progress.clone();
        let log = root.path().join("build.log");
        let (dir, log2) = (clone.clone(), log.clone());
        let started = Instant::now();
        let build = std::thread::spawn(move || run::build(&dir, &log2, &shared));
        std::thread::sleep(Duration::from_millis(500));
        progress.cancel.store(true, Ordering::Relaxed);
        assert_eq!(build.join().unwrap(), Err(crate::update::net::CANCELLED.to_owned()));
        assert!(started.elapsed() < Duration::from_secs(10), "the whole group ends, sleep included");
        assert!(!clone.join("built").exists());

        // Once it installs, stopping is too late: it runs to the end.
        let (_, clone) = repos(&root.path().join("b"), "echo '==> Installing into /x'; sleep 1; touch built", 0);
        let progress = std::sync::Arc::new(Progress::default());
        let shared = progress.clone();
        let dir = clone.clone();
        let build = std::thread::spawn(move || run::build(&dir, &log, &shared));
        std::thread::sleep(Duration::from_millis(500));
        progress.cancel.store(true, Ordering::Relaxed);
        assert_eq!(build.join().unwrap(), Ok(()));
        assert!(clone.join("built").exists());
    }

    #[test]
    fn the_command_goes_to_the_folder_first() {
        assert_eq!(command(None), "git pull && packaging/install.sh");
        assert_eq!(
            command(Some(Path::new("/home/u/src/MeshGrove"))),
            "cd /home/u/src/MeshGrove && git pull && packaging/install.sh"
        );
        assert_eq!(
            command(Some(Path::new("/home/u/my src/it's"))),
            r"cd '/home/u/my src/it'\''s' && git pull && packaging/install.sh"
        );
    }

    #[test]
    fn the_last_lines_that_say_something() {
        assert_eq!(tail("a\n\nb\n  \nc\n", 2), "b\nc");
        assert_eq!(tail("", 3), "");
    }
}
