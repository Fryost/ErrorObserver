// Rules that look at the system the error happened on. They only run when the tool
// runs on that system; every fact comes from a read-only check (see the system crate).

use super::{diagnosis, found, hint, regex, Diagnosis, Knowledge, BASH_ONLY};

pub struct PackageState {
    pub installed: bool,
    pub candidate: bool,
}

pub struct FileState {
    pub exists: bool,
    pub readable: bool,
    pub writable: bool,
    pub is_dir: bool,
}

pub trait Facts {
    // None: apt does not know the package.
    fn package(&self, name: &str) -> Option<PackageState>;
    // None: there are no package lists at all.
    fn lists_age_days(&self) -> Option<u64>;
    fn components(&self) -> Vec<String>;
    fn command_location(&self, name: &str) -> Option<String>;
    fn path_contains(&self, folder: &str) -> bool;
    fn package_managers_running(&self) -> Vec<String>;
    fn locale_installed(&self, locale: &str) -> Option<bool>;
    fn file(&self, path: &str) -> FileState;
    fn apt_proxy(&self) -> Option<(String, String)>;
    fn cdrom_source(&self) -> Option<String>;
    fn is_root(&self) -> bool;
    // The deb822 file (for example /etc/apt/sources.list.d/ubuntu.sources) that holds the official sources.
    fn official_sources_file(&self) -> Option<String>;
}

pub fn enable_component(component: &str, deb822: Option<String>) -> String {
    match deb822 {
        Some(file) => format!("sudo sed -i '/^Components:/{{/{}/!s/$/ {}/}}' {}", component, component, file),
        None => format!("sudo add-apt-repository {}", component),
    }
}

const STALE_DAYS: u64 = 7;

fn path_of(command: &str) -> String {
    match command.rsplit_once('/') {
        Some((folder, _)) => folder.to_string(),
        None => String::new(),
    }
}

impl Knowledge {
    fn repository_steps(&self, name: &str, facts: &dyn Facts) -> Option<(String, Vec<String>)> {
        let component = self.packages.get(name)?.clone();
        let enabled = facts.components();
        if !enabled.is_empty() && !enabled.contains(&component) {
            return Some((
                format!("{} is in the {} repository, which is not enabled on this system.", name, component),
                vec![enable_component(&component, facts.official_sources_file()), "sudo apt update".to_string(), format!("sudo apt install {}", name)],
            ));
        }
        match facts.lists_age_days() {
            None => Some((
                "This system has no package lists yet (common in fresh containers and new installs).".to_string(),
                vec!["sudo apt update".to_string(), format!("sudo apt install {}", name)],
            )),
            Some(days) if days > STALE_DAYS => Some((
                format!("The package lists were last updated {} days ago.", days),
                vec!["sudo apt update".to_string(), format!("sudo apt install {}", name)],
            )),
            Some(_) => None,
        }
    }

    fn package_on_system(&self, name: &str, facts: &dyn Facts) -> Option<Diagnosis> {
        if let Some(state) = facts.package(name) {
            if state.installed {
                return diagnosis("package-installed", &format!("{} is already installed on this system.", name), vec![format!("apt-cache policy {}", name)]);
            }
            if state.candidate {
                return diagnosis(
                    "package-available",
                    &format!("{} is available now; the package lists were refreshed after the error.", name),
                    vec![format!("sudo apt install {}", name)],
                );
            }
        }
        if let Some((explanation, commands)) = self.repository_steps(name, facts) {
            return diagnosis("package-not-in-lists", &explanation, commands);
        }
        None
    }

