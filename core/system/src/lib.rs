use knowledge::{Facts, FileState, PackageState};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

const TIME_LIMIT: Duration = Duration::from_secs(3);
const SIMULATION_LIMIT: Duration = Duration::from_secs(15);
const TOOL_FOLDERS: [&str; 14] = [
    ".local/bin",
    "bin",
    ".cargo/bin",
    "go/bin",
    ".pyenv/bin",
    ".pyenv/shims",
    ".rbenv/bin",
    ".rbenv/shims",
    ".rvm/bin",
    "miniconda3/bin",
    "anaconda3/bin",
    ".deno/bin",
    ".bun/bin",
    ".dotnet",
];
const LIBRARY_FOLDERS: [&str; 7] = ["/usr/local/lib", "/usr/local/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib", "/lib/x86_64-linux-gnu", "/usr/lib64", "/usr/local/lib/x86_64-linux-gnu"];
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

fn run_with_status(program: &str, arguments: &[&str]) -> Option<bool> {
    let mut child = Command::new(program).args(arguments).env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) if started.elapsed() > SIMULATION_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return None,
        }
    }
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

fn name_of(id: u32, table: &str) -> Option<String> {
    let text = std::fs::read_to_string(table).ok()?;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() > 2 && fields[2].parse::<u32>().ok() == Some(id) {
            return Some(fields[0].to_string());
        }
    }
    None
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
            Err(_) => return FileState { exists: false, readable: false, writable: false, is_dir: false, mine: false },
        };
        let mode = metadata.mode();
        let is_dir = metadata.is_dir();
        let mine = Some(metadata.uid()) == self.user;
        if self.user == Some(0) {
            return FileState { exists: true, readable: true, writable: true, is_dir, mine };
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
        FileState { exists: true, readable, writable: bits & 2 != 0, is_dir, mine }
    }

    #[cfg(not(unix))]
    fn access(&self, path: &str) -> FileState {
        let exists = Path::new(path).exists();
        FileState { exists, readable: exists, writable: exists, is_dir: Path::new(path).is_dir(), mine: exists }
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
            for folder in TOOL_FOLDERS {
                folders.push(format!("{}/{}", home, folder));
            }
            for parent in [".nvm/versions/node", ".sdkman/candidates"] {
                if let Ok(entries) = std::fs::read_dir(format!("{}/{}", home, parent)) {
                    for entry in entries.flatten() {
                        folders.push(format!("{}/bin", entry.path().to_string_lossy()));
                        folders.push(format!("{}/current/bin", entry.path().to_string_lossy()));
                    }
                }
            }
        }
        for folder in ["/usr/local/cuda/bin", "/usr/local/go/bin"] {
            folders.push(folder.to_string());
        }
        if let Ok(entries) = std::fs::read_dir("/opt") {
            for entry in entries.flatten() {
                folders.push(format!("{}/bin", entry.path().to_string_lossy()));
                folders.push(entry.path().to_string_lossy().to_string());
            }
        }
        if let Ok(path) = std::env::var("PATH") {
            for part in path.split(':') {
                if !part.is_empty() && part.starts_with('/') && !folders.iter().any(|f| f == part) {
                    folders.push(part.to_string());
                }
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

    fn find_file(&self, name: &str) -> Option<String> {
        if name.is_empty() || name.contains('/') || name.starts_with('.') {
            return None;
        }
        let home = std::env::var("HOME").ok()?;
        for folder in ["", "/Downloads", "/Desktop", "/Documents", "/Public", "/Music", "/Pictures", "/Videos"] {
            let path = format!("{}{}/{}", home, folder, name);
            if Path::new(&path).exists() {
                return Some(path);
            }
        }
        let path = format!("/tmp/{}", name);
        if Path::new(&path).exists() {
            return Some(path);
        }
        None
    }

    fn simulate_install(&self, package: &str) -> Option<bool> {
        if !safe_name(package) {
            return None;
        }
        let text = run_with_status("apt-get", &["-s", "-q", "install", "--", package])?;
        Some(text)
    }

    fn owner_of(&self, path: &str) -> Option<String> {
        if !path.starts_with('/') || path.contains("..") || !path.chars().all(|c| c.is_ascii_alphanumeric() || "/._+-".contains(c)) {
            return None;
        }
        let text = run("dpkg", &["-S", path])?;
        for line in text.lines() {
            if let Some((packages, file)) = line.split_once(": ") {
                if file.trim() == path {
                    let first = packages.split(',').next()?.trim();
                    return Some(first.split(':').next()?.to_string());
                }
            }
        }
        None
    }

    fn list_dir(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder).map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        names.sort();
        names
    }

    fn file_size(&self, path: &str) -> Option<u64> {
        std::fs::metadata(path).ok().map(|m| m.len())
    }

    #[cfg(unix)]
    fn mode(&self, path: &str) -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| m.mode() & 0o7777)
    }

    fn port_users(&self, port: u32) -> Vec<String> {
        let mut inodes = Vec::new();
        for table in ["/proc/net/tcp", "/proc/net/tcp6", "/proc/net/udp", "/proc/net/udp6"] {
            let text = std::fs::read_to_string(table).unwrap_or_default();
            for line in text.lines().skip(1) {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() < 10 {
                    continue;
                }
                let local_port = fields[1].rsplit(':').next().and_then(|p| u32::from_str_radix(p, 16).ok());
                let listening = !table.contains("tcp") || fields[3] == "0A";
                if local_port == Some(port) && listening {
                    inodes.push(format!("socket:[{}]", fields[9]));
                }
            }
        }
        let mut users = Vec::new();
        if inodes.is_empty() {
            return users;
        }
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let pid = entry.file_name().to_string_lossy().to_string();
                if !pid.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let Ok(fds) = std::fs::read_dir(format!("/proc/{}/fd", pid)) else { continue };
                for fd in fds.flatten() {
                    if let Ok(target) = std::fs::read_link(fd.path()) {
                        if inodes.contains(&target.to_string_lossy().to_string()) {
                            let name = std::fs::read_to_string(format!("/proc/{}/comm", pid)).unwrap_or_default().trim().to_string();
                            let label = format!("{} (process {})", name, pid);
                            if !users.contains(&label) {
                                users.push(label);
                            }
                            break;
                        }
                    }
                }
            }
        }
        if users.is_empty() {
            users.push("unknown".to_string());
        }
        users
    }

    fn running(&self, names: &[&str]) -> Vec<String> {
        let mut found = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let pid = entry.file_name().to_string_lossy().to_string();
                if !pid.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let name = std::fs::read_to_string(format!("/proc/{}/comm", pid)).unwrap_or_default().trim().to_string();
                if names.contains(&name.as_str()) && !found.contains(&name) {
                    found.push(name);
                }
            }
        }
        found
    }

    fn library_locations(&self, name: &str) -> Vec<String> {
        if !safe_name(name) {
            return Vec::new();
        }
        let mut folders: Vec<String> = LIBRARY_FOLDERS.iter().map(|f| f.to_string()).collect();
        if let Ok(entries) = std::fs::read_dir("/opt") {
            for entry in entries.flatten() {
                folders.push(format!("{}/lib", entry.path().to_string_lossy()));
                folders.push(format!("{}/lib64", entry.path().to_string_lossy()));
                folders.push(entry.path().to_string_lossy().to_string());
            }
        }
        folders.into_iter().map(|f| format!("{}/{}", f, name)).filter(|p| Path::new(p).exists()).collect()
    }

    fn first_bytes(&self, path: &str, count: usize) -> Vec<u8> {
        use std::io::Read;
        let mut buffer = vec![0u8; count];
        match std::fs::File::open(path).and_then(|mut file| file.read(&mut buffer)) {
            Ok(read) => {
                buffer.truncate(read);
                buffer
            }
            Err(_) => Vec::new(),
        }
    }

    fn mount_options(&self, path: &str) -> Vec<String> {
        let target = std::fs::canonicalize(path).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| path.to_string());
        let text = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        let mut best: Option<(usize, Vec<String>)> = None;
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 4 {
                continue;
            }
            let point = fields[1].replace("\\040", " ");
            let inside = target == point || point == "/" || target.starts_with(&format!("{}/", point.trim_end_matches('/')));
            if inside && best.as_ref().map(|(length, _)| point.len() >= *length).unwrap_or(true) {
                best = Some((point.len(), fields[3].split(',').map(|o| o.to_string()).collect()));
            }
        }
        best.map(|(_, options)| options).unwrap_or_default()
    }

    #[cfg(unix)]
    fn file_owner(&self, path: &str) -> Option<String> {
        use std::os::unix::fs::MetadataExt;
        let uid = std::fs::symlink_metadata(path).ok()?.uid();
        name_of(uid, "/etc/passwd")
    }

    #[cfg(unix)]
    fn file_group(&self, path: &str) -> Option<String> {
        use std::os::unix::fs::MetadataExt;
        let gid = std::fs::metadata(path).ok()?.gid();
        name_of(gid, "/etc/group")
    }

    fn my_groups(&self) -> Vec<String> {
        self.groups.iter().filter_map(|gid| name_of(*gid, "/etc/group")).collect()
    }

    fn home(&self) -> Option<String> {
        std::env::var("HOME").ok().filter(|h| h.starts_with('/'))
    }

    fn held_packages(&self) -> Vec<String> {
        run("apt-mark", &["showhold"]).map(|text| text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
    }

    fn foreign_architectures(&self) -> Vec<String> {
        run("dpkg", &["--print-foreign-architectures"]).map(|text| text.split_whitespace().map(|a| a.to_string()).collect()).unwrap_or_default()
    }

    fn unfinished_packages(&self) -> Vec<String> {
        let text = std::fs::read_to_string("/var/lib/dpkg/status").unwrap_or_default();
        let mut found = Vec::new();
        for block in text.split("\n\n") {
            let mut name = "";
            let mut status = "";
            for line in block.lines() {
                if let Some(value) = line.strip_prefix("Package: ") {
                    name = value.trim();
                } else if let Some(value) = line.strip_prefix("Status: ") {
                    status = value.trim();
                }
            }
            let state = status.rsplit(' ').next().unwrap_or("");
            if !name.is_empty() && ["unpacked", "half-configured", "half-installed", "triggers-awaited", "triggers-pending"].contains(&state) {
                found.push(name.to_string());
            }
        }
        found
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
