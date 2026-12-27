//! Snapshots of a project, kept outside it, so an agent's work can be undone.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Undo { git: PathBuf, project: PathBuf }

impl Undo {
    pub fn new(store: &Path, project: &Path) -> Self {
        let slug = project.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Undo { git: store.join(format!("{slug}.git")), project: project.into() }
    }

    fn run(&self, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
        // Git can be tricked into running programs by files in a project, so it stays behind the wall too.
        let env = [("GIT_LITERAL_PATHSPECS", "1"), ("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")];
        let mut c = if cfg!(target_os = "linux") {
            std::fs::create_dir_all(&self.git).map_err(|e| e.to_string())?;
            let mut c = crate::wall::command(&self.project, Some(&self.git), false, &env);
            c.arg("git");
            c
        } else {
            let mut c = Command::new("git");
            c.envs(env).current_dir(&self.project);
            c
        };
        let mut child = c.arg("--git-dir").arg(&self.git).arg("--work-tree").arg(&self.project)
            .args(["-c", "user.name=agentos", "-c", "user.email=agentos@localhost", "-c", "commit.gpgsign=false",
                "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "core.autocrlf=false", "-c", "gc.auto=0"])
            .args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|_| crate::wall::MISSING.to_string())?;
        let mut stdin = child.stdin.take().unwrap();
        if let Some(data) = input { stdin.write_all(data).map_err(|e| e.to_string())?; }
        drop(stdin);
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(out.stdout) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    }

    pub fn snapshot(&self, label: &str) -> Result<String, String> {
        if !self.git.join("HEAD").exists() { self.run(&["init", "-q"], None)?; }
        self.run(&["add", "-A"], None)?;
        self.run(&["commit", "-q", "--allow-empty", "-m", label], None)?;
        Ok(String::from_utf8_lossy(&self.run(&["rev-parse", "HEAD"], None)?).trim().to_string())
    }

    /// (file, lines added, lines removed)
    pub fn files(&self, a: &str, b: &str) -> Result<Vec<(String, u32, u32)>, String> {
        let out = self.run(&["diff", "--numstat", "--no-renames", "-z", a, b], None)?;
        Ok(String::from_utf8_lossy(&out).split('\0').filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            Some((p.next()?.parse().unwrap_or(0), p.next()?.parse().unwrap_or(0), p.next()?.to_string()))
        }).map(|(a, r, f)| (f, a, r)).collect())
    }

    pub fn diff(&self, a: &str, b: &str) -> Result<String, String> {
        let out = self.run(&["diff", "--no-renames", "--no-ext-diff", a, b], None)?;
        Ok(String::from_utf8_lossy(&out).chars().take(20_000).collect())
    }

    /// Moves only the files that differ between the two snapshots, and
    /// refuses if any of them was changed by someone else in between.
    pub fn swap(&self, from: &str, to: &str) -> Result<usize, String> {
        let list = self.run(&["diff", "--name-only", "--no-renames", "-z", from, to], None)?;
        let paths: Vec<&str> = std::str::from_utf8(&list).map_err(|_| "A file name can't be read.")?
            .split('\0').filter(|p| !p.is_empty()).collect();
        if paths.is_empty() { return Ok(0); }
        self.run(&["add", "-A"], None)?;
        let mut check = vec!["diff", "--cached", "--quiet", from, "--"];
        check.extend(&paths);
        if self.run(&check, None).is_err() {
            return Err("Some of these files were changed since then, so I left everything alone.".into());
        }
        self.run(&["restore", "--source", to, "--staged", "--worktree", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&list))?;
        Ok(paths.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn undo_and_redo() {
        let base = std::env::temp_dir().join(format!("agentos-undo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let p = base.join("proj");
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("keep.txt"), "old\n").unwrap();
        fs::write(p.join("gone.txt"), "bye\n").unwrap();
        let u = Undo::new(&base, &p);
        let a = u.snapshot("before").unwrap();
        fs::write(p.join("keep.txt"), "new\n").unwrap();
        fs::remove_file(p.join("gone.txt")).unwrap();
        fs::create_dir(p.join("d")).unwrap();
        fs::write(p.join("d/a [1]*.txt"), "x\n").unwrap();
        let b = u.snapshot("after").unwrap();
        assert_eq!(u.files(&a, &b).unwrap().len(), 3);

        fs::write(p.join("mine.txt"), "my own file\n").unwrap();
        assert_eq!(u.swap(&b, &a).unwrap(), 3);
        assert_eq!(fs::read_to_string(p.join("keep.txt")).unwrap(), "old\n");
        assert!(p.join("gone.txt").exists() && !p.join("d/a [1]*.txt").exists());
        assert!(p.join("mine.txt").exists(), "undo must not touch other files");

        assert_eq!(u.swap(&a, &b).unwrap(), 3);
        assert!(p.join("d/a [1]*.txt").exists() && !p.join("gone.txt").exists());

        fs::write(p.join("keep.txt"), "edited by hand\n").unwrap();
        assert!(u.swap(&b, &a).is_err());
        assert_eq!(fs::read_to_string(p.join("keep.txt")).unwrap(), "edited by hand\n");
        assert!(!p.join("gone.txt").exists(), "a refused undo changes nothing");
        fs::remove_dir_all(base).unwrap();
    }
}
