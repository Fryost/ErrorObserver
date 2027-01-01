use regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};

mod files;
mod system;
use files::FileIndex;
pub use system::{Facts, FileState, PackageState};
use std::sync::OnceLock;

pub struct Diagnosis {
    pub rule: String,
    pub explanation: String,
    pub commands: Vec<String>,
    pub confident: bool,
}

const HINT_RULES: [&str; 6] = ["package-unknown", "not-a-package-name", "no-candidate-removed", "repository-without-release", "disk-full", "dns-failure"];

pub struct Knowledge {
    command_packages: HashMap<String, String>,
    packages: HashMap<String, String>,
    base_packages: HashSet<String>,
    sbin_commands: HashSet<String>,
    headers: HashMap<&'static str, &'static str>,
    modules: HashMap<&'static str, &'static str>,
    data_folder: String,
    files: OnceLock<FileIndex>,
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

const MOVED_RELEASES: [&str; 37] = [
    "warty", "hoary", "breezy", "dapper", "edgy", "feisty", "gutsy", "hardy", "intrepid", "jaunty", "karmic", "lucid", "maverick", "natty", "oneiric", "precise", "quantal", "raring", "saucy", "utopic", "vivid", "wily", "yakkety", "zesty", "artful", "cosmic", "disco", "eoan", "groovy", "hirsute", "impish", "kinetic", "lunar", "mantic", "oracular", "plucky", "jessie",
];

fn hint(rule: &str, explanation: &str, commands: Vec<String>) -> Option<Diagnosis> {
    Some(Diagnosis { rule: rule.to_string(), explanation: explanation.to_string(), commands, confident: false })
}

const VENDOR_KEYS: [(&str, &str, &str); 7] = [
    ("packages.microsoft.com", "microsoft", "https://packages.microsoft.com/keys/microsoft.asc"),
    ("dl.google.com", "google", "https://dl.google.com/linux/linux_signing_key.pub"),
    ("download.docker.com", "docker", "https://download.docker.com/linux/ubuntu/gpg"),
    ("dl.winehq.org", "winehq", "https://dl.winehq.org/wine-builds/winehq.key"),
    ("download.sublimetext.com", "sublimetext", "https://download.sublimetext.com/sublimehq-pub.gpg"),
    ("dl.yarnpkg.com", "yarn", "https://dl.yarnpkg.com/debian/pubkey.gpg"),
    ("download.virtualbox.org", "virtualbox", "https://www.virtualbox.org/download/oracle_vbox_2016.asc"),
];

const RENAMED: [(&str, &str); 19] = [
    ("exfat-utils", "exfatprogs"),
    ("linux", "linux-generic"),
    ("android-tools-fastboot", "fastboot"),
    ("android-tools-adb", "adb"),
    ("python-numpy", "python3-numpy"),
    ("netcat", "netcat-openbsd"),
    ("qt5-default", "qtbase5-dev"),
    ("libpng12-0", "libpng16-16t64"),
    ("bcm43xx-fwcutter", "b43-fwcutter"),
    ("libsapi", "libtss2-dev"),
    ("libsapi-dev", "libtss2-dev"),
    ("python-pip", "python3-pip"),
    ("python-dev", "python3-dev"),
    ("python", "python3"),
    ("libssl1.0-dev", "libssl-dev"),
    ("openjdk-8-jre", "openjdk-17-jre"),
    ("mysql", "mysql-server"),
    ("ifconfig", "net-tools"),
    ("libncurses5-dev", "libncurses-dev"),
];

const COMMAND_NOT_FOUND: &str = r"(?m)(?:Command '([\w.+-]+)' not found|(?:bash|zsh|sh|sudo): (?:line \d+: )?([\w.+-]+): (?:command )?not found|^[^\s:]+: (?:line )?\d+: ([\w.+-]+): (?:command )?not found|(?:^|\s)([\w.+-]+): command not found(?:$|[^:])|zsh: command not found: ([\w.+-]+))";

fn not_found_command(error: &str) -> Option<String> {
    let caps = found(COMMAND_NOT_FOUND, error)?;
    Some(caps.get(1).or(caps.get(2)).or(caps.get(3)).or(caps.get(4)).or(caps.get(5))?.as_str().to_string())
}

fn versioned_package(command: &str, package: &str) -> bool {
    if command.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    found(r"\d\.\d|-\d+$|-\d+-|[a-z]\d+$", package).is_some() && !package.starts_with("x11")
}

const CMAKE_MODULES: [(&str, &str); 40] = [
    ("zlib", "zlib1g-dev"), ("openssl", "libssl-dev"), ("png", "libpng-dev"), ("jpeg", "libjpeg-dev"), ("curl", "libcurl4-openssl-dev"),
    ("boost", "libboost-all-dev"), ("bzip2", "libbz2-dev"), ("libxml2", "libxml2-dev"), ("sqlite3", "libsqlite3-dev"), ("freetype", "libfreetype-dev"),
    ("pkgconfig", "pkg-config"), ("expat", "libexpat1-dev"), ("gtest", "libgtest-dev"), ("x11", "libx11-dev"), ("opengl", "libgl-dev"),
    ("glut", "freeglut3-dev"), ("glew", "libglew-dev"), ("liblzma", "liblzma-dev"), ("curses", "libncurses-dev"), ("python3", "python3-dev"),
    ("pythonlibs", "python3-dev"), ("pythoninterp", "python3"), ("gsl", "libgsl-dev"), ("lapack", "liblapack-dev"), ("blas", "libblas-dev"),
    ("tiff", "libtiff-dev"), ("gif", "libgif-dev"), ("doxygen", "doxygen"), ("git", "git"), ("flex", "flex"),
    ("bison", "bison"), ("libarchive", "libarchive-dev"), ("postgresql", "libpq-dev"), ("alsa", "libasound2-dev"), ("hdf5", "libhdf5-dev"),
    ("cuda", "nvidia-cuda-toolkit"), ("protobuf", "libprotobuf-dev"), ("fontconfig", "libfontconfig-dev"), ("gettext", "gettext"), ("eigen3", "libeigen3-dev"),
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

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut current = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            current[j] = (previous[j] + 1).min(current[j - 1] + 1).min(previous[j - 1] + cost);
        }
        previous = current;
    }
    previous[b.len()]
}

fn read_list(file: &str) -> HashSet<String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().map(|line| line.trim().to_string()).filter(|line| !line.is_empty()).collect()
}

