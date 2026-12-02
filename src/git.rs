use anyhow::{anyhow, Context, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

/// A handle to a git repository directory.
pub struct GitRepo {
    path: PathBuf,
}

/// A single tree-level change in a commit diff.
pub struct TreeChange {
    pub path: String,
    pub kind: TreeChangeKind,
    pub old_mode: String,
    pub new_mode: String,
    pub old_oid: String,
    pub new_oid: String,
}

#[derive(Debug, Clone, Copy)]
pub enum TreeChangeKind {
    Addition,
    Deletion,
    Modification,
    Rename,
}

/// Metadata for a commit returned by list_commits.
pub struct CommitInfo {
    pub oid: String,
    pub parent_oid: Option<String>,
    /// True when the commit has more than one parent.
    pub is_merge: bool,
    pub subject: String,
}

impl GitRepo {
    /// Open a git repository at the given path.
    pub fn open(path: &str) -> Result<Self> {
        let path = PathBuf::from(path);
        let output = Command::new("git")
            .args(["-C", &path.to_string_lossy(), "rev-parse", "--git-dir"])
            .output()
            .context("Failed to execute git")?;
        if !output.status.success() {
            return Err(anyhow!("Not a git repository: {}", path.display()));
        }
        Ok(Self { path })
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.path)
            .args(args)
            .output()
            .with_context(|| format!("Failed to execute: git {}", args.join(" ")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(anyhow!("git {} failed: {}", args.join(" "), stderr));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string())
    }

    /// Resolve a refspec to a hex OID string.
    pub fn resolve_ref(&self, refspec: &str) -> Result<String> {
        self.run(&["rev-parse", refspec])
            .with_context(|| format!("Could not resolve ref '{}'", refspec))
    }

    /// Get the current branch name (e.g. "master"). Errors on detached HEAD.
    pub fn head_branch(&self) -> Result<String> {
        self.run(&["symbolic-ref", "--short", "HEAD"])
            .map_err(|_| anyhow!("HEAD is detached or not on a branch"))
    }

    /// Get HEAD OID.
    pub fn head_oid(&self) -> Result<String> {
        self.run(&["rev-parse", "HEAD"])
    }

    /// List commits from `from` (exclusive) to `to` (inclusive), first-parent only.
    /// Returns commit info in reverse chronological order (newest first).
    /// Each entry includes the OID, first parent OID (None for root commits), whether it
    /// is a merge, and subject.
    pub fn list_commits(&self, from: &str, to: &str) -> Result<Vec<CommitInfo>> {
        let range = format!("{}..{}", from, to);
        let output = self.run(&[
            "rev-list", "--first-parent", "--parents", "--format=%s", &range,
        ])?;
        if output.is_empty() {
            return Ok(vec![]);
        }
        parse_rev_list_output(&output)
    }

    /// Get the tree diff for a commit against its parent.
    /// When parent_oid is Some, diffs against that parent explicitly.
    /// When None, treats the commit as a root commit (all files are additions).
    pub fn diff_tree(&self, commit_oid: &str, parent_oid: Option<&str>) -> Result<Vec<TreeChange>> {
        let output = match parent_oid {
            Some(parent) => self.run(&[
                "diff-tree",
                "-r",
                "-M",
                "--no-commit-id",
                parent,
                commit_oid,
            ])?,
            None => self.run(&["diff-tree", "-r", "--root", "--no-commit-id", commit_oid])?,
        };

        if output.is_empty() {
            return Ok(vec![]);
        }
        parse_diff_tree_output(&output)
    }

    /// Create a BlobReader backed by this repository.
    pub fn blob_reader(&self) -> Result<BlobReader> {
        BlobReader::new(&self.path)
    }
}

/// A long-lived `git cat-file --batch` process for efficient blob reads.
/// Reuses a single child process for all blob read operations instead of
/// spawning a new process per blob.
pub struct BlobReader {
    // Field order matters: stdin is dropped first, closing the pipe and
    // signaling EOF to the child process before it is dropped.
    stdin: ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
    _child: Child,
}

impl BlobReader {
    /// Spawn a `git cat-file --batch` process for the given repository.
    pub fn new(repo_path: &Path) -> Result<Self> {
        let mut child = Command::new("git")
            .arg("-C")
            .arg(repo_path)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to spawn git cat-file --batch")?;

        let stdin = child.stdin.take().expect("stdin was piped");
        let stdout = BufReader::new(child.stdout.take().expect("stdout was piped"));

        Ok(Self {
            stdin,
            stdout,
            _child: child,
        })
    }

    /// Read a blob's raw content by OID.
    ///
    /// After any error return, the reader is in an unknown protocol state
    /// and must not be reused.
    pub fn read(&mut self, oid: &str) -> Result<Vec<u8>> {
        writeln!(self.stdin, "{}", oid).context("Failed to write to cat-file stdin")?;
        self.stdin.flush()?;

        // Read header: "<oid> <type> <size>" or "<oid> missing"
        let mut header = String::new();
        self.stdout
            .read_line(&mut header)
            .context("Failed to read cat-file header")?;
        let header = header.trim_end();

        if header.ends_with("missing") {
            return Err(anyhow!("Object not found: {}", oid));
        }

        let size: usize = header
            .rsplit(' ')
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| anyhow!("Invalid cat-file header: {}", header))?;

        // Read exactly `size` bytes of content
        let mut content = vec![0u8; size];
        self.stdout.read_exact(&mut content)?;

        // Consume the trailing newline
        let mut lf = [0u8; 1];
        self.stdout.read_exact(&mut lf)?;

        Ok(content)
    }
}

