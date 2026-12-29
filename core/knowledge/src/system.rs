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
    pub mine: bool,
}

pub trait Facts {
    fn package(&self, name: &str) -> Option<PackageState>;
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
    fn official_sources_file(&self) -> Option<String>;
    fn find_file(&self, name: &str) -> Option<String>;
    fn simulate_install(&self, package: &str) -> Option<bool>;
    fn owner_of(&self, _path: &str) -> Option<String> {
        None
    }
    fn list_dir(&self, _folder: &str) -> Vec<String> {
        Vec::new()
    }
    fn file_size(&self, _path: &str) -> Option<u64> {
        None
    }
    fn mode(&self, _path: &str) -> Option<u32> {
        None
    }
    fn port_users(&self, _port: u32) -> Vec<String> {
        Vec::new()
    }
    fn running(&self, _names: &[&str]) -> Vec<String> {
        Vec::new()
    }
    fn library_locations(&self, _name: &str) -> Vec<String> {
        Vec::new()
    }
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
        if !command.contains('/') && !through_sudo {
            let here = facts.file(command);
            if here.exists && !here.is_dir {
                return diagnosis(
                    "run-from-current-folder",
                    &format!("{} is in the current folder, which the shell does not search for commands; start it with ./ in front.", command),
                    vec![format!("./{}", command)],
                );
            }
        }
        if let Some(location) = facts.command_location(command) {
            let folder = path_of(&location);
            let in_script = found(&format!(r"(?m)^(?:/|\./)[^\s:]*: line \d+: {}: command not found", regex::escape(command)), error).is_some();
            if !through_sudo && in_script && facts.path_contains(&folder) {
                return diagnosis(
                    "script-path",
                    &format!("{} is in {}, which your shell searches but the script's environment does not (scripts started by cron or systemd get a short PATH). Use the full path {} in the script.", command, folder, location),
                    vec![format!("sed -i 's|\\b{}\\b|{}|' <your script>", command, location)],
                );
            }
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
        if through_sudo && self.command_packages.get(command).is_none() {
            return hint(
                "sudo-alias",
                &format!("sudo cannot find {}. If it is an alias or shell function, sudo cannot see it: add alias sudo='sudo ' to ~/.bashrc, or run the real command.", command),
                vec![format!("type {}", command)],
            );
        }
        if !self.command_packages.contains_key(command) && command.len() >= 4 {
            let mut close: Vec<&String> = self.command_packages.keys().filter(|known| known.len().abs_diff(command.len()) <= 1 && known.chars().next() == command.chars().next() && super::edit_distance(known, command) == 1).collect();
            close.sort();
            if close.len() == 1 {
                let guess = close[0].clone();
                let step = match facts.command_location(&guess) {
                    Some(_) => format!("{} <arguments>", guess),
                    None => format!("sudo apt install {}", self.command_packages[&guess]),
                };
                return hint("command-typo", &format!("There is no command {}. Did you mean {}?", command, guess), vec![step]);
            }
        }
        let package = self.command_packages.get(command)?.clone();
        if super::versioned_package(command, &package) {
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

    fn environment_on_system(&self, error: &str, facts: &dyn Facts) -> Option<Diagnosis> {
        if let Some(caps) = found(r"error while loading shared libraries: (lib[\w+.-]+?\.so[\d.]*): cannot open shared object", error) {
            let name = caps[1].to_string();
            let locations = facts.library_locations(&name);
            if let Some(location) = locations.first() {
                let folder = path_of(location);
                if folder.starts_with("/usr/local/lib") {
                    return diagnosis(
                        "library-cache-stale",
                        &format!("{} is installed in {}, but the system's library list was not refreshed after the install.", name, folder),
                        vec!["sudo ldconfig".to_string()],
                    );
                }
                if folder.starts_with("/opt") {
                    let label = folder.trim_start_matches("/opt/").replace('/', "-");
                    return diagnosis(
                        "library-folder-unknown",
                        &format!("{} is in {}, a folder the system does not search for libraries.", name, folder),
                        vec![format!("echo {} | sudo tee /etc/ld.so.conf.d/{}.conf", folder, label), "sudo ldconfig".to_string()],
                    );
                }
            }
        }

        let port = found(r"bind\(\) to [^\s]*:(\d+) failed[^\n]*Address already in use|could not bind to address [^\s]*:(\d+)|Could not bind to [^\s]*:(\d+): Address already in use|listen tcp[46]? [^\s]*:(\d+): bind: address already in use|(?i)port (\d+)[^\n]{0,40}(?:already in use|is in use)|address already in use[^\n]{0,40}:(\d+)\b", error)
            .and_then(|c| (1..=6).find_map(|i| c.get(i)).and_then(|m| m.as_str().parse::<u32>().ok()));
        if let Some(port) = port {
            let users = facts.port_users(port);
            let known: Vec<&String> = users.iter().filter(|u| *u != "unknown").collect();
            if let Some(user) = known.first() {
                let name = user.split(' ').next().unwrap_or("").to_string();
                let pid = found(r"process (\d+)", user).map(|c| c[1].to_string()).unwrap_or_default();
                const SERVICES: [(&str, &str); 10] = [("apache2", "apache2"), ("httpd", "apache2"), ("nginx", "nginx"), ("mysqld", "mysql"), ("mariadbd", "mariadb"), ("tor", "tor"), ("postgres", "postgresql"), ("redis-server", "redis-server"), ("lighttpd", "lighttpd"), ("named", "named")];
                let stop = match SERVICES.iter().find(|(process, _)| *process == name) {
                    Some((_, service)) => format!("sudo systemctl stop {}", service),
                    None => format!("kill {}", pid),
                };
                return diagnosis(
                    "port-in-use",
                    &format!("Port {} is already used by {}. Stop it, or configure one of the two programs to use another port.", port, user),
                    vec![stop, "<retry your command>".to_string()],
                );
            }
            if !users.is_empty() {
                return hint(
                    "port-in-use",
                    &format!("Port {} is already used by another program, often another copy of the same server or a second web server. Find it, stop it, then retry.", port),
                    vec![format!("sudo ss -ltnp 'sport = :{}'", port)],
                );
            }
        }

        if error.contains("/tmp") && found(r"(?i)permission denied", error).is_some() {
            if let Some(mode) = facts.mode("/tmp") {
                if mode != 0o1777 {
                    return diagnosis("tmp-permissions", &format!("/tmp has the permissions {:o}, but every user must be able to write there; it should be 1777.", mode), vec!["sudo chmod 1777 /tmp".to_string()]);
                }
            }
        }

        if found(r"Can't connect to local (?:MySQL|MariaDB) server through socket", error).is_some() {
            if facts.running(&["mysqld", "mariadbd"]).is_empty() {
                for (package, service) in [("mysql-server", "mysql"), ("mariadb-server", "mariadb")] {
                    if facts.package(package).map(|p| p.installed).unwrap_or(false) {
                        return diagnosis("database-not-running", &format!("The {} server is installed but not running.", service), vec![format!("sudo service {} start", service)]);
                    }
                }
                if facts.package("mysql-server").is_some() {
                    return diagnosis("database-not-installed", "Only the MySQL client is installed; there is no server on this computer to connect to.", vec!["sudo apt install mysql-server".to_string()]);
                }
            }
        }

        if found(r"error setting certificate (?:verify locations|file)|unable to get local issuer certificate|certificate verify failed", error).is_some() {
            let bundle = "/etc/ssl/certs/ca-certificates.crt";
            if facts.file_size(bundle).unwrap_or(0) == 0 {
                return diagnosis("ca-bundle-missing", "The system's list of trusted certificate authorities is missing or empty; rebuild it.", vec!["sudo apt install --reinstall ca-certificates".to_string(), "sudo update-ca-certificates --fresh".to_string()]);
            }
        }

        if let Some(caps) = found(r"cannot execute [‘'`\x22]?(cc1(?:plus)?|collect2|as|ld)[’'`\x22]?", error) {
            let tool = caps[1].to_string();
            for base in ["/usr/libexec/gcc/x86_64-linux-gnu", "/usr/lib/gcc/x86_64-linux-gnu"] {
                for version in facts.list_dir(base) {
                    let path = format!("{}/{}/{}", base, version, tool);
                    if !facts.file(&path).exists {
                        if let Some(package) = facts.owner_of(&path) {
                            return diagnosis("compiler-file-missing", &format!("{} belongs to the package {}, which is installed but missing that file; reinstall it.", path, package), vec![format!("sudo apt install --reinstall {}", package)]);
                        }
                    }
                }
            }
            if tool == "cc1plus" {
                return diagnosis("cpp-compiler-missing", "The C++ compiler is not installed.", vec!["sudo apt install g++".to_string()]);
            }
        }

        if let Some(caps) = found(r"(?:cannot open|can't open|Could not open|No such file or directory:?) [‘'`\x22]?(/etc/[^\s’'`\x22:]+)|[‘'`\x22]?(/etc/[^\s’'`\x22:]+)[’'`\x22]?: No such file", error) {
            let path = caps.get(1).or(caps.get(2)).unwrap().as_str().to_string();
            if !facts.file(&path).exists {
                if let Some(package) = facts.owner_of(&path) {
                    return diagnosis(
                        "config-file-missing",
                        &format!("{} is a configuration file of the package {}, and it was deleted. Reinstall the package and ask it to put back missing configuration files.", path, package),
                        vec![format!("sudo apt install --reinstall -o Dpkg::Options::=--force-confmiss {}", package)],
                    );
                }
            }
        }

        if let Some(caps) = found(r"(?:/usr/bin/env|env): [‘'`\x22]?([\w.+-]+)[’'`\x22]?: No such file or directory", error) {
            let name = caps[1].to_string();
            if !facts.file(&name).exists {
                if let Some(location) = facts.command_location(&name) {
                    let folder = path_of(&location);
                    if !["/usr/bin", "/bin"].contains(&folder.as_str()) {
                        return diagnosis(
                            "env-interpreter-path",
                            &format!("{} is installed in {}, which is not on the PATH where the script runs (cron and services use a short PATH). Put the full path in the script's first line.", name, folder),
                            vec![format!("sed -i '1s|.*|#!{}|' <your script>", location)],
                        );
                    }
                }
            }
        }

        if let Some(caps) = found(r"make(?:\[\d+\])?: ([\w+.-]+): (?:No such file or directory|Command not found)", error) {
            let tool = caps[1].to_string();
            if let Some(location) = facts.command_location(&tool) {
                let folder = path_of(&location);
                if facts.path_contains(&folder) {
                    return diagnosis(
                        "different-path",
                        &format!("{} is in {}, which is on your PATH, but the command ran with a different PATH; sudo resets it. Keep your PATH when you use sudo.", tool, folder),
                        vec!["sudo env \x22PATH=$PATH\x22 <your command>".to_string()],
                    );
                }
                return diagnosis(
                    "not-on-path",
                    &format!("{} is installed in {}, which is not on your PATH.", tool, folder),
                    vec![format!("export PATH=\x22$PATH:{}\x22", folder), format!("echo 'export PATH=\x22$PATH:{}\x22' >> ~/.bashrc", folder)],
                );
            }
        }

        if let Some(caps) = found(r"Unsupported file (\S+) given on command ?line", error) {
            let given = caps[1].to_string();
            let state = facts.file(&given);
            let folder = path_of(&given);
            let name = given.rsplit('/').next().unwrap_or(&given).to_string();
            if state.exists && !given.contains('/') {
                return diagnosis("deb-needs-path", "apt treats a bare name as a package name; give the file's path, starting with ./ for the current folder.", vec![format!("sudo apt install ./{}", given)]);
            }
            if !state.exists {
                let listing_folder = if folder.is_empty() { ".".to_string() } else { folder.clone() };
                let mut close: Vec<(usize, String)> = facts
                    .list_dir(&listing_folder)
                    .into_iter()
                    .filter(|f| f.ends_with(".deb"))
                    .map(|f| (super::edit_distance(&f, &name), f))
                    .filter(|(distance, _)| *distance <= 3)
                    .collect();
                close.sort();
                if let Some((_, file)) = close.first() {
                    let path = if folder.is_empty() { format!("./{}", file) } else { format!("{}/{}", folder, file) };
                    return diagnosis("deb-name-typo", &format!("There is no file {}; the file in that folder is {}.", name, file), vec![format!("sudo apt install {}", path)]);
                }
            }
        }

        if let Some(caps) = found(r"fatal: destination path '([^']+)' already exists and is not an empty directory", error) {
            let folder = caps[1].to_string();
            if facts.file(&format!("{}/.git", folder)).exists {
                return diagnosis("clone-exists", &format!("{} is already a clone of a repository; update it instead of cloning again.", folder), vec![format!("cd {} && git pull", folder)]);
            }
        }

        None
    }

    fn permission_on_system(&self, error: &str, facts: &dyn Facts) -> Option<Diagnosis> {
        if facts.is_root() {
            return None;
        }
        if let Some(caps) = found(r"(?:cannot create directory|cannot touch|cannot create regular file) [‘'`\x22]?([^’'`\x22/\n]+)[’'`\x22]?: Permission denied", error) {
            let target = caps[1].to_string();
            let here = facts.file(".");
            if here.exists && !here.writable && !here.mine {
                return diagnosis(
                    "folder-not-writable",
                    &format!("You cannot write to the current folder, so {} cannot be created here; the folder belongs to another user.", target),
                    vec!["ls -ld .".to_string(), "sudo <your command>".to_string()],
                );
            }
        }
        if let Some(caps) = found(r"mkstemp [\x22'](/[^\x22']+)[\x22'] failed: Permission denied", error) {
            let parent = path_of(&caps[1]);
            let parent = if parent.is_empty() { "/".to_string() } else { parent };
            if !facts.file(&parent).writable {
                return diagnosis(
                    "folder-not-writable",
                    &format!("You cannot write to {}; it belongs to another user.", parent),
                    vec![format!("ls -ld {}", parent), "sudo <your command>".to_string()],
                );
            }
        }
        if let Some(caps) = found(r"(?:cannot touch|cannot create regular file|cannot create directory|cannot open|cannot remove|cannot move [^\n]*? to) [‘'`\x22]?([^’'\x22\n]+)[’'\x22]?: Permission denied", error) {
            let target = caps[1].to_string();
            let folder = path_of(&target);
            let parent = if folder.is_empty() { ".".to_string() } else { folder };
            let state = facts.file(&parent);
            if state.exists && state.is_dir && state.mine && !state.writable {
                return diagnosis(
                    "own-folder-not-writable",
                    &format!("The folder {} is yours, but its write permission is off. Turn it back on; sudo is not needed.", parent),
                    vec![format!("chmod u+w {}", parent), "<your command>".to_string()],
                );
            }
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
        let mut result = self.diagnose_system(error, facts)?;
        if result.confident && result.commands.len() <= 2 {
            if let Some(package) = result.commands.first().and_then(|c| c.strip_prefix("sudo apt install ")) {
                let package = package.trim().to_string();
                if !package.contains(' ') && facts.simulate_install(&package) == Some(false) {
                    result.confident = false;
                    result.explanation = format!("{} A test run of apt shows it cannot install {} as is; check: apt-get -s install {}", result.explanation, package, package);
                }
            }
        }
        Some(result)
    }

    fn diagnose_system(&self, error: &str, facts: &dyn Facts) -> Option<Diagnosis> {
        if let Some(found) = self.environment_on_system(error, facts) {
            return Some(found);
        }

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

        let mut missing: Vec<String> = Vec::new();
        for caps in super::regex(super::COMMAND_NOT_FOUND).captures_iter(error) {
            if let Some(name) = (1..=5).find_map(|i| caps.get(i)) {
                let name = name.as_str().to_string();
                if let Some(package) = self.command_packages.get(&name) {
                    if facts.command_location(&name).is_none() && !super::versioned_package(&name, package) && !missing.contains(package) {
                        missing.push(package.clone());
                    }
                }
            }
        }
        if missing.len() >= 2 {
            return diagnosis(
                "commands-not-installed",
                &format!("Several commands are missing; they come from the packages {}.", missing.join(", ")),
                vec![format!("sudo apt install {}", missing.join(" "))],
            );
        }

        if let Some(command) = super::not_found_command(error) {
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

        if let Some(caps) = found(r"(?:env|/usr/bin/env): [‘'`\x22]?([^’'`\x22\s/]+)[’'`\x22]?: No such file or directory", error) {
            let name = caps[1].to_string();
            let here = facts.file(&name);
            if here.exists && !here.is_dir {
                return diagnosis(
                    "run-from-current-folder",
                    &format!("{} is in the current folder, which is not searched for commands; start it with ./ in front.", name),
                    vec![format!("./{}", name)],
                );
            }
        }

        if let Some(caps) = found(r"cannot (?:access|stat|open) [‘'`\x22]?([^’'`\x22/\n]+)[’'`\x22]?: No such file or directory", error) {
            let name = caps[1].to_string();
            if !facts.file(&name).exists {
                if let Some(location) = facts.find_file(&name) {
                    let folder = path_of(&location);
                    return diagnosis(
                        "file-in-other-folder",
                        &format!("{} is not in the current folder; it is in {}.", name, folder),
                        vec![format!("cd {}", folder), "<your command>".to_string()],
                    );
                }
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