impl Knowledge {
    fn similar_packages(&self, name: &str) -> Vec<String> {
        let wanted = name.to_lowercase();
        for (old, new) in RENAMED.iter() {
            if wanted == *old && self.packages.contains_key(*new) {
                return vec![new.to_string()];
            }
        }
        let digits = |text: &str| text.chars().filter(|c| c.is_ascii_digit()).collect::<String>();
        let unversioned = regex(r"[0-9][0-9.]*(t64)?").replace_all(&wanted, "").replace("--", "-");
        if unversioned != wanted && self.packages.contains_key(&unversioned) {
            return vec![unversioned];
        }
        let mut prefixed: Vec<String> = ["-server", "-client", "-cli", "-utils", "-tools"].iter().map(|suffix| format!("{}{}", wanted, suffix)).filter(|p| self.packages.contains_key(p)).collect();
        if !prefixed.is_empty() {
            prefixed.truncate(3);
            return prefixed;
        }
        let mut found: Vec<(usize, usize, String)> = Vec::new();
        for package in self.packages.keys() {
            if digits(package) != digits(&wanted) {
                continue;
            }
            if package.len() + 2 < wanted.len() || wanted.len() + 2 < package.len() {
                continue;
            }
            let distance = edit_distance(&wanted, package);
            if distance > 0 && distance <= 2 && distance * 5 <= wanted.len() && package.chars().next() == wanted.chars().next() {
                found.push((distance, package.len(), package.clone()));
            }
        }
        found.sort();
        let close: Vec<String> = found.into_iter().take(3).map(|(_, _, package)| package).collect();
        if !close.is_empty() {
            return close;
        }
        for part in wanted.split('-') {
            if part.len() >= 4 {
                if let Some(package) = self.command_packages.get(part) {
                    return vec![package.clone()];
                }
            }
        }
        let stem: String = wanted.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        if stem.len() >= 4 && stem.len() < wanted.len() {
            let mut started: Vec<&String> = self.packages.keys().filter(|p| p.starts_with(&format!("{}-", stem)) || **p == stem).collect();
            started.sort_by_key(|p| (p.len(), p.to_string()));
            return started.into_iter().take(3).cloned().collect();
        }
        Vec::new()
    }

    fn other_version(&self, name: &str) -> Option<(String, Vec<String>)> {
        let caps = found(r"^(openjdk-|gcc-|g\+\+-|clang-|postgresql-|python3\.|php)(\d+(?:\.\d+)?)(-[a-z-]+)?$", name)?;
        let prefix = caps[1].to_string();
        let wanted: f64 = caps[2].parse().ok()?;
        let suffix = caps.get(3).map(|m| m.as_str()).unwrap_or("").to_string();
        let pattern = regex(&format!(r"^{}(\d+(?:\.\d+)?){}$", regex::escape(&prefix), regex::escape(&suffix)));
        let mut versions: Vec<(f64, String)> = Vec::new();
        for package in self.packages.keys() {
            if let Some(found) = pattern.captures(package) {
                if let Ok(number) = found[1].parse::<f64>() {
                    versions.push((number, package.clone()));
                }
            }
        }
        if versions.is_empty() {
            return None;
        }
        versions.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let nearest = versions.iter().find(|(number, _)| *number >= wanted).or(versions.last())?.1.clone();
        Some((nearest, versions.into_iter().map(|(_, package)| package).collect()))
    }

    fn renamed_package(&self, name: &str) -> Option<String> {
        let wanted = name.to_lowercase();
        for (old, new) in RENAMED.iter() {
            if wanted == *old && self.packages.contains_key(*new) {
                return Some(new.to_string());
            }
        }
        if let Some(language) = wanted.strip_prefix("language-support-") {
            let modern = format!("language-pack-{}", language);
            if self.packages.contains_key(&modern) {
                return Some(modern);
            }
        }
        if let Some(rest) = wanted.strip_prefix("python-") {
            let modern = format!("python3-{}", rest);
            if self.packages.contains_key(&modern) {
                return Some(modern);
            }
        }
        None
    }