    fn command_on_system(&self, error: &str, command: &str, facts: &dyn Facts) -> Option<Diagnosis> {
        if BASH_ONLY.contains(&command) {
            return None;
        }
        let through_sudo = error.contains(&format!("sudo: {}: command not found", command));
        if let Some(location) = facts.command_location(command) {
            let folder = path_of(&location);
            if through_sudo {
                return diagnosis(
                    "sudo-path",
                    &format!("{} is installed in {}, which sudo does not search.", command, folder),
                    vec![format!("sudo {}", location)],
                );
            }
            if !facts.path_contains(&folder) {
                return diagnosis(
                    "not-on-path",
                    &format!("{} is installed in {}, which is not on your PATH.", command, folder),
                    vec![format!("export PATH=\"$PATH:{}\"", folder), format!("echo 'export PATH=\"$PATH:{}\"' >> ~/.bashrc", folder)],
                );
            }
            return None;
        }
        if let Some(caps) = found(r"^([a-z+]+)-(\d+(?:\.\d+)?)$", command) {
            let base = caps[1].to_string();
            if let Some(location) = facts.command_location(&base) {
                if self.command_packages.get(command).is_none() {
                    return diagnosis(
                        "old-version-command",
                        &format!("{} is an old version that this release does not provide; {} is installed. Point the program at {}, or link the old name to it.", command, base, base),
                        vec![format!("sudo ln -s {} /usr/local/bin/{}", location, command)],
                    );
                }
            }
        }
        let package = self.command_packages.get(command)?.clone();
        let versioned = package.chars().any(|c| c.is_ascii_digit()) && !command.chars().any(|c| c.is_ascii_digit());
        if versioned {
            return None;
        }
        let mut commands = vec![format!("sudo apt install {}", package)];
        let mut explanation = format!("{} is not installed; it is provided by the package {}.", command, package);
        if let Some((reason, steps)) = self.repository_steps(&package, facts) {
            commands = steps;
            explanation = format!("{} {}", explanation, reason);
        }
        diagnosis("command-not-installed", &explanation, commands)
    }

    fn permission_on_system(&self, error: &str, facts: &dyn Facts) -> Option<Diagnosis> {
        if facts.is_root() {
            return None;
        }
        if let Some(caps) = found(r"(?m)(?:^|\s)-?(?:bash|sh|zsh): (?:line \d+: )?(/[^\s:]+): Permission denied", error) {
            let target = caps[1].to_string();
            let state = facts.file(&target);
            let parent = path_of(&target);
            let blocked = if state.exists { !state.is_dir && !state.writable } else { !parent.is_empty() && facts.file(&parent).exists && !facts.file(&parent).writable };
            if blocked {
                return diagnosis(
                    "redirect-needs-root",
                    &format!("The shell itself writes to {}, and it runs as you, not as root; sudo does not apply to a > redirection.", target),
                    vec![format!("echo <value> | sudo tee {}", target)],
                );
            }
        }
        if let Some(caps) = found(r"cannot access '([^']*\*[^']*)': (?:No such file or directory|Permission denied)", error) {
            let pattern = caps[1].to_string();
            let folder = path_of(&pattern);
            if !folder.is_empty() && !facts.file(&folder).readable {
                return diagnosis(
                    "glob-not-readable",
                    &format!("You cannot read {}, so your shell could not expand the *; run the whole command as root.", folder),
                    vec![format!("sudo sh -c '<your command> {}'", pattern)],
                );
            }
        }
        if let Some(caps) = found(r"(?:cannot create directory|mkdir|failed to create|cannot create regular file) [‘'`\x22]?(/[^’'\x22\s]+)[’'\x22]?[^\n]*?Permission denied", error) {
            let target = caps[1].to_string();
            let folder = path_of(&target);
            let parent = if folder.is_empty() { "/".to_string() } else { folder };
            if !facts.file(&parent).writable {
                return diagnosis(
                    "folder-not-writable",
                    &format!("You cannot write to {}; it belongs to another user.", parent),
                    vec![format!("ls -ld {}", parent), "sudo <your command>".to_string()],
                );
            }
        }
        if let Some(caps) = found(r"(?:reading|cannot open|cannot stat|opendir) [‘'`\x22]?(/[^’'\x22\s]+)[’'\x22]?[^\n]*?Permission denied", error) {
            let target = caps[1].to_string();
            if facts.file(&target).exists && !facts.file(&target).readable {
                return diagnosis(
                    "file-not-readable",
                    &format!("You cannot read {}; it belongs to another user.", target),
                    vec![format!("ls -l {}", target), "sudo <your command>".to_string()],
                );
            }
        }
        None
    }

