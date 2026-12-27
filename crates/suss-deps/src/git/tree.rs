//! Read raw blobs without working-tree conversions. Verify the complete file
//! set on reuse, including additional files that could change namespace lookup.
use super::{git, git_error, io_error, run};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
};

fn files(root: &Path, dir: &Path, seen: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    for item in fs::read_dir(dir).map_err(io_error)? {
        let item = item.map_err(io_error)?;
        let ty = item.file_type().map_err(io_error)?;
        let path = item.path();
        if ty.is_dir() {
            files(root, &path, seen)?;
        } else if ty.is_file() {
            seen.insert(path.strip_prefix(root).unwrap().to_owned());
        } else {
            return Err("Git cache contains a symlink or special file".into());
        }
    }
    Ok(())
}

pub(super) fn materialize(repo: &Path, sha: &str, dest: &Path) -> Result<String, String> {
    let listing = run(repo, &["ls-tree", "-rz", sha])?;
    if !listing.status.success() {
        return Err("unable to read pinned Git tree".into());
    }
    let mut expected = BTreeSet::new();
    let mut entries = vec![];
    for item in listing.stdout.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        let text = std::str::from_utf8(item).map_err(|_| "non-UTF8 path in Git tree")?;
        let (meta, path) = text.split_once('\t').ok_or("invalid Git tree entry")?;
        let (mode, id) = meta
            .split_once(" blob ")
            .ok_or("unsupported Git submodule")?;
        if !matches!(mode, "100644" | "100755")
            || path.contains(['\\', ':'])
            || path
                .split('/')
                .any(|s| matches!(s, "" | "." | "..") || s.eq_ignore_ascii_case(".git"))
            || !expected.insert(PathBuf::from(path))
        {
            return Err(format!("unsupported Git path or symlink: {path:?}"));
        }
        entries.push((path, id));
    }
    let mut existing = BTreeSet::new();
    let stage = match fs::symlink_metadata(dest) {
        Ok(meta) if meta.is_dir() => {
            files(dest, dest, &mut existing)?;
            if existing != expected {
                return Err("Git cache file set changed".into());
            }
            None
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Some(tempfile::tempdir_in(dest.parent().unwrap()).map_err(io_error)?)
        }
        _ => return Err("invalid Git cache directory".into()),
    };
    let mut child = git()
        .current_dir(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(git_error)?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let result = (|| -> Result<String, String> {
        let mut digest = Sha256::new();
        for (path, id) in entries {
            writeln!(stdin, "{id}").map_err(io_error)?;
            let mut header = String::new();
            stdout.read_line(&mut header).map_err(io_error)?;
            let size = header
                .trim_end()
                .strip_prefix(&format!("{id} blob "))
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or("invalid Git blob")?;
            let mut output = if let Some(stage) = &stage {
                let file = stage.path().join(path);
                fs::create_dir_all(file.parent().unwrap()).map_err(io_error)?;
                fs::File::create_new(file).map_err(io_error)?
            } else {
                fs::File::open(dest.join(path)).map_err(io_error)?
            };
            if stage.is_none() && output.metadata().map_err(io_error)?.len() != size {
                return Err(format!("Git cache changed at {path:?}"));
            }
            digest.update((path.len() as u64).to_be_bytes());
            digest.update(path.as_bytes());
            digest.update(size.to_be_bytes());
            let mut buf = [0; 16384];
            let mut verify = [0; 16384];
            let mut left = size;
            while left > 0 {
                let n = left.min(buf.len() as u64) as usize;
                stdout.read_exact(&mut buf[..n]).map_err(io_error)?;
                if stage.is_some() {
                    output.write_all(&buf[..n]).map_err(io_error)?
                } else {
                    output.read_exact(&mut verify[..n]).map_err(io_error)?;
                    if verify[..n] != buf[..n] {
                        return Err(format!("Git cache changed at {path:?}"));
                    }
                }
                digest.update(&buf[..n]);
                left -= n as u64;
            }
            stdout.read_exact(&mut buf[..1]).map_err(io_error)?;
            if buf[0] != b'\n' {
                return Err("invalid Git blob boundary".into());
            }
        }
        Ok(format!("{:x}", digest.finalize()))
    })();
    drop(stdin);
    drop(stdout);
    let status = child.wait().map_err(io_error)?;
    let digest = result?;
    if !status.success() {
        return Err("Git blob extraction failed".into());
    }
    if let Some(stage) = stage {
        fs::rename(stage.path(), dest).map_err(io_error)?;
    }
    Ok(digest)
}
