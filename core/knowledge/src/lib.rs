use regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};

pub struct Diagnosis {
    pub rule: String,
    pub explanation: String,
    pub commands: Vec<String>,
    pub confident: bool,
}

const HINT_RULES: [&str; 6] = ["package-unknown", "not-a-package-name", "no-candidate-removed", "repository-without-release", "disk-full", "dns-failure"];

pub struct Knowledge {
    command_packages: HashMap<String, String>,
    packages: HashSet<String>,
    headers: HashMap<&'static str, &'static str>,
    modules: HashMap<&'static str, &'static str>,
}

const HEADERS: [(&str, &str); 26] = [
    ("Python.h", "python3-dev"),
    ("zlib.h", "zlib1g-dev"),
    ("openssl/ssl.h", "libssl-dev"),
    ("openssl/opensslv.h", "libssl-dev"),
    ("ffi.h", "libffi-dev"),
    ("curl/curl.h", "libcurl4-openssl-dev"),
    ("sqlite3.h", "libsqlite3-dev"),
    ("X11/Xlib.h", "libx11-dev"),
    ("GL/gl.h", "libgl-dev"),
    ("GL/glu.h", "libglu1-mesa-dev"),
    ("GL/glut.h", "freeglut3-dev"),
    ("png.h", "libpng-dev"),
    ("jpeglib.h", "libjpeg-dev"),
    ("bzlib.h", "libbz2-dev"),
    ("readline/readline.h", "libreadline-dev"),
    ("ncurses.h", "libncurses-dev"),
    ("curses.h", "libncurses-dev"),
    ("yaml.h", "libyaml-dev"),
    ("libxml/xmlversion.h", "libxml2-dev"),
    ("libxml/parser.h", "libxml2-dev"),
    ("mysql.h", "libmysqlclient-dev"),
    ("libpq-fe.h", "libpq-dev"),
    ("gmp.h", "libgmp-dev"),
    ("lzma.h", "liblzma-dev"),
    ("pcap.h", "libpcap-dev"),
    ("gtk/gtk.h", "libgtk-3-dev"),
];

const MODULES: [(&str, &str); 22] = [
    ("cv2", "python3-opencv"),
    ("PIL", "python3-pil"),
    ("yaml", "python3-yaml"),
    ("bs4", "python3-bs4"),
    ("gi", "python3-gi"),
    ("tkinter", "python3-tk"),
    ("_tkinter", "python3-tk"),
    ("Tkinter", "python3-tk"),
    ("wx", "python3-wxgtk4.0"),
    ("Crypto", "python3-pycryptodome"),
    ("dateutil", "python3-dateutil"),
    ("serial", "python3-serial"),
    ("sklearn", "python3-sklearn"),
    ("skimage", "python3-skimage"),
    ("usb", "python3-usb"),
    ("OpenGL", "python3-opengl"),
    ("pip", "python3-pip"),
    ("setuptools", "python3-setuptools"),
    ("distutils", "python3-setuptools"),
    ("dbus", "python3-dbus"),
    ("apt", "python3-apt"),
    ("lsb_release", "lsb-release"),
];

const BASH_ONLY: [&str; 8] = ["source", "[[", "function", "declare", "shopt", "pushd", "popd", "let"];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

fn found<'a>(pattern: &str, text: &'a str) -> Option<Captures<'a>> {
    regex(pattern).captures(text)
}

fn diagnosis(rule: &str, explanation: &str, commands: Vec<String>) -> Option<Diagnosis> {
    let confident = !HINT_RULES.contains(&rule);
    Some(Diagnosis { rule: rule.to_string(), explanation: explanation.to_string(), commands, confident })
}