fn is_null_oid(oid: &str) -> bool {
    oid.chars().all(|c| c == '0')
}

/// Check if a git file mode represents a blob (regular file, executable, symlink).
pub fn is_blob_mode(mode: &str) -> bool {
    matches!(mode, "100644" | "100755" | "120000")
}

/// Parse output of `git rev-list --parents --format=%s`.
/// Format is pairs of lines:
///   commit <oid> [<parent-oid> ...]
///   <subject>
fn parse_rev_list_output(output: &str) -> Result<Vec<CommitInfo>> {
    let mut commits = Vec::new();
    let mut lines = output.lines();

    while let Some(header) = lines.next() {
        let header = header
            .strip_prefix("commit ")
            .ok_or_else(|| anyhow!("Expected 'commit' header, got: {}", header))?;
        let mut parts = header.split_whitespace();
        let oid = parts
            .next()
            .ok_or_else(|| anyhow!("Missing OID in rev-list output"))?
            .to_string();
        // Diffs are taken against the first parent; any further parent
        // marks the commit as a merge.
        let parent_oid = parts.next().map(String::from);
        let is_merge = parts.next().is_some();

        // Empty subjects produce a blank line that trim_end() may strip if
        // this is the last commit, so treat a missing line as empty.
        let subject = lines.next().unwrap_or("").to_string();

        commits.push(CommitInfo {
            oid,
            parent_oid,
            is_merge,
            subject,
        });
    }

    Ok(commits)
}

fn parse_diff_tree_output(output: &str) -> Result<Vec<TreeChange>> {
    let mut changes = Vec::new();
    for line in output.lines() {
        if let Some(change) = parse_diff_tree_line(line)? {
            changes.push(change);
        }
    }
    Ok(changes)
}

fn parse_diff_tree_line(line: &str) -> Result<Option<TreeChange>> {
    // Format: :<old-mode> <new-mode> <old-oid> <new-oid> <status>\t<path>[\t<new-path>]
    if !line.starts_with(':') {
        return Ok(None);
    }

    // Split on tab to separate metadata from path(s)
    let tab_parts: Vec<&str> = line[1..].split('\t').collect();
    if tab_parts.len() < 2 {
        return Err(anyhow!("Invalid diff-tree line: {}", line));
    }

    // Parse space-separated metadata
    let meta_parts: Vec<&str> = tab_parts[0].split_whitespace().collect();
    if meta_parts.len() < 5 {
        return Err(anyhow!("Invalid diff-tree metadata: {}", line));
    }

    let old_mode = meta_parts[0].to_string();
    let new_mode = meta_parts[1].to_string();
    let old_oid = meta_parts[2].to_string();
    let new_oid = meta_parts[3].to_string();
    let status = meta_parts[4];

    let (kind, path) = if status.starts_with('A') {
        (TreeChangeKind::Addition, tab_parts[1].to_string())
    } else if status.starts_with('D') {
        (TreeChangeKind::Deletion, tab_parts[1].to_string())
    } else if status.starts_with('M') || status.starts_with('T') {
        (TreeChangeKind::Modification, tab_parts[1].to_string())
    } else if status.starts_with('R') {
        // Rename: tab_parts[1] = old path, tab_parts[2] = new path
        let new_path = if tab_parts.len() > 2 {
            tab_parts[2]
        } else {
            tab_parts[1]
        };
        (TreeChangeKind::Rename, new_path.to_string())
    } else {
        return Ok(None);
    };

    Ok(Some(TreeChange {
        path,
        kind,
        old_mode,
        new_mode,
        old_oid,
        new_oid,
    }))
}

/// Check if an OID is the null OID (all zeros).
pub fn oid_is_null(oid: &str) -> bool {
    is_null_oid(oid)
}