    pub fn diagnose_with(&self, error: &str, facts: &dyn Facts) -> Option<Diagnosis> {
        if let Some((file, proxy)) = facts.apt_proxy() {
            if found(r"(?i)unable to connect to|could not connect to|connection failed|temporary failure resolving", error).is_some() && (error.contains(&proxy) || error.contains("3128") || error.contains("8080")) {
                return diagnosis(
                    "apt-proxy-unreachable",
                    &format!("apt is set to use the proxy {} (in {}), which cannot be reached.", proxy, file),
                    vec![format!("sudo sed -i '/Acquire::.*[Pp]roxy/s/^/\\/\\/ /' {}", file), "sudo apt update".to_string()],
                );
            }
        }

        if error.contains("apt-cdrom") || found(r"(?i)cdrom://", error).is_some() {
            if let Some(file) = facts.cdrom_source() {
                return diagnosis(
                    "cdrom-source",
                    &format!("{} lists the installation CD as a package source.", file),
                    vec![format!("sudo sed -i '/^deb cdrom:/s/^/# /' {}", file), "sudo apt update".to_string()],
                );
            }
        }

        if found(r"(?i)could not get lock|unable to acquire the dpkg frontend lock|unable to lock the administration directory", error).is_some()
            && found(r"(?i)permission denied|are you root", error).is_none()
        {
            let running = facts.package_managers_running();
            if !running.is_empty() {
                return diagnosis(
                    "dpkg-busy",
                    &format!("Another package manager is running: {}. Wait for it to finish, then retry.", running.join(", ")),
                    vec!["<retry your command when it has finished>".to_string()],
                );
            }
            return diagnosis(
                "dpkg-stale-lock",
                "No package manager is running, so the lock was left behind by one that was interrupted.",
                vec!["sudo dpkg --configure -a".to_string()],
            );
        }

        if let Some(caps) = found(r"cannot change locale \(([\w.@-]+)\)", error) {
            let locale = caps[1].to_string();
            if facts.locale_installed(&locale) == Some(true) {
                return hint(
                    "locale-set-elsewhere",
                    &format!("The locale {} is installed, so a wrong setting is passed in, often by SSH from another computer.", locale),
                    vec!["locale".to_string()],
                );
            }
        }

        if let Some(caps) = found(r"(?i)unable to locate package ([^\s'\x22]+)|package '?([\w.+-]+)'? has no installation candidate", error) {
            let name = caps.get(1).or(caps.get(2)).unwrap().as_str().trim_end_matches(&['.', ','][..]).to_string();
            if let Some(found) = self.package_on_system(&name, facts) {
                return Some(found);
            }
        }

        if found(r"(?i)not installable|not going to be installed", error).is_some() {
            let enabled = facts.components();
            if !enabled.is_empty() && !enabled.contains(&"universe".to_string()) {
                return diagnosis(
                    "universe-disabled",
                    "A dependency is in the universe repository, which is not enabled on this system.",
                    vec![enable_component("universe", facts.official_sources_file()), "sudo apt update".to_string(), "<retry your command>".to_string()],
                );
            }
        }

        if let Some(caps) = found(r"(?:Command '([\w.+-]+)' not found|(?:bash|zsh|sh|sudo): (?:line \d+: )?([\w.+-]+): (?:command )?not found|(?:^|\s)([\w.+-]+): command not found|zsh: command not found: ([\w.+-]+))", error) {
            let command = caps.get(1).or(caps.get(2)).or(caps.get(3)).or(caps.get(4)).unwrap().as_str().to_string();
            if let Some(found) = self.command_on_system(error, &command, facts) {
                return Some(found);
            }
        }

        if let Some(caps) = found(r"(?:^|\s)([A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)+): No such file or directory", error) {
            let relative = caps[1].to_string();
            let absolute = format!("/{}", relative);
            if !relative.starts_with('.') && facts.file(&absolute).exists && !facts.file(&relative).exists {
                return diagnosis(
                    "missing-leading-slash",
                    &format!("The path {} is relative to the current folder; you probably mean {}.", relative, absolute),
                    vec![format!("<your command with {}>", absolute)],
                );
            }
        }

        if let Some(found) = self.permission_on_system(error, facts) {
            return Some(found);
        }

        let mut result = self.diagnose(error)?;
        if result.commands.iter().any(|c| c.starts_with("sudo add-apt-repository")) {
            let enabled = facts.components();
            result.commands.retain(|c| {
                let component = c.trim_start_matches("sudo add-apt-repository ").to_string();
                !(c.starts_with("sudo add-apt-repository") && enabled.contains(&component))
            });
        }
        let _ = regex;
        Some(result)
    }
}