impl Knowledge {
    pub fn load(data_folder: &str) -> Result<Knowledge, String> {
        let commands_file = format!("{}/command_packages.tsv", data_folder);
        let packages_file = format!("{}/ubuntu_packages.txt", data_folder);
        let commands_text = std::fs::read_to_string(&commands_file).map_err(|error| format!("{}: {}", commands_file, error))?;
        let packages_text = std::fs::read_to_string(&packages_file).map_err(|error| format!("{}: {}", packages_file, error))?;

        let mut command_packages = HashMap::new();
        for line in commands_text.lines() {
            if let Some((command, package)) = line.split_once('\t') {
                command_packages.insert(command.to_string(), package.to_string());
            }
        }
        let packages = packages_text.lines().map(|line| line.to_string()).collect();
        Ok(Knowledge {
            command_packages,
            packages,
            headers: HEADERS.iter().cloned().collect(),
            modules: MODULES.iter().cloned().collect(),
        })
    }

    fn library_package(&self, library: &str, version: &str) -> Option<String> {
        let base = library.trim_end_matches(".so");
        let major = version.split('.').next().unwrap_or("");
        if major.is_empty() {
            return None;
        }
        let separator = if base.chars().last().map(|c| c.is_ascii_digit()).unwrap_or(false) { "-" } else { "" };
        let wanted = format!("{}{}{}", base, separator, major);
        for candidate in [wanted.clone(), format!("{}t64", wanted)] {
            if self.packages.contains(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    pub fn diagnose(&self, error: &str) -> Option<Diagnosis> {
        if error.contains("dpkg was interrupted") {
            return diagnosis("dpkg-interrupted", "A previous package installation was interrupted.", vec!["sudo dpkg --configure -a".to_string()]);
        }

        if found(r"(?i)(could not open lock file|unable to acquire|unable to lock).*(permission denied|are you root)", error).is_some() {
            return diagnosis("apt-needs-sudo", "Package commands need administrator rights.", vec!["sudo <your apt command>".to_string()]);
        }

        if found(r"(?i)could not get lock|unable to acquire the dpkg frontend lock|unable to lock the administration directory", error).is_some() {
            return diagnosis(
                "dpkg-lock",
                "Another package manager is running, often automatic updates. Wait for it to finish; if nothing is running, repair dpkg.",
                vec!["ps aux | grep -i -E 'apt|dpkg'".to_string(), "sudo dpkg --configure -a".to_string()],
            );
        }

        if let Some(caps) = found(r"(?:NO_PUBKEY|EXPKEYSIG)\s+([0-9A-Fa-f]{8,40})", error) {
            let key = caps[1].to_uppercase();
            return diagnosis(
                "missing-key",
                "The repository's signing key is missing or expired.",
                vec![
                    format!("gpg --keyserver keyserver.ubuntu.com --recv-keys {}", key),
                    format!("gpg --export {} | sudo tee /etc/apt/trusted.gpg.d/{}.gpg > /dev/null", key, key),
                    "sudo apt update".to_string(),
                ],
            );
        }

        if found(r"(?i)hash sum mismatch", error).is_some() {
            return diagnosis("hash-mismatch", "The downloaded package lists are corrupted.", vec!["sudo rm -rf /var/lib/apt/lists/*".to_string(), "sudo apt update".to_string()]);
        }

        if found(r"(?i)(does not have a release file|no longer has a release file)", error).is_some() {
            if let Some(caps) = found(r"ppa\.launchpad(?:content)?\.net/([\w.+-]+)/([\w.+-]+)", error) {
                return diagnosis(
                    "ppa-without-release",
                    "This PPA has no packages for your Ubuntu version.",
                    vec![format!("sudo add-apt-repository --remove ppa:{}/{}", &caps[1], &caps[2]), "sudo apt update".to_string()],
                );
            }
            return diagnosis(
                "repository-without-release",
                "A repository in your sources does not support your Ubuntu version (or the release is end-of-life). Remove or fix that line.",
                vec!["grep -r ^deb /etc/apt/sources.list /etc/apt/sources.list.d/".to_string()],
            );
        }

        if let Some(caps) = found(r"(?i)unable to locate package ([^\s'\x22]+)", error) {
            let name = caps[1].trim_end_matches(&['.', ','][..]).to_string();
            if self.packages.contains(&name) {
                return diagnosis(
                    "package-not-in-lists",
                    "The package exists but your package lists are outdated or the universe repository is off.",
                    vec!["sudo add-apt-repository universe".to_string(), "sudo apt update".to_string(), format!("sudo apt install {}", name)],
                );
            }
            let lower = name.to_lowercase();
            if lower != name && self.packages.contains(&lower) {
                return diagnosis("package-name-case", &format!("Package names are lower case: {}.", lower), vec![format!("sudo apt install {}", lower)]);
            }
            if name.contains(':') || name.ends_with(".gz") || name.ends_with(".deb") || name.ends_with(".log") || name.ends_with(".txt") {
                return diagnosis("not-a-package-name", "This is a file name or version, not a package name.", vec![format!("apt search {}", name.split(':').last().unwrap_or(&name))]);
            }
            return diagnosis("package-unknown", "No package with that name exists in Ubuntu 24.04.", vec!["sudo apt update".to_string(), format!("apt search {}", name)]);
        }

        if let Some(caps) = found(r"(?i)package '?([\w.+-]+)'? has no installation candidate", error) {
            let name = caps[1].to_string();
            if self.packages.contains(&name) {
                return diagnosis("no-candidate-update", "Your package lists are outdated or the universe repository is off.", vec!["sudo add-apt-repository universe".to_string(), "sudo apt update".to_string(), format!("sudo apt install {}", name)]);
            }
            return diagnosis("no-candidate-removed", "This package is not available in current Ubuntu releases; search for a replacement.", vec![format!("apt search {}", name)]);
        }

        if let Some(caps) = found(r"trying to overwrite '([^']+)', which is also in package ([\w.+-]+)", error) {
            let deb = found(r"processing archive (\S+\.deb)", error).map(|c| c[1].to_string()).unwrap_or("<package.deb>".to_string());
            let _ = caps;
            return diagnosis("dpkg-overwrite", "Two packages contain the same file.", vec![format!("sudo dpkg -i --force-overwrite {}", deb), "sudo apt --fix-broken install".to_string()]);
        }

        if let Some(caps) = found(r"(?i)malformed entry (\d+) in list file (\S+)", error) {
            return diagnosis("malformed-source", &format!("Line {} of {} is broken; fix or remove it.", &caps[1], &caps[2]), vec![format!("sudo nano {}", &caps[2])]);
        }

        if let Some(caps) = found(r"configured multiple times in (\S+?):\d+ and (\S+?):(\d+)", error) {
            return diagnosis("duplicate-source", &format!("The same repository is listed twice; remove line {} of {}.", &caps[3], &caps[2]), vec![format!("sudo nano {}", &caps[2])]);
        }

        if let Some(caps) = found(r"([\w./-]+\.sh): (?:line )?\d+: (?:[\w./-]+: )?(?:Syntax error: .*unexpected|.*Bad substitution|(?:source|\[\[|function|declare|shopt|pushd|popd): not found)", error) {
            return diagnosis("bash-script-run-with-sh", "The script uses Bash features but was run with sh.", vec![format!("bash {}", &caps[1])]);
        }

        if let Some(caps) = found(r"(?:/bin/(?:ba)?sh\^M|\r): bad interpreter", error) {
            let _ = caps;
            return diagnosis("windows-line-endings", "The script has Windows line endings.", vec!["sed -i 's/\\r$//' <script>".to_string()]);
        }

        if let Some(caps) = found(r"(?:bash|zsh|sh): (?:line \d+: )?(\./[^\s:]+): Permission denied", error) {
            return diagnosis("script-not-executable", "The file is not marked as executable.", vec![format!("chmod +x {}", &caps[1])]);
        }

        if let Some(caps) = found(r"(?:Command '([\w.+-]+)' not found|(?:bash|zsh|sh|sudo): (?:line \d+: )?([\w.+-]+): (?:command )?not found|^([\w.+-]+): command not found(?:$|[^:])|zsh: command not found: ([\w.+-]+))", error) {
            let command = caps.get(1).or(caps.get(2)).or(caps.get(3)).or(caps.get(4)).unwrap().as_str();
            if BASH_ONLY.contains(&command) {
                return diagnosis("bash-script-run-with-sh", "The script uses Bash features but was run with sh.", vec!["bash <script>".to_string()]);
            }
            if let Some(package) = self.command_packages.get(command) {
                let versioned = package.chars().any(|c| c.is_ascii_digit()) && !command.chars().any(|c| c.is_ascii_digit());
                if versioned || error.contains("setlocale") {
                    return None;
                }
                return diagnosis("command-not-installed", &format!("{} is provided by the package {}.", command, package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if let Some(caps) = found(r"error while loading shared libraries: (lib[\w+.-]+?\.so)(?:\.([\d.]+))?: cannot open shared object", error) {
            let version = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if let Some(package) = self.library_package(&caps[1], version) {
                return diagnosis("missing-library", &format!("The library {} is missing.", &caps[1]), vec![format!("sudo apt install {}", package)]);
            }
        }

        if let Some(caps) = found(r"fatal error: ([\w/.+-]+\.h): No such file", error) {
            if let Some(package) = self.headers.get(&caps[1]) {
                return diagnosis("missing-header", &format!("{} comes from the package {}.", &caps[1], package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if let Some(caps) = found(r"cannot find -l([\w+.-]+)", error) {
            let library = caps[1].to_string();
            if library == "gcc" || library == "gcc_s" || library == "stdc++" {
                return diagnosis("missing-multilib", "32-bit build libraries are missing.", vec!["sudo apt install gcc-multilib g++-multilib".to_string()]);
            }
            let package = format!("lib{}-dev", library);
            if self.packages.contains(&package) {
                return diagnosis("missing-dev-library", &format!("The linker needs the package {}.", package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if let Some(caps) = found(r"No module named '?([\w]+)", error) {
            let module = caps[1].to_string();
            if module == "apt_pkg" {
                return diagnosis("broken-python-apt", "The python3-apt package is broken or Python was changed.", vec!["sudo apt install --reinstall python3-apt".to_string()]);
            }
            if let Some(package) = self.modules.get(module.as_str()) {
                return diagnosis("missing-python-module", &format!("The module {} comes from the package {}.", module, package), vec![format!("sudo apt install {}", package)]);
            }
            let package = format!("python3-{}", module.to_lowercase());
            if self.packages.contains(&package) {
                return diagnosis("missing-python-module", &format!("The module {} comes from the package {}.", module, package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if found(r"externally-managed-environment", error).is_some() {
            return diagnosis("pip-externally-managed", "Install Python packages in a virtual environment.", vec!["python3 -m venv .venv".to_string(), "source .venv/bin/activate".to_string(), "pip install <package>".to_string()]);
        }

        if let Some(caps) = found(r"sudo: unable to resolve host ([\w.-]+)", error) {
            let _ = caps;
            return diagnosis("hostname-not-in-hosts", "Your hostname is missing from /etc/hosts.", vec!["echo \"127.0.1.1 $(hostname)\" | sudo tee -a /etc/hosts".to_string()]);
        }

        if let Some(caps) = found(r"([\w.-]+) is not in the sudoers file", error) {
            return diagnosis("not-in-sudoers", "Your user has no administrator rights; add it to the sudo group as root.", vec!["su -".to_string(), format!("usermod -aG sudo {}", &caps[1])]);
        }

        if found(r"(?i)no space left on device", error).is_some() {
            if error.contains("/boot") {
                return diagnosis("boot-full", "The /boot partition is full of old kernels.", vec!["sudo apt autoremove --purge".to_string()]);
            }
            return diagnosis("disk-full", "The disk is full.", vec!["df -h".to_string(), "sudo apt clean".to_string(), "sudo journalctl --vacuum-size=200M".to_string()]);
        }

        if found(r"(?i)temporary failure in name resolution|could not resolve host", error).is_some() {
            return diagnosis("dns-failure", "Domain names cannot be resolved; check the connection and DNS.", vec!["ping -c 3 8.8.8.8".to_string(), "resolvectl status".to_string(), "sudo systemctl restart systemd-resolved".to_string()]);
        }

        if found(r"(?i)unmet dependencies|held broken packages", error).is_some() {
            let suggested = error.contains("--fix-broken") || error.contains("using -f") || error.contains("-f install");
            let mut result = diagnosis("broken-dependencies", "Some packages have unmet dependencies.", vec!["sudo apt update".to_string(), "sudo apt --fix-broken install".to_string()]);
            if let Some(found) = result.as_mut() {
                found.confident = suggested;
            }
            return result;
        }

        if found(r"(?i)possible missing firmware", error).is_some() {
            return diagnosis("missing-firmware", "This warning is usually harmless; installing the firmware package removes it.", vec!["sudo apt install linux-firmware".to_string()]);
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knowledge() -> Knowledge {
        let mut command_packages = HashMap::new();
        command_packages.insert("htop".to_string(), "htop".to_string());
        command_packages.insert("ifconfig".to_string(), "net-tools".to_string());
        let packages = ["htop", "net-tools", "python3-yaml", "libssl-dev", "libfoo3", "vlc"].iter().map(|p| p.to_string()).collect();
        Knowledge { command_packages, packages, headers: HEADERS.iter().cloned().collect(), modules: MODULES.iter().cloned().collect() }
    }

    fn rule(error: &str) -> String {
        knowledge().diagnose(error).map(|d| d.rule).unwrap_or("none".to_string())
    }

    #[test]
    fn recognises_common_errors() {
        assert_eq!(rule("ifconfig: command not found"), "command-not-installed");
        assert_eq!(knowledge().diagnose("zsh: command not found: htop").unwrap().commands, vec!["sudo apt install htop"]);
        assert_eq!(rule("Command 'htop' not found, but can be installed with:"), "command-not-installed");
        assert_eq!(rule("E: Unable to locate package htop"), "package-not-in-lists");
        assert_eq!(rule("E: Unable to locate package vlcc"), "package-unknown");
        assert_eq!(rule("bash: /etc/bash.bashrc: Permission denied"), "none");
        assert_eq!(rule("W: GPG error: ... NO_PUBKEY 7EA0A9C3F273FCD8"), "missing-key");
        assert_eq!(rule("E: Could not get lock /var/lib/dpkg/lock-frontend - open (11: Resource temporarily unavailable)"), "dpkg-lock");
        assert_eq!(rule("E: Could not open lock file /var/lib/dpkg/lock-frontend - open (13: Permission denied)"), "apt-needs-sudo");
        assert_eq!(rule("daily.sh: 2: daily.sh: Syntax error: \"(\" unexpected (expecting \"fi\")"), "bash-script-run-with-sh");
        assert_eq!(rule("bash: ./run.sh: Permission denied"), "script-not-executable");
        assert_eq!(rule("ModuleNotFoundError: No module named 'yaml'"), "missing-python-module");
        assert_eq!(rule("fatal error: openssl/ssl.h: No such file or directory"), "missing-header");
        assert_eq!(rule("error while loading shared libraries: libfoo.so.3: cannot open shared object file"), "missing-library");
        assert_eq!(rule("Segmentation fault (core dumped)"), "none");
    }

    #[test]
    fn fills_in_names() {
        let d = knowledge().diagnose("ifconfig: command not found").unwrap();
        assert_eq!(d.commands, vec!["sudo apt install net-tools"]);
        let d = knowledge().diagnose("E: Unable to locate package VLC").unwrap();
        assert_eq!(d.commands, vec!["sudo apt install vlc"]);
        let d = knowledge().diagnose("W: GPG error: NO_PUBKEY 7ea0a9c3f273fcd8").unwrap();
        assert!(d.commands[0].ends_with("7EA0A9C3F273FCD8"));
    }
}