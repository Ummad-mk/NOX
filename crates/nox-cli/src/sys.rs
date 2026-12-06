//! External-process and endpoint probes for the CLI.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// `git --version` without the `git version ` prefix, if git is on PATH.
pub fn git_version() -> Option<String> {
    let output = Command::new("git").arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Some(text.trim_start_matches("git version ").to_string())
}

pub fn is_git_repo(project: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(project)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true")
        .unwrap_or(false)
}

pub fn git_init(project: &Path) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(project)
        .arg("init")
        .output()
        .map_err(|e| format!("git init failed to start: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git init failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Locate a program on PATH (honours PATHEXT on Windows) or an explicit path.
pub fn find_program(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let explicit = name.contains('/') || name.contains('\\');
    if explicit {
        let path = PathBuf::from(name);
        return path.is_file().then_some(path);
    }
    let path_var = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_string())
            .split(';')
            .map(|s| s.to_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        for ext in &exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Parse `http(s)://host:port/path` into `(host, port)`.
pub fn endpoint_addr(endpoint: &str) -> Option<(String, u16)> {
    let (scheme, rest) = endpoint.split_once("://")?;
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let authority = rest.split('/').next()?;
    let host_port = authority.rsplit('@').next()?;
    match host_port.rsplit_once(':') {
        Some((host, port)) => Some((
            host.trim_matches(['[', ']']).to_string(),
            port.parse().ok()?,
        )),
        None => Some((host_port.trim_matches(['[', ']']).to_string(), default_port)),
    }
}

pub fn tcp_reachable(host: &str, port: u16, timeout: Duration) -> bool {
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    for addr in addrs.take(4) {
        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::endpoint_addr;

    #[test]
    fn parses_endpoints() {
        assert_eq!(
            endpoint_addr("http://localhost:8080/v1"),
            Some(("localhost".to_string(), 8080))
        );
        assert_eq!(
            endpoint_addr("https://api.example.com/v1"),
            Some(("api.example.com".to_string(), 443))
        );
        assert_eq!(
            endpoint_addr("http://127.0.0.1"),
            Some(("127.0.0.1".to_string(), 80))
        );
        assert_eq!(
            endpoint_addr("http://[::1]:1234/v1"),
            Some(("::1".to_string(), 1234))
        );
        assert_eq!(endpoint_addr("localhost:8080"), None);
    }
}
