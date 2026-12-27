// Read-only facts about the running system, for the knowledge base's system rules.
// Nothing here changes the system: it reads files under /etc, /proc and /var/lib/apt,
// and runs only "apt-cache policy" and "locale -a", each with a time limit.

use knowledge::{Facts, FileState, PackageState};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

const TIME_LIMIT: Duration = Duration::from_secs(3);
const PACKAGE_MANAGERS: [&str; 6] = ["apt", "apt-get", "dpkg", "aptitude", "unattended-upgr", "synaptic"];

fn run(program: &str, arguments: &[&str]) -> Option<String> {
    let mut child = Command::new(program)
        .args(arguments)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > TIME_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return None,
        }
    }
    let output = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

fn safe_name(name: &str) -> bool {
    !name.is_empty() && name.len() < 100 && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._+-:".contains(c))
}

fn status_numbers(key: &str) -> Vec<u32> {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            return rest.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        }
    }
    Vec::new()
}

fn normal_locale(name: &str) -> String {
    name.to_lowercase().replace("utf-8", "utf8")
}

pub struct LiveSystem {
    user: Option<u32>,
    groups: Vec<u32>,
}

impl LiveSystem {
    pub fn new() -> LiveSystem {
        let user = status_numbers("Uid:").first().copied();
        let mut groups = status_numbers("Groups:");
        groups.extend(status_numbers("Gid:").first());
        LiveSystem { user, groups }
    }

    fn source_files(&self) -> Vec<String> {
        let mut files = vec!["/etc/apt/sources.list".to_string()];
        if let Ok(entries) = std::fs::read_dir("/etc/apt/sources.list.d") {
            for entry in entries.flatten() {
                files.push(entry.path().to_string_lossy().to_string());
            }
        }
        files
    }

    fn config_files(&self) -> Vec<String> {
        let mut files = vec!["/etc/apt/apt.conf".to_string()];
        if let Ok(entries) = std::fs::read_dir("/etc/apt/apt.conf.d") {
            for entry in entries.flatten() {
                files.push(entry.path().to_string_lossy().to_string());
            }
        }
        files
    }

    #[cfg(unix)]
    fn access(&self, path: &str) -> FileState {
        use std::os::unix::fs::MetadataExt;
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(_) => return FileState { exists: false, readable: false, writable: false, is_dir: false },
        };
        let mode = metadata.mode();
        let is_dir = metadata.is_dir();
        if self.user == Some(0) {
            return FileState { exists: true, readable: true, writable: true, is_dir };
        }
        let shift = if Some(metadata.uid()) == self.user {
            6
        } else if self.groups.contains(&metadata.gid()) {
            3
        } else {
            0
        };
        let bits = (mode >> shift) & 7;
        let readable = bits & 4 != 0 && (!is_dir || bits & 1 != 0);
        FileState { exists: true, readable, writable: bits & 2 != 0, is_dir }
    }

    #[cfg(not(unix))]
    fn access(&self, path: &str) -> FileState {
        let exists = Path::new(path).exists();
        FileState { exists, readable: exists, writable: exists, is_dir: Path::new(path).is_dir() }
    }
}

impl Default for LiveSystem {
    fn default() -> Self {
        LiveSystem::new()
    }
}

impl Facts for LiveSystem {
    fn package(&self, name: &str) -> Option<PackageState> {
        if !safe_name(name) {
            return None;
        }
        let text = run("apt-cache", &["policy", "--", name])?;
        let mut installed = None;
        let mut candidate = None;
        let mut inside = false;
        for raw in text.lines() {
            if !raw.starts_with(' ') {
                let header = raw.trim().trim_end_matches(':');
                inside = header == name || header == format!("{}:amd64", name);
                continue;
            }
            if !inside {
                continue;
            }
            let line = raw.trim();
            if let Some(value) = line.strip_prefix("Installed:") {
                installed = Some(value.trim() != "(none)");
            } else if let Some(value) = line.strip_prefix("Candidate:") {
                candidate = Some(value.trim() != "(none)");
            }
        }
        Some(PackageState { installed: installed?, candidate: candidate.unwrap_or(false) })
    }