    fn install_steps(&self, name: &str) -> Vec<String> {
        let mut steps = Vec::new();
        let component = self.packages.get(name).map(|c| c.as_str()).unwrap_or("main");
        if component != "main" {
            steps.push(format!("sudo add-apt-repository {}", component));
        }
        let _ = system::enable_component;
        steps.push("sudo apt update".to_string());
        steps.push(format!("sudo apt install {}", name));
        steps
    }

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
        let mut packages = HashMap::new();
        for line in packages_text.lines() {
            let (name, component) = line.split_once('\t').unwrap_or((line, "universe"));
            packages.insert(name.to_string(), component.to_string());
        }
        for (command, package) in command_packages.iter_mut() {
            if !package.contains(command.as_str()) && packages.contains_key(command.as_str()) {
                *package = command.clone();
            }
        }
        Ok(Knowledge {
            command_packages,
            packages,
            base_packages: read_list(&format!("{}/base_packages.txt", data_folder)),
            sbin_commands: read_list(&format!("{}/sbin_commands.txt", data_folder)),
            headers: HEADERS.iter().cloned().collect(),
            modules: MODULES.iter().cloned().collect(),
            data_folder: data_folder.to_string(),
            files: OnceLock::new(),
        })
    }

    fn files(&self) -> &FileIndex {
        self.files.get_or_init(|| FileIndex::load(&format!("{}/file_packages.tsv.gz", self.data_folder)))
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
            if self.packages.contains_key(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    pub fn diagnose(&self, error: &str) -> Option<Diagnosis> {
        let mut locale_hint = None;
        if let Some(caps) = found(r"cannot change locale \(([\w.@-]+)\)|Cannot set LC_\w+ to default locale", error) {
            let named = found(r#"(?m)^\s*(?:LC_ALL|LANG|LC_CTYPE)=\x22?([A-Za-z]{2,3}_[A-Za-z]{2}[\w.@-]*)"#, error).map(|c| c[1].to_string());
            let locale = caps.get(1).map(|m| m.as_str().to_string()).or(named).unwrap_or("en_US.UTF-8".to_string());
            let commands = vec![format!("sudo locale-gen {}", locale), "sudo update-locale".to_string()];
            let rest = regex(r"(?i)(perl: )?warning: [^.]*?locale[^.]*|locale: [^:]+: No such file or directory|[^ ]*setlocale: [^:]+: cannot change locale \([^)]*\)(: No such file or directory)?|Setting locale failed\.?|Cannot set LC_\w+ to default locale(: No such file or directory)?").replace_all(error, " ");
            let other_error = regex(r"(?i)error|failed|unable|cannot|can't|not found|denied|E: |unmet|traceback|refused|no space").is_match(&rest);
            if !other_error {
                return diagnosis("missing-locale", &format!("The locale {} is not generated.", locale), commands);
            }
            locale_hint = hint("missing-locale", &format!("The locale {} is not generated; this warning is probably not the main problem.", locale), commands);
        }

        if found(r"(?i)no space left on device", error).is_some() && error.contains("/boot") {
            return diagnosis("boot-full", "The /boot partition is full of old kernels.", vec!["sudo apt autoremove --purge".to_string()]);
        }

        if found(r"(?i)read-only file system", error).is_some() {
            return hint("read-only-filesystem", "The disk was remounted read-only, usually after file system errors. Check it from a live USB.", vec!["sudo fsck -f /dev/<partition>".to_string()]);
        }

        if error.contains("dpkg was interrupted") {
            return diagnosis("dpkg-interrupted", "A previous package installation was interrupted.", vec!["sudo dpkg --configure -a".to_string()]);
        }

        if found(r"(?:^|[\s:])sudo: (?:command )?not found", error).is_some() {
            return diagnosis("sudo-not-installed", "sudo is not installed; install it as root.", vec!["su -c 'apt install sudo'".to_string()]);
        }

        if found(r"requested operation requires superuser privilege", error).is_some() {
            return diagnosis("needs-sudo", "dpkg changes system files, so it must run as root.", vec!["sudo <your command>".to_string()]);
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

        if error.contains("EXPKEYSIG") || found(r"(?i)key.*expired|expired.*key", error).is_some() {
            return hint(
                "expired-key",
                "The repository's signing key has expired. Only its owner can renew it: get the new key from the vendor's site, or disable the repository.",
                vec!["grep -rl ^deb /etc/apt/sources.list.d/".to_string()],
            );
        }

        if let Some(caps) = found(r"NO_PUBKEY\s+([0-9A-Fa-f]{8,40})", error) {
            let key = caps[1].to_uppercase();
            for (host, name, url) in VENDOR_KEYS.iter() {
                if error.contains(host) {
                    return diagnosis(
                        "missing-vendor-key",
                        &format!("The signing key for the {} repository is missing; download it from {}.", name, host),
                        vec![format!("curl -fsSL {} | sudo gpg --dearmor -o /etc/apt/trusted.gpg.d/{}.gpg", url, name), "sudo apt update".to_string()],
                    );
                }
            }
            let ubuntu_hosted = found(r"(?i)ppa\.launchpad|launchpadcontent|ubuntu\.com", error).is_some()
                || found(r"(?i)GPG error: https?://", error).is_none();
            if !ubuntu_hosted || error.contains("keyserver receive failed") {
                return hint(
                    "missing-third-party-key",
                    "The signing key for a third-party repository is missing. Get it from that project's install instructions; the Ubuntu keyserver may not have it.",
                    vec![format!("gpg --keyserver keyserver.ubuntu.com --recv-keys {}", key)],
                );
            }
            return diagnosis(
                "missing-key",
                "The repository's signing key is missing.",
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

        if let Some(caps) = found(r"Package ([\w.+-]+) is a virtual package provided by:\s*\n((?:[ \t]+[\w.+-]+[^\n]*\n?)+)", error) {
            let mut providers: Vec<String> = Vec::new();
            for line in caps[2].lines() {
                if let Some(name) = line.split_whitespace().next() {
                    if !name.contains(':') && !providers.iter().any(|p| p == name) {
                        providers.push(name.to_string());
                    }
                }
            }
            if let Some(first) = providers.first() {
                return diagnosis(
                    "virtual-package",
                    &format!("{} is not a real package; it is provided by {}. Install one of them.", &caps[1], providers.join(", ")),
                    vec![format!("sudo apt install {}", first)],
                );
            }
        }

        if found(r"(?i)package '?wine32'? has no installation candidate|unable to locate package wine32\b", error).is_some() {
            return diagnosis(
                "wine32-needs-i386",
                "wine32 is a 32-bit package, and 32-bit packages are not enabled on this system.",
                vec!["sudo dpkg --add-architecture i386".to_string(), "sudo apt update".to_string(), "sudo apt install wine32".to_string()],
            );
        }

        if let Some(caps) = found(r"(?i)unable to locate package ([^\s'\x22]+)", error) {
            let name = caps[1].trim_end_matches(&['.', ','][..]).to_string();
            if self.packages.contains_key(&name) {
                return diagnosis(
                    "package-not-in-lists",
                    "The package exists but your package lists are outdated or its repository is off.",
                    self.install_steps(&name),
                );
            }
            let lower = name.to_lowercase();
            if lower != name && self.packages.contains_key(&lower) {
                return diagnosis("package-name-case", &format!("Package names are lower case: {}.", lower), vec![format!("sudo apt install {}", lower)]);
            }
            if name.contains(':') || name.ends_with(".gz") || name.ends_with(".deb") || name.ends_with(".log") || name.ends_with(".txt") {
                return diagnosis("not-a-package-name", "This is a file name or version, not a package name.", vec![format!("apt search {}", name.split(':').last().unwrap_or(&name))]);
            }
            if let Some(renamed) = self.renamed_package(&name) {
                return diagnosis("package-renamed", &format!("{} was renamed; on Ubuntu 24.04 it is {}.", name, renamed), vec![format!("sudo apt install {}", renamed)]);
            }
            if let Some((other, versions)) = self.other_version(&name) {
                return diagnosis(
                    "version-not-in-release",
                    &format!("Version {} is not in Ubuntu 24.04. Available versions: {}. {} is the nearest.", name, versions.join(", "), other),
                    vec![format!("sudo apt install {}", other)],
                );
            }
            let similar = self.similar_packages(&name);
            if !similar.is_empty() {
                return diagnosis("package-unknown", &format!("No package named {} exists in Ubuntu 24.04. Similar names: {}.", name, similar.join(", ")), vec![format!("apt show {}", similar[0])]);
            }
            return diagnosis("package-unknown", "No package with that name exists in Ubuntu 24.04.", vec!["sudo apt update".to_string(), format!("apt search {}", name)]);
        }

        if let Some(caps) = found(r"(?i)package '?([\w.+-]+)'? has no installation candidate", error) {
            let name = caps[1].to_string();
            if let Some(caps) = found(r"(?s)However the following packages replace it:\s*\n\s*([\w.+-]+)", error) {
                return diagnosis("package-replaced", &format!("{} is replaced by {}.", name, &caps[1]), vec![format!("sudo apt install {}", &caps[1])]);
            }
            if let Some(renamed) = self.renamed_package(&name) {
                return diagnosis("package-renamed", &format!("{} was renamed; on Ubuntu 24.04 it is {}.", name, renamed), vec![format!("sudo apt install {}", renamed)]);
            }
            if self.packages.contains_key(&name) {
                if self.packages.get(&name).map(|c| c == "main").unwrap_or(false) {
                    return hint(
                        "sources-broken",
                        "This package is in Ubuntu's main repository, so your sources list is probably empty or broken. Check it, then update.",
                        vec!["grep -rh ^deb /etc/apt/sources.list /etc/apt/sources.list.d/".to_string(), "sudo apt update".to_string()],
                    );
                }
                return diagnosis("no-candidate-update", "Your package lists are outdated or the package's repository is off.", self.install_steps(&name));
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

        if found(r"(?m)(?:^|: )@(?:reboot|yearly|annually|monthly|weekly|daily|midnight|hourly): command not found", error).is_some() {
            return diagnosis(
                "crontab-line",
                "This is a line for the crontab (the list of scheduled jobs), not a command to type. Add it with crontab -e.",
                vec!["crontab -e".to_string()],
            );
        }

        if let Some(caps) = found(r"error in /etc/sudo\.conf, line (\d+)", error) {
            return diagnosis(
                "sudo-conf-broken",
                &format!("Line {} of /etc/sudo.conf loads a sudo plugin that is missing, so sudo cannot start. pkexec still works; it can comment out that line.", &caps[1]),
                vec![format!("pkexec sed -i '{}s/^/# /' /etc/sudo.conf", &caps[1])],
            );
        }

        if let Some(caps) = found(r"The value '([\w.+-]+)' is invalid for APT::Default-Release", error) {
            return hint(
                "release-not-in-sources",
                &format!("{} is not a release in your package sources (it may be another Ubuntu version or a Debian release). Leave out -t {} and install the package from your own release.", &caps[1], &caps[1]),
                vec!["sudo apt install <package>".to_string()],
            );
        }

        if let Some(caps) = found(r"dependency problems prevent configuration of ([\w.+-]+)", error) {
            return diagnosis(
                "deb-missing-dependencies",
                &format!("{} needs packages that are not installed; apt can install them and finish the setup.", &caps[1]),
                vec!["sudo apt -f install".to_string()],
            );
        }

        if let Some(caps) = found(r"Call to undefined function ([a-z0-9]+)_\w*\(", error) {
            const PHP_FUNCTIONS: [(&str, &str); 14] = [
                ("pg", "php-pgsql"), ("mysqli", "php-mysql"), ("mysql", "php-mysql"), ("curl", "php-curl"), ("mb", "php-mbstring"),
                ("imagecreatefromjpeg", "php-gd"), ("imagecreatetruecolor", "php-gd"), ("simplexml", "php-xml"), ("zip", "php-zip"),
                ("bcadd", "php-bcmath"), ("gmp", "php-gmp"), ("ldap", "php-ldap"), ("sqlite", "php-sqlite3"), ("intl", "php-intl"),
            ];
            let prefix = caps[1].to_string();
            if let Some((_, package)) = PHP_FUNCTIONS.iter().find(|(name, _)| *name == prefix) {
                return diagnosis(
                    "php-extension-missing",
                    &format!("The function comes from a PHP extension that is not installed: {}.", package),
                    vec![format!("sudo apt install {}", package), "<restart your web server if PHP runs in one>".to_string()],
                );
            }
        }

        if let Some(caps) = found(r"(?:/usr/bin/env|env): [‘'`\x22]?([\w+-]+)[’'`\x22]?: No such file or directory|#!\s*/usr/bin/([\w+-]+): bad interpreter|^[^\n:]*: /usr/bin/([\w+-]+): bad interpreter: No such file", error) {
            let interpreter = caps.get(1).or(caps.get(2)).or(caps.get(3)).unwrap().as_str();
            if let Some(package) = self.command_packages.get(interpreter) {
                return diagnosis(
                    "script-interpreter-missing",
                    &format!("The script's first line asks for {}, which is not installed; it comes from the package {}.", interpreter, package),
                    vec![format!("sudo apt install {}", package)],
                );
            }
        }

        if let Some(caps) = found(r"make(?:\[\d+\])?: ([\w+.-]+): (?:No such file or directory|Command not found)", error) {
            let tool = caps[1].to_string();
            if ["gcc", "g++", "cc", "c++", "make"].contains(&tool.as_str()) {
                return diagnosis("build-tools-missing", "The compiler is not installed; build-essential installs gcc, g++ and make.", vec!["sudo apt install build-essential".to_string()]);
            }
            if let Some(package) = self.command_packages.get(&tool) {
                return diagnosis("command-not-installed", &format!("{} is provided by the package {}.", tool, package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if let Some(command) = not_found_command(error) {
            let command = command.as_str();
            if ["apt", "apt-get", "apt-cache", "dpkg", "aptitude"].contains(&command) {
                return hint(
                    "not-debian",
                    &format!("{} is missing, so this system is probably not Debian or Ubuntu (for example Red Hat, Fedora, Alpine or macOS). Use that system's package manager.", command),
                    vec!["cat /etc/os-release".to_string()],
                );
            }
            if BASH_ONLY.contains(&command) {
                return diagnosis("bash-script-run-with-sh", "The script uses Bash features but was run with sh.", vec!["bash <script>".to_string()]);
            }
            if let Some(package) = self.command_packages.get(command) {
                if versioned_package(command, package) {
                    return None;
                }
                let through_sudo = error.contains(&format!("sudo: {}: command not found", command));
                if through_sudo && !self.base_packages.contains(package) {
                    return diagnosis(
                        "sudo-path",
                        &format!("sudo uses its own PATH. If {} works without sudo, run it by its full path; otherwise install the package {}.", command, package),
                        vec![format!("sudo \"$(command -v {})\"", command), format!("sudo apt install {}", package)],
                    );
                }
                if !through_sudo && self.sbin_commands.contains(command) {
                    return diagnosis("admin-command", &format!("{} is an administrator command and is only on root's PATH.", command), vec![format!("sudo {}", command)]);
                }
                if self.base_packages.contains(package) {
                    return hint(
                        "broken-path",
                        &format!("{} is part of the base system, so your PATH is probably broken.", command),
                        vec!["export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".to_string()],
                    );
                }
                return diagnosis("command-not-installed", &format!("{} is provided by the package {}.", command, package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if let Some(caps) = found(r"error while loading shared libraries: (lib[\w+.-]+?\.so)(?:\.([\d.]+))?: cannot open shared object", error) {
            let version = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let file = if version.is_empty() { caps[1].to_string() } else { format!("{}.{}", &caps[1], version) };
            if let Some(package) = self.files().library(&file).or_else(|| self.library_package(&caps[1], version)) {
                if self.base_packages.contains(&package) {
                    let mut result = diagnosis(
                        "library-32-bit",
                        "This library is part of the base system, so the program is probably 32-bit.",
                        vec!["sudo dpkg --add-architecture i386".to_string(), "sudo apt update".to_string(), format!("sudo apt install {}:i386", package)],
                    );
                    if let Some(found) = result.as_mut() {
                        found.confident = false;
                    }
                    return result;
                }
                return diagnosis("missing-library", &format!("The library {} is missing.", &caps[1]), vec![format!("sudo apt install {}", package)]);
            }
        }

        let header_pattern = regex(r"([\w/.+-]+\.h)(?::? No such file| not found)");
        for caps in header_pattern.captures_iter(error) {
            let full = caps[1].to_string();
            let header = full.rsplit('/').next().unwrap_or(&full).to_string();
            if let Some(package) = self.headers.get(full.as_str()).or(self.headers.get(header.as_str())) {
                return diagnosis("missing-header", &format!("{} comes from the package {}.", full, package), vec![format!("sudo apt install {}", package)]);
            }
            if let Some(package) = self.files().header(&full) {
                return diagnosis("missing-header", &format!("{} comes from the package {}.", full, package), vec![format!("sudo apt install {}", package)]);
            }
            let stem = header.trim_end_matches(".h").to_lowercase();
            for candidate in [format!("lib{}-dev", stem), format!("{}-dev", stem)] {
                if self.packages.contains_key(&candidate) {
                    let mut commands = vec![format!("sudo apt install {}", candidate)];
                    let mut explanation = format!("{} usually comes from the package {}.", header, candidate);
                    if stem == "hdf5" {
                        explanation.push_str(" Ubuntu installs it in /usr/include/hdf5/serial, so add that folder to the include path.");
                        commands.push("<your compile command> -I/usr/include/hdf5/serial".to_string());
                    }
                    return diagnosis("missing-header", &explanation, commands);
                }
            }
        }

        if let Some(caps) = found(r"Package '?([\w.+-]+)'?,? (?:was not found in the pkg-config search path|required by '[^']*', not found)|No package '([\w.+-]+)' found|(?m)^(?:ERROR: )?([\w.+-]+) (?:>= [\d.]+ )?not found using pkg-config", error) {
            let name = caps.get(1).or(caps.get(2)).or(caps.get(3)).unwrap().as_str().to_string();
            if let Some(package) = self.files().pkgconfig(&name) {
                return diagnosis("pkgconfig-missing", &format!("The build needs {} (found through pkg-config), which comes from the package {}.", name, package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if let Some(caps) = found(r"Could NOT find ([\w+-]+)|(?m)^\s*([A-Za-z][\w+-]*) \(missing: [A-Z_ ]+\)|Could not find a package configuration file provided by \x22([\w+-]+)\x22|By not providing \x22Find([\w+-]+)\.cmake\x22", error) {
            let name = caps.get(1).or(caps.get(2)).or(caps.get(3)).or(caps.get(4)).unwrap().as_str().to_string();
            let lower = name.to_lowercase();
            let package = CMAKE_MODULES.iter().find(|(module, _)| *module == lower).map(|(_, package)| package.to_string()).or_else(|| self.files().cmake(&name));
            if let Some(package) = package {
                return diagnosis("cmake-package-missing", &format!("CMake cannot find {}; it comes from the package {}. Delete the build folder's CMakeCache.txt before running cmake again.", name, package), vec![format!("sudo apt install {}", package), "rm -f CMakeCache.txt".to_string()]);
            }
        }

        if let Some(caps) = found(r"Offending (?:\w+ )?key (?:for IP )?in ([^\s:]+):(\d+)", error) {
            let host = found(r"Host key for ([^\s]+) has changed|(?:ECDSA|RSA|ED25519|DSA) host key for ([^\s]+) has changed", error).map(|c| c.get(1).or(c.get(2)).unwrap().as_str().trim_matches(&['\x27', '"'][..]).to_string());
            let command = match host {
                Some(host) => format!("ssh-keygen -f \x22{}\x22 -R \x22{}\x22", &caps[1], host),
                None => format!("sed -i '{}d' {}", &caps[2], &caps[1]),
            };
            return diagnosis(
                "ssh-host-key-changed",
                "The server's identity key changed since your last connection, usually because it was reinstalled. If you expected that, delete the old key; if not, someone may be intercepting the connection.",
                vec![command],
            );
        }

        if found(r"no default secret key|signing failed: No secret key|clear-?sign failed: No secret key", error).is_some() {
            return diagnosis("gpg-no-key", "You have no GPG key to sign with yet. Create one first, then sign again.", vec!["gpg --full-generate-key".to_string()]);
        }

        if let Some(caps) = found(r"Unable to parse package file (/var/lib/dpkg/status)|parsing file '(/var/lib/dpkg/status)' near line", error) {
            let _ = caps;
            return diagnosis(
                "dpkg-status-corrupt",
                "dpkg's list of installed packages is damaged. Restore the copy dpkg saved before its last change.",
                vec!["sudo cp /var/lib/dpkg/status /var/lib/dpkg/status.broken".to_string(), "sudo cp /var/lib/dpkg/status-old /var/lib/dpkg/status".to_string(), "sudo apt update".to_string()],
            );
        }

        if let Some(caps) = found(r"cannot create directory [‘'`\x22]?([^’'`\x22\n]+)[’'`\x22]?: File exists", error) {
            let name = caps[1].to_string();
            let hidden = name.rsplit('/').next().map(|n| n.starts_with('.')).unwrap_or(false);
            let extra = if hidden { " Its name starts with a dot, so it is hidden: ls shows it only with -a." } else { "" };
            return diagnosis("already-exists", &format!("{} already exists, so there is nothing to create.{}", name, extra), vec![format!("ls -la {}", name)]);
        }

        if let Some(caps) = found(r"cannot operate on dangling symlink [‘'`\x22]?([^’'`\x22\n]+)", error) {
            return hint("dangling-symlink", &format!("{} is a link to a file that no longer exists. Point it at the right file, or delete the link.", &caps[1]), vec![format!("ls -l {}", &caps[1])]);
        }

        if let Some(caps) = found(r"umount: ([^\s:]+): (?:target is busy|device is busy)", error) {
            return hint("umount-busy", &format!("A program is still using {} (an open file, or a terminal whose current folder is inside it). Close it, then unmount again.", &caps[1]), vec![format!("sudo fuser -vm {}", &caps[1])]);
        }

        if let Some(caps) = found(r"cannot create ([^\s:]+/): Is a directory", error) {
            return hint("redirect-to-folder", &format!("{} is a folder; give a file name after > instead.", &caps[1]), vec![format!("<your command> > {}<file name>", &caps[1])]);
        }

        if found(r"(?:bash|sh): (?:line \d+: )?activate: No such file or directory", error).is_some() {
            return diagnosis("conda-activate", "Newer conda versions activate environments with conda activate, not source activate.", vec!["conda activate <environment>".to_string()]);
        }

        if let Some(caps) = found(r"fatal: destination path '([^']+)' already exists and is not an empty directory", error) {
            return hint("clone-folder-exists", &format!("The folder {} already exists. If it is an earlier clone, update it with git pull inside it; otherwise clone into a new name.", &caps[1]), vec![format!("git clone <url> {}-new", &caps[1])]);
        }

        if found(r"cannot find -l(?:cv|cvaux|highgui|cxcore|ml)\b", error).is_some() {
            return diagnosis(
                "old-opencv-names",
                "The program uses OpenCV's old library names (cv, cvaux, highgui), which current OpenCV no longer has. Install OpenCV and let pkg-config give the current names.",
                vec!["sudo apt install libopencv-dev".to_string(), "pkg-config --libs opencv4".to_string()],
            );
        }

        if let Some(caps) = found(r"cannot find -l([\w+.-]+)", error) {
            let library = caps[1].to_string();
            if library == "gcc" || library == "gcc_s" || library == "stdc++" {
                return diagnosis("missing-multilib", "32-bit build libraries are missing.", vec!["sudo apt install gcc-multilib g++-multilib".to_string()]);
            }
            let package = format!("lib{}-dev", library.to_lowercase());
            if self.packages.contains_key(&package) {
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
            if self.packages.contains_key(&package) {
                return diagnosis("missing-python-module", &format!("The module {} comes from the package {}.", module, package), vec![format!("sudo apt install {}", package)]);
            }
        }

        if found(r"Class ['\x22]?(?i:mysqli)['\x22]? not found", error).is_some() {
            return diagnosis("php-mysql-missing", "PHP's MySQL extension is not installed.", vec!["sudo apt install php-mysql".to_string(), "sudo systemctl restart apache2".to_string()]);
        }

        if let Some(caps) = found(r"Class ['\x22]?([A-Za-z]+)['\x22]? not found", error) {
            let extension = caps[1].to_lowercase();
            let package = format!("php-{}", extension);
            if self.packages.contains_key(&package) {
                return diagnosis("php-extension-missing", &format!("The PHP extension {} is not installed.", extension), vec![format!("sudo apt install {}", package)]);
            }
        }

        if found(r"unable to stat /etc/sudoers|/etc/sudoers: No such file", error).is_some() {
            return diagnosis(
                "sudoers-missing",
                "The /etc/sudoers file is missing. pkexec still works and can restore it (replace the backup name if yours differs).",
                vec!["pkexec mv /etc/sudoers.bak /etc/sudoers".to_string()],
            );
        }

        if let Some(caps) = found(r"(?:Syntax error|syntax error)[^\n]*?(/etc/apt/apt\.conf[\w./-]*)", error) {
            return diagnosis("apt-config-syntax", &format!("{} contains a syntax error.", &caps[1]), vec![format!("sudo nano {}", &caps[1])]);
        }
        if found(r"Waited for /usr/sbin/dpkg-preconfigure", error).is_some() {
            return diagnosis("apt-config-syntax", "An apt setting that runs dpkg-preconfigure has a syntax error.", vec!["grep -rn dpkg-preconfigure /etc/apt/apt.conf /etc/apt/apt.conf.d/".to_string()]);
        }

        if found(r"externally-managed-environment", error).is_some() {
            return diagnosis("pip-externally-managed", "Install Python packages in a virtual environment.", vec!["python3 -m venv .venv".to_string(), "source .venv/bin/activate".to_string(), "pip install <package>".to_string()]);
        }

        if let Some(caps) = found(r"sudo: unable to resolve host ([\w.-]+)", error) {
            let _ = caps;
            if error.contains("timed out") {
                return hint("hostname-lookup-slow", "sudo cannot look up your hostname; check /etc/hosts and your DNS settings.", vec!["cat /etc/hosts".to_string(), "hostname".to_string()]);
            }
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
            let stuck = found(r"(?i)held broken packages|unable to correct|correcting dependencies\.\.\. failed|pkgProblemResolver", error).is_some();
            if suggested && !stuck {
                return diagnosis("broken-dependencies", "Some packages have unmet dependencies.", vec!["sudo apt update".to_string(), "sudo apt --fix-broken install".to_string()]);
            }
            let mut result = diagnosis(
                "conflicting-packages",
                "apt cannot resolve these dependencies itself, often because of a PPA or a manually installed .deb. aptitude can suggest a solution.",
                vec!["sudo apt install aptitude".to_string(), "sudo aptitude install <package>".to_string()],
            );
            if let Some(found) = result.as_mut() {
                found.confident = false;
            }
            return result;
        }

        if found(r"Metadata kept in Windows cache, refused to mount", error).is_some() {
            let device = found(r"(/dev/[\w]+)", error).map(|c| c[1].to_string()).unwrap_or("/dev/<partition>".to_string());
            return diagnosis("windows-fast-startup", "Windows did not shut down fully (Fast Startup or hibernation). Disable Fast Startup in Windows, or clear the flag.", vec![format!("sudo ntfsfix -d {}", device)]);
        }

        if let Some(caps) = found(r"(?:archive|security|[a-z]{2}\.archive)\.ubuntu\.com/ubuntu/?\s*(?:dists/)?([a-z]+)[-/ ][^\n]*?404\s+Not Found", error) {
            if MOVED_RELEASES.contains(&&caps[1]) {
                return diagnosis(
                    "end-of-life-release",
                    &format!("Ubuntu {} is no longer supported; its packages moved to old-releases.ubuntu.com. Upgrading is better long term.", &caps[1]),
                    vec![
                        "sudo sed -i -E 's/([a-z]{2}\\.)?(archive|security)\\.ubuntu\\.com/old-releases.ubuntu.com/g' /etc/apt/sources.list".to_string(),
                        "sudo apt update".to_string(),
                    ],
                );
            }
        }

        let network_problem = found(r"(?i)could not resolve|connection failed|temporary failure|remote end closed|connection timed out|unable to connect|network is unreachable|403\s+Forbidden", error).is_some();
        if found(r"ubuntu\.com/ubuntu/pool/\S+\.deb\s+404\s+Not Found|404\s+Not Found[^\n]*Unable to fetch some archives|Unable to fetch some archives[^\n]*404", error).is_some() && !error.contains("ppa.launchpad") && !network_problem {
            return diagnosis("outdated-lists", "The package lists are older than the mirror; refresh them and retry.", vec!["sudo apt update".to_string(), "sudo apt upgrade".to_string()]);
        }

        if found(r"ERROR 1698|ERROR 1045|HY000/1698|HY000/1045|\b1698 - ", error).is_some() && !error.contains("debian-sys-maint") && found(r"Access denied for user '?root'?@'?localhost'?", error).is_some() && !error.contains("127.0.0.1") && !error.contains("Your connection failed") && !error.contains("postrotate") && !error.contains("mysqladmin") {
            return diagnosis("mysql-root-socket", "On Ubuntu, MySQL's root user logs in through sudo, not a password.", vec!["sudo mysql".to_string()]);
        }

        if found(r"(?i)problem with MergeList|could not parse package list|package lists or status file could not be parsed", error).is_some() {
            if error.contains("/var/lib/dpkg/status") {
                return hint("corrupt-dpkg-status", "The dpkg status file is damaged; restore it from the automatic backup.", vec!["sudo cp /var/lib/dpkg/status-old /var/lib/dpkg/status".to_string(), "sudo apt update".to_string()]);
            }
            if error.contains("Unable to write") {
                return hint("apt-cannot-write", "apt cannot write its files; run it with sudo and check that the disk is not full or read-only.", vec!["df -h".to_string()]);
            }
            return diagnosis("corrupt-lists", "The downloaded package lists are damaged.", vec!["sudo rm -rf /var/lib/apt/lists/*".to_string(), "sudo apt update".to_string()]);
        }

        if found(r"Bad return status for module build on kernel", error).is_some() {
            return hint("dkms-build-failed", "A driver module failed to build, usually because the kernel headers are missing or the driver is too old for this kernel.", vec!["sudo apt install linux-headers-$(uname -r)".to_string(), "sudo dkms autoinstall".to_string()]);
        }

        if found(r"Permission denied \(publickey", error).is_some() {
            return hint("ssh-key-rejected", "The server did not accept your SSH key. Check which key is offered and that it is in the server's authorized_keys.", vec!["ssh -v <user>@<host>".to_string(), "ssh-copy-id <user>@<host>".to_string()]);
        }

        if found(r"(?i)read-only file system", error).is_some() {
            return hint("read-only-filesystem", "The disk was remounted read-only, usually after file system errors. Check it from a live USB.", vec!["sudo fsck -f /dev/<partition>".to_string()]);
        }

        if let Some(caps) = found(r"error processing package ([\w.+-]+) \([^)]*\):\s*(?:installed [\w.+-]+ package |subprocess installed )?(?:post|pre)-(?:installation|removal) script", error) {
            let package = caps[1].to_string();
            return hint(
                "package-script-failed",
                &format!("The setup script of {} failed; the lines just above this message give the reason. Fix that cause and run sudo dpkg --configure -a, or, if you do not need {}, remove it.", package, package),
                vec![format!("sudo apt purge {}", package)],
            );
        }

        if found(r"(?i)errors were encountered while processing|post-installation script returned error", error).is_some() {
            return hint("package-script-failed", "A package's install script failed. The lines just above this one name the real cause.", vec!["sudo dpkg --configure -a".to_string()]);
        }

        if locale_hint.is_some() {
            return locale_hint;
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
        command_packages.insert("fdisk".to_string(), "fdisk".to_string());
        command_packages.insert("nano".to_string(), "nano".to_string());
        let packages = ["htop", "net-tools", "python3-yaml", "libssl-dev", "libfoo3", "vlc", "fdisk", "nano"].iter().map(|p| (p.to_string(), "main".to_string())).collect();
        let mut packages: HashMap<String, String> = packages;
        packages.insert("wine".to_string(), "universe".to_string());
        let base_packages = ["nano", "fdisk"].iter().map(|p| p.to_string()).collect();
        let sbin_commands = ["fdisk"].iter().map(|p| p.to_string()).collect();
        Knowledge { command_packages, packages, base_packages, sbin_commands, headers: HEADERS.iter().cloned().collect(), modules: MODULES.iter().cloned().collect(), data_folder: "/nonexistent".to_string(), files: OnceLock::new() }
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
        assert_eq!(rule("W: GPG error: https://packages.microsoft.com/repos/vscode stable InRelease: NO_PUBKEY EB3E94ADBE1229CF"), "missing-vendor-key");
        assert_eq!(rule("W: GPG error: http://repository.spotify.com stable InRelease: NO_PUBKEY 13B00F1FD2C19886"), "missing-third-party-key");
        assert_eq!(rule("W: GPG error: http://ppa.launchpad.net trusty Release: NO_PUBKEY 78414460095F1873"), "missing-key");
        assert_eq!(rule("E: Could not get lock /var/lib/dpkg/lock-frontend - open (11: Resource temporarily unavailable)"), "dpkg-lock");
        assert_eq!(rule("E: Could not open lock file /var/lib/dpkg/lock-frontend - open (13: Permission denied)"), "apt-needs-sudo");
        assert_eq!(rule("daily.sh: 2: daily.sh: Syntax error: \"(\" unexpected (expecting \"fi\")"), "bash-script-run-with-sh");
        assert_eq!(rule("bash: ./run.sh: Permission denied"), "script-not-executable");
        assert_eq!(rule("ModuleNotFoundError: No module named 'yaml'"), "missing-python-module");
        assert_eq!(rule("fatal error: openssl/ssl.h: No such file or directory"), "missing-header");
        assert_eq!(rule("error while loading shared libraries: libfoo.so.3: cannot open shared object file"), "missing-library");
        assert_eq!(rule("Segmentation fault (core dumped)"), "none");
        assert_eq!(rule("bash: fdisk: command not found"), "admin-command");
        assert_eq!(rule("bash: nano: command not found"), "broken-path");
        assert_eq!(rule("-bash: apt-get: command not found"), "not-debian");
        assert_eq!(rule("perl: warning: Setting locale failed. locale: Cannot set LC_CTYPE to default locale: No such file or directory"), "missing-locale");
        assert!(knowledge().diagnose("perl: warning: Setting locale failed. E: dpkg was interrupted, you must manually run 'sudo dpkg --configure -a'").map(|d| d.rule == "dpkg-interrupted").unwrap_or(false));
        assert_eq!(rule("mysqldump: Got error: 1044: Access denied for user 'root'@'localhost' to database 'x'"), "none");
        assert_eq!(rule("ERROR 1698 (28000): Access denied for user 'root'@'localhost'"), "mysql-root-socket");
        assert_eq!(rule("sudo: htop: command not found"), "sudo-path");
        assert_eq!(rule("kdesudo: command not found"), "none");
        assert_eq!(rule("bash: sudo: command not found E: Could not open lock file /var/lib/dpkg/lock - open (13: Permission denied)"), "sudo-not-installed");
        assert_eq!(rule("W: GPG error: ... EXPKEYSIG ED444FF07D8D0BF6 Kali"), "expired-key");
        assert_eq!(rule("The following packages have unmet dependencies: E: Unable to correct problems, you have held broken packages."), "conflicting-packages");
        assert_eq!(rule("E: Unmet dependencies. Try 'apt --fix-broken install' with no packages"), "broken-dependencies");
    }

    #[test]
    fn fills_in_names() {
        let d = knowledge().diagnose("ifconfig: command not found").unwrap();
        assert_eq!(d.commands, vec!["sudo apt install net-tools"]);
        let d = knowledge().diagnose("E: Package 'wine' has no installation candidate").unwrap();
        assert_eq!(d.commands, vec!["sudo add-apt-repository universe", "sudo apt update", "sudo apt install wine"]);
        let d = knowledge().diagnose("E: Unable to locate package VLC").unwrap();
        assert_eq!(d.commands, vec!["sudo apt install vlc"]);
        let d = knowledge().diagnose("W: GPG error: NO_PUBKEY 7ea0a9c3f273fcd8").unwrap();
        assert!(d.commands[0].ends_with("7EA0A9C3F273FCD8"));
    }

    #[test]
    fn new_static_rules() {
        let mut k = knowledge();
        k.command_packages.insert("node".to_string(), "nodejs".to_string());
        k.command_packages.insert("zramswap".to_string(), "zram-tools".to_string());
        for p in ["python3-tabulate", "libgl-dev", "php-pgsql", "build-essential", "zram-tools", "mingw-w64", "gawk"] {
            k.packages.insert(p.to_string(), "main".to_string());
        }
        let rule = |e: &str| k.diagnose(e).map(|d| (d.rule, d.commands.join(" ; "))).unwrap_or(("none".to_string(), String::new()));
        assert_eq!(rule("bash: line 1: @reboot: command not found").0, "crontab-line");
        assert_eq!(rule("/usr/bin/env: \u{2018}node\u{2019}: No such file or directory").1, "sudo apt install nodejs");
        assert_eq!(rule("E: Unable to locate package python-tabulate").1, "sudo apt install python3-tabulate");
        assert_eq!(rule("/usr/bin/ld: cannot find -lGL: No such file or directory").1, "sudo apt install libgl-dev");
        assert_eq!(rule("make: gcc: No such file or directory").1, "sudo apt install build-essential");
        assert_eq!(rule("PHP Fatal error:  Uncaught Error: Call to undefined function pg_escape_string() in x").0, "php-extension-missing");
        assert_eq!(rule("dpkg: dependency problems prevent configuration of demo-tool:\nErrors were encountered while processing:").1, "sudo apt -f install");
        assert_eq!(rule("Package awk is a virtual package provided by:\n  gawk 1:5.2.1\n  mawk 1.3.4\n\nE: Package 'awk' has no installation candidate").1, "sudo apt install gawk");
        assert_eq!(rule("Package awk is a virtual package provided by:\n  gawk:i386 1:5.2.1\n  gawk 1:5.2.1\n  mawk 1.3.4\n\nE: Package 'awk' has no installation candidate").1, "sudo apt install gawk");
        assert_eq!(rule("E: Package 'wine32' has no installation candidate").0, "wine32-needs-i386");
        assert_eq!(rule("sudo: error in /etc/sudo.conf, line 132 while loading plugin").1, "pkexec sed -i '132s/^/# /' /etc/sudo.conf");
        assert!(rule("E: Unable to locate package zramswap-enabler").0 == "package-unknown");
        assert!(k.diagnose("E: Unable to locate package mingw32").unwrap().explanation.contains("mingw-w64"));
        let locale = k.diagnose("LC_ALL=zh_CN.UTF-8\nlocale: Cannot set LC_CTYPE to default locale: No such file or directory").unwrap();
        assert!(locale.commands[0].contains("zh_CN.UTF-8"));
    }

    #[test]
    fn newer_static_rules() {
        assert_eq!(rule("dpkg: error: requested operation requires superuser privilege"), "needs-sudo");
        assert_eq!(rule("dpkg: error processing package demo (--configure):\n installed demo package post-installation script subprocess returned error exit status 1"), "package-script-failed");
        assert_eq!(rule("Offending ECDSA key in /home/u/.ssh/known_hosts:3\nHost key for 10.0.0.2 has changed and you have requested strict checking."), "ssh-host-key-changed");
        assert_eq!(rule("-- Could NOT find ZLIB (missing: ZLIB_LIBRARY ZLIB_INCLUDE_DIR)"), "cmake-package-missing");
        assert_eq!(rule("gpg: no default secret key: No secret key"), "gpg-no-key");
        assert_eq!(rule("mkdir: cannot create directory ‘.ssh’: File exists"), "already-exists");
        assert_eq!(rule("E: Unable to parse package file /var/lib/dpkg/status (1)"), "dpkg-status-corrupt");
        assert_eq!(rule("umount: /mnt/usb: target is busy."), "umount-busy");
        assert!(versioned_package("python", "python3.12"));
        assert!(!versioned_package("xsetroot", "x11-xserver-utils"));
        assert_eq!(not_found_command("/tmp/xs: line 2: xsetroot: command not found").as_deref(), Some("xsetroot"));
        assert_eq!(not_found_command("/tmp/Xvnc-session: 2: vncconfig: not found").as_deref(), Some("vncconfig"));
    }
}