    fn lists_age_days(&self) -> Option<u64> {
        let mut newest: Option<SystemTime> = None;
        for entry in std::fs::read_dir("/var/lib/apt/lists").ok()?.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.contains("Packages") && !name.ends_with("Release") {
                continue;
            }
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                if newest.map(|n| modified > n).unwrap_or(true) {
                    newest = Some(modified);
                }
            }
        }
        let age = SystemTime::now().duration_since(newest?).unwrap_or_default();
        Some(age.as_secs() / 86400)
    }

    fn components(&self) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for file in self.source_files() {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if file.ends_with(".sources") {
                let mut official = false;
                for block in text.split("\n\n") {
                    for line in block.lines() {
                        if line.starts_with("URIs:") && line.contains("ubuntu") && !line.contains("ppa.launchpad") {
                            official = true;
                        }
                    }
                    for line in block.lines() {
                        if let Some(list) = line.strip_prefix("Components:") {
                            if official {
                                found.extend(list.split_whitespace().map(|c| c.to_string()));
                            }
                        }
                    }
                    official = false;
                }
                continue;
            }
            for line in text.lines() {
                let line = line.trim();
                if !line.starts_with("deb ") || line.contains("ppa.launchpad") || !line.contains("ubuntu") {
                    continue;
                }
                let mut words: Vec<&str> = line.split_whitespace().collect();
                if words.len() > 1 && words[1].starts_with('[') {
                    while words.len() > 1 && !words[1].ends_with(']') {
                        words.remove(1);
                    }
                    words.remove(1);
                }
                if words.len() > 3 {
                    found.extend(words[3..].iter().map(|c| c.to_string()));
                }
            }
        }
        found.sort();
        found.dedup();
        found
    }

    fn command_location(&self, name: &str) -> Option<String> {
        if !safe_name(name) {
            return None;
        }
        let mut folders: Vec<String> = ["/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin", "/sbin", "/bin", "/snap/bin", "/usr/games"].iter().map(|f| f.to_string()).collect();
        if let Ok(home) = std::env::var("HOME") {
            folders.push(format!("{}/.local/bin", home));
            folders.push(format!("{}/bin", home));
        }
        if let Ok(entries) = std::fs::read_dir("/opt") {
            for entry in entries.flatten() {
                folders.push(format!("{}/bin", entry.path().to_string_lossy()));
            }
        }
        for folder in folders {
            let path = format!("{}/{}", folder, name);
            if Path::new(&path).is_file() {
                return Some(path);
            }
        }
        None
    }

    fn path_contains(&self, folder: &str) -> bool {
        let path = std::env::var("PATH").unwrap_or_default();
        path.split(':').any(|part| part.trim_end_matches('/') == folder.trim_end_matches('/'))
    }

    fn package_managers_running(&self) -> Vec<String> {
        let mut running = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let pid = entry.file_name().to_string_lossy().to_string();
                if !pid.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let name = std::fs::read_to_string(format!("/proc/{}/comm", pid)).unwrap_or_default().trim().to_string();
                if PACKAGE_MANAGERS.contains(&name.as_str()) {
                    running.push(format!("{} (process {})", name, pid));
                }
            }
        }
        running
    }

    fn locale_installed(&self, locale: &str) -> Option<bool> {
        let text = run("locale", &["-a"])?;
        let wanted = normal_locale(locale);
        Some(text.lines().any(|line| normal_locale(line.trim()) == wanted))
    }

    fn file(&self, path: &str) -> FileState {
        self.access(path)
    }

    fn apt_proxy(&self) -> Option<(String, String)> {
        for file in self.config_files() {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with("//") || line.starts_with('#') || !line.to_lowercase().contains("proxy") {
                    continue;
                }
                if let Some(start) = line.find('"') {
                    let rest = &line[start + 1..];
                    if let Some(end) = rest.find('"') {
                        let value = rest[..end].trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_string();
                        if !value.is_empty() && value != "DIRECT" && value != "false" {
                            return Some((file, value));
                        }
                    }
                }
            }
        }
        None
    }

    fn cdrom_source(&self) -> Option<String> {
        for file in self.source_files() {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if text.lines().any(|line| line.trim_start().starts_with("deb cdrom:")) {
                return Some(file);
            }
        }
        None
    }

    fn is_root(&self) -> bool {
        self.user == Some(0)
    }

    fn official_sources_file(&self) -> Option<String> {
        for file in self.source_files() {
            if !file.ends_with(".sources") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if text.lines().any(|line| line.starts_with("URIs:") && line.contains("ubuntu.com")) {
                return Some(file);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_names() {
        assert!(safe_name("htop"));
        assert!(safe_name("libstdc++6"));
        assert!(!safe_name("--option"));
        assert!(!safe_name("a; rm -rf /"));
    }

    #[test]
    fn reads_this_system() {
        let system = LiveSystem::new();
        assert!(system.path_contains("/usr/bin") || std::env::var("PATH").is_err());
        assert!(system.command_location("sh").is_some());
    }
}
