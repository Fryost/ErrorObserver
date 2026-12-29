mod explain;

use classifier::Classifier;
use consensus::Candidate;
use fixes::Rules;
use retriever::Retriever;
use safety::{Level, SafetyChecker, Verdict};
use translator::RetrievalTranslator;
use knowledge::Knowledge;
use regex::Regex;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

const CANDIDATES: usize = 30;
const MINIMUM_SIMILARITY: f64 = 0.35;
const SHOWN_SUGGESTIONS: usize = 5;
const MINIMUM_POSTS: usize = 2;
const MINIMUM_SHARE: f64 = 0.1;
const BASH_SUGGESTIONS: usize = 3;
const BASH_MINIMUM_SIMILARITY: f64 = 0.2;
const MAX_ERROR_LENGTH: usize = 500;
const PACKAGE_RELEASE: &str = "noble";
const ERROR_WORDS: &str = r"(?i)error|failed|failure|cannot|can't|unable to|not found|no such file|denied|segmentation fault|unmet dependencies|broken packages|E: |fatal|exception|traceback|refused|timed out|no space left";

fn is_root(folder: &Path) -> bool {
    folder.join("models").join("classifier.json").exists()
}

fn find_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(home) = std::env::var("ERROROBSERVER_HOME") {
        candidates.push(PathBuf::from(home));
    }
    if let Ok(program) = std::env::current_exe() {
        let mut folder = program.parent().map(|p| p.to_path_buf());
        for _ in 0..4 {
            match folder {
                Some(path) => {
                    candidates.push(path.clone());
                    candidates.push(path.join("share").join("errorobserver"));
                    folder = path.parent().map(|p| p.to_path_buf());
                }
                None => break,
            }
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(".."));
    candidates.push(PathBuf::from("/usr/local/share/errorobserver"));
    candidates.push(PathBuf::from("/usr/share/errorobserver"));
    for candidate in candidates {
        if is_root(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn read_input(words: &[String]) -> String {
    let piped = words.is_empty() || (words.len() == 1 && words[0] == "-");
    if piped && !std::io::stdin().is_terminal() {
        let mut text = String::new();
        if std::io::stdin().read_to_string(&mut text).is_ok() {
            return text;
        }
    }
    if piped {
        return String::new();
    }
    words.join(" ")
}

fn error_lines(text: &str) -> String {
    let pattern = Regex::new(ERROR_WORDS).unwrap();
    let mut kept: Vec<&str> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if pattern.is_match(line) && !kept.contains(&line) {
            kept.push(line);
        }
    }
    let joined = if kept.is_empty() { text.split_whitespace().collect::<Vec<_>>().join(" ") } else { kept.join(" ") };
    let mut end = joined.len().min(MAX_ERROR_LENGTH);
    while !joined.is_char_boundary(end) {
        end -= 1;
    }
    joined[..end].to_string()
}

struct System {
    id: String,
    family: String,
    codename: String,
    name: String,
}

impl System {
    fn is_ubuntu(&self) -> bool {
        self.id == "ubuntu" || self.family.split_whitespace().any(|f| f == "ubuntu")
    }

    fn is_debian_family(&self) -> bool {
        self.id == "debian" || self.is_ubuntu() || self.family.split_whitespace().any(|f| f == "debian")
    }
}

fn this_system() -> Option<System> {
    let path = std::env::var("ERROROBSERVER_OS_RELEASE").unwrap_or("/etc/os-release".to_string());
    let text = std::fs::read_to_string(path).ok()?;
    let mut system = System { id: String::new(), family: String::new(), codename: String::new(), name: String::new() };
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim_matches('"').to_string();
            match key {
                "ID" => system.id = value,
                "ID_LIKE" => system.family = value,
                "UBUNTU_CODENAME" => system.codename = value,
                "VERSION_CODENAME" if system.codename.is_empty() => system.codename = value,
                "PRETTY_NAME" => system.name = value,
                _ => {}
            }
        }
    }
    Some(system)
}

fn release_note(system: &Option<System>, commands: &[String]) {
    let installs = commands.iter().any(|c| c.contains("apt install"));
    if let Some(system) = system {
        if installs && system.is_ubuntu() && !system.codename.is_empty() && system.codename != PACKAGE_RELEASE {
            println!();
            println!("Note: package names were checked against Ubuntu 24.04; this system is {}.", system.name);
        } else if installs && !system.is_ubuntu() {
            println!();
            println!("Note: package names were checked against Ubuntu 24.04; on {} a few names may differ.", system.name);
        }
    }
}

fn fit_to_system(system: &Option<System>, diagnosis: &mut Option<knowledge::Diagnosis>) {
    let system = match system {
        Some(system) => system,
        None => return,
    };
    if let Some(found) = diagnosis.as_mut() {
        if !system.is_debian_family() {
            found.confident = false;
            found.commands.clear();
            found.explanation = format!("{} (ErrorObserver's fixes are for Debian and Ubuntu; this system is {}.)", found.explanation, system.name);
        } else if !system.is_ubuntu() {
            found.commands.retain(|command| !command.starts_with("sudo add-apt-repository universe") && !command.starts_with("sudo add-apt-repository multiverse") && !command.starts_with("sudo add-apt-repository restricted"));
        }
    }
}

fn find_root_or_exit() -> String {
    match find_root() {
        Some(root) => root.to_string_lossy().to_string(),
        None => {
            eprintln!("Error: data folder not found (models/classifier.json). Set ERROROBSERVER_HOME to the ErrorObserver folder.");
            std::process::exit(1);
        }
    }
}

fn print_usage() {
    println!("ErrorObserver {}", env!("CARGO_PKG_VERSION"));
    println!();
    println!("Usage:");
    println!("  errorobserver \"<error message>\"        Diagnose an error message.");
    println!("  <command> 2>&1 | errorobserver           Diagnose the output of a command.");
    println!("  errorobserver --bash \"<request>\"        Translate an English request to Bash.");
    println!("  errorobserver --bash                     Translate requests interactively.");
    println!();
    println!("Options:");
    println!("  --all                 Also show unverified suggestions from similar posts.");
    println!("  --json                Print the diagnosis as JSON.");
    println!("  --no-checks           Do not inspect this system (read-only checks are on by default).");
    println!("  --exclude-post <url>  Ignore one post (for evaluation).");
    println!("  --bash-evaluate       Evaluate the retrieval translator.");
    println!("  --help, --version");
}

fn describe(verdict: &Verdict) -> String {
    match verdict.level {
        Level::Safe => "safe".to_string(),
        Level::Warn => format!("caution: {}", verdict.reason),
        Level::Block => format!("blocked: {}", verdict.reason),
    }
}

fn print_general_fixes(rules: &Rules, safety: &SafetyChecker, category: &str) {
    let fixes = rules.for_category(category);
    if fixes.is_empty() {
        println!("  No general fixes for {}.", category);
        return;
    }
    for fix in fixes {
        let verdict = safety.check(&fix.command);
        if verdict.level == Level::Block {
            continue;
        }
        println!("  $ {}   [{}]", fix.command, describe(&verdict));
        println!("      {}", fix.description);
    }
}

fn load_translator(root: &str) -> RetrievalTranslator {
    match RetrievalTranslator::load(&format!("{}/output/nl2bash.csv", root)) {
        Ok(translator) => translator,
        Err(error) => {
            eprintln!("Error: English-to-Bash data unavailable ({}). Run prepare_nl2bash.py.", error);
            std::process::exit(1);
        }
    }
}

fn python_program(root: &str) -> String {
    if let Ok(program) = std::env::var("ERROROBSERVER_PYTHON") {
        return program;
    }
    for candidate in [".venv/Scripts/python.exe", ".venv/bin/python"] {
        let path = format!("{}/{}", root, candidate);
        if Path::new(&path).exists() {
            return path;
        }
    }
    if cfg!(windows) { "python".to_string() } else { "python3".to_string() }
}

struct BashModel {
    child: std::process::Child,
    input: std::process::ChildStdin,
    output: std::io::BufReader<std::process::ChildStdout>,
}

struct Translation {
    commands: Vec<String>,
    level: String,
}

impl BashModel {
    fn start(root: &str) -> Result<BashModel, String> {
        if !Path::new(&format!("{}/models/bash_model", root)).exists() {
            return Err("no trained model in models/bash_model".to_string());
        }
        let mut child = std::process::Command::new(python_program(root))
            .arg(format!("{}/train_bash_model.py", root))
            .arg("serve")
            .current_dir(root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start Python: {}", error))?;
        let input = child.stdin.take().ok_or("no input pipe")?;
        let output = std::io::BufReader::new(child.stdout.take().ok_or("no output pipe")?);
        let mut model = BashModel { child, input, output };
        let ready = model.read_json()?;
        if ready.get("ready").is_none() {
            return Err("model did not start".to_string());
        }
        Ok(model)
    }

    fn read_json(&mut self) -> Result<serde_json::Value, String> {
        use std::io::BufRead;
        loop {
            let mut line = String::new();
            let read = self.output.read_line(&mut line).map_err(|error| error.to_string())?;
            if read == 0 {
                return Err("model stopped (check that the Python packages are installed)".to_string());
            }
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                return Ok(value);
            }
        }
    }

    fn translate(&mut self, request: &str) -> Result<Translation, String> {
        use std::io::Write;
        let line = request.replace(['\n', '\r'], " ");
        writeln!(self.input, "{}", line).map_err(|error| error.to_string())?;
        self.input.flush().map_err(|error| error.to_string())?;
        let value = self.read_json()?;
        if let Some(error) = value.get("error") {
            return Err(error.to_string());
        }
        let commands = value["commands"].as_array().map(|list| list.iter().filter_map(|c| c.as_str().map(|c| c.to_string())).collect()).unwrap_or_default();
        let level = value["level"].as_str().unwrap_or("none").to_string();
        Ok(Translation { commands, level })
    }
}

impl Drop for BashModel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn print_checked(safety: &SafetyChecker, command: &str) {
    let verdict = safety.check(command);
    if verdict.level == Level::Block {
        println!("  Hidden ({})", describe(&verdict));
    } else {
        println!("  $ {}   [{}]", command, describe(&verdict));
    }
}

fn print_examples(translator: &RetrievalTranslator, safety: &SafetyChecker, request: &str) {
    let results = translator.suggest(request, BASH_SUGGESTIONS, BASH_MINIMUM_SIMILARITY);
    if results.is_empty() {
        println!("No similar example found.");
        return;
    }
    println!("Similar examples from the training data:");
    for result in &results {
        println!();
        println!("  \"{}\" ({}% similar)", result.matched_request, (result.similarity * 100.0).round());
        print_checked(safety, &result.original);
    }
}

fn answer_request(model: &mut Option<BashModel>, translator: &RetrievalTranslator, safety: &SafetyChecker, request: &str) {
    let mut translation = None;
    if let Some(running) = model.as_mut() {
        match running.translate(request) {
            Ok(found) => translation = Some(found),
            Err(error) => {
                println!("Model error ({}).", error);
                *model = None;
            }
        }
    }
    let found = match translation {
        Some(found) => found,
        None => {
            print_examples(translator, safety, request);
            return;
        }
    };
    if found.level == "none" || found.commands.is_empty() {
        println!("No confident translation.");
        println!();
        print_examples(translator, safety, request);
        return;
    }
    let shown: Vec<&String> = found.commands.iter().filter(|c| safety.check(c).level != Level::Block).collect();
    if shown.is_empty() {
        println!("Refused: the request translates to a dangerous command.");
        return;
    }
    if found.level == "confident" {
        println!("Command:");
        print_checked(safety, shown[0]);
        if shown.len() > 1 {
            println!();
            println!("Alternatives:");
            for command in &shown[1..] {
                print_checked(safety, command);
            }
        }
        println!();
        println!("Review each command before running it.");
        return;
    }
    println!("Possible command (low confidence; check it carefully):");
    print_checked(safety, shown[0]);
    println!();
    print_examples(translator, safety, request);
}

fn run_bash(root: &str, request: &str) {
    let translator = load_translator(root);
    let safety = SafetyChecker::new();
    let interactive = request.trim().is_empty();
    if interactive {
        println!("Loading the translation model...");
    }
    let mut model = match BashModel::start(root) {
        Ok(model) => Some(model),
        Err(error) => {
            println!("Model unavailable ({}); showing similar examples only.", error);
            println!();
            None
        }
    };
    if !interactive {
        answer_request(&mut model, &translator, &safety, request);
        return;
    }
    println!("Type a request in English. An empty line quits.");
    loop {
        use std::io::Write;
        print!("> ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        println!();
        answer_request(&mut model, &translator, &safety, line.trim());
        println!();
    }
}

fn run_bash_evaluation(root: &str) {
    let translator = load_translator(root);
    let evaluation = translator.evaluate();
    let percent = |count: usize| (count as f64 * 1000.0 / evaluation.total as f64).round() / 10.0;
    println!("English-to-Bash evaluation ({} held-out requests):", evaluation.total);
    println!("  Exact match, rank 1:   {}%", percent(evaluation.exact_first));
    println!("  Exact match, top 3:    {}%", percent(evaluation.exact_top_three));
    println!("  Same programs, rank 1: {}%", percent(evaluation.same_programs_first));
}

#[cfg(unix)]
fn quit_quietly_on_closed_pipe() {
    unsafe extern "C" {
        fn signal(signal: i32, handler: usize) -> usize;
    }
    unsafe {
        signal(13, 0);
    }
}

#[cfg(not(unix))]
fn quit_quietly_on_closed_pipe() {}

fn main() {
    quit_quietly_on_closed_pipe();
    let mut excluded_post: Option<String> = None;
    let mut as_json = false;
    let mut show_all = false;
    let mut bash = false;
    let mut checks = true;
    let mut words: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                print_usage();
                return;
            }
            "--version" => {
                println!("errorobserver {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--all" => show_all = true,
            "--no-checks" => checks = false,
            "--json" => as_json = true,
            "--bash" => bash = true,
            "--exclude-post" => excluded_post = args.next(),
            "--bash-evaluate" => {
                let root = find_root_or_exit();
                run_bash_evaluation(&root);
                return;
            }
            _ => words.push(arg),
        }
    }

    let root = find_root_or_exit();
    if bash {
        run_bash(&root, &words.join(" "));
        return;
    }

    let full_input = read_input(&words);
    if full_input.trim().is_empty() {
        print_usage();
        std::process::exit(2);
    }
    let input = error_lines(&full_input);

    let classifier = match Classifier::load(&format!("{}/models/classifier.json", root)) {
        Ok(classifier) => classifier,
        Err(error) => {
            eprintln!("Error: classifier unavailable ({}). Run train_classifier.py.", error);
            std::process::exit(1);
        }
    };
    let retriever = match Retriever::load(&format!("{}/output/errors.csv", root), &classifier) {
        Ok(retriever) => Some(retriever),
        Err(error) => {
            println!("Warning: post search disabled ({}).", error);
            None
        }
    };
    let knowledge = match Knowledge::load(&format!("{}/data", root)) {
        Ok(knowledge) => Some(knowledge),
        Err(error) => {
            println!("Warning: knowledge base unavailable ({}).", error);
            None
        }
    };
    let system = this_system();
    let live = system::LiveSystem::new();
    let mut diagnosis = match &knowledge {
        Some(k) if checks && cfg!(unix) && system.is_some() => k.diagnose_with(&full_input, &live),
        Some(k) => k.diagnose(&full_input),
        None => None,
    };
    fit_to_system(&system, &mut diagnosis);
    let rules = Rules::load_builtin();
    let safety = SafetyChecker::new();

    let prediction = classifier.predict(&input);
    let percent = (prediction.confidence * 100.0).round();
    println!("Category: {} ({}% confidence)", prediction.category, percent);
    if prediction.confidence < 0.5 {
        println!("Warning: low confidence; the error may be outside the known categories.");
    }

    let unknown = classifier.unknown_words(&input);
    if show_all && !unknown.is_empty() {
        println!("Unknown terms (ignored): {}", unknown.join(", "));
    }

    let mut matches = Vec::new();
    if let Some(retriever) = &retriever {
        matches = retriever.search(&classifier, &input, CANDIDATES + 10, MINIMUM_SIMILARITY);
        if let Some(url) = &excluded_post {
            matches.retain(|found| &found.url != url);
        }
        matches.truncate(CANDIDATES);
    }

    let mut candidates = Vec::new();
    let mut hidden = 0;
    let mut safest_post: Option<String> = None;
    for found in &matches {
        let differences = adapter::compare(&found.error, &input);
        let mut post_is_safe = true;
        for command in &found.commands {
            let adapted = adapter::adapt(command, &differences);
            let original_blocked = safety.check(command).level == Level::Block;
            let adapted_blocked = safety.check(&adapted.command).level == Level::Block;
            if original_blocked || adapted_blocked {
                hidden += 1;
                post_is_safe = false;
                continue;
            }
            candidates.push(Candidate {
                command: adapted.command,
                adapted: adapted.changed,
                has_placeholder: adapted.has_placeholder,
                similarity: found.similarity,
                answer_score: found.answer_score,
                post: found.url.clone(),
            });
        }
        if post_is_safe && safest_post.is_none() {
            safest_post = Some(found.url.clone());
        }
    }

    let share_needed = (matches.len() as f64 * MINIMUM_SHARE).ceil() as usize;
    let mut needed = MINIMUM_POSTS;
    if share_needed > needed {
        needed = share_needed;
    }

    let ranked = consensus::rank(&candidates);
    let mut suggestions = Vec::new();
    for suggestion in ranked {
        if suggestion.posts.len() >= needed {
            suggestions.push(suggestion);
        }
    }
    let strong = !suggestions.is_empty();

    if as_json {
        let mut all = Vec::new();
        for suggestion in consensus::rank(&candidates) {
            all.push(serde_json::json!({
                "command": suggestion.command,
                "weight": suggestion.weight,
                "posts": suggestion.posts.len(),
                "adapted": suggestion.adapted,
                "has_placeholder": suggestion.has_placeholder,
                "level": format!("{:?}", safety.check(&suggestion.command).level),
            }));
        }
        let mut found = Vec::new();
        for m in &matches {
            found.push(serde_json::json!({"similarity": m.similarity, "url": m.url, "answer_score": m.answer_score, "commands": m.commands.len()}));
        }
        let rule = diagnosis.as_ref().map(|d| serde_json::json!({"rule": d.rule, "explanation": d.explanation, "commands": d.commands, "confident": d.confident}));
        let report = serde_json::json!({
            "rule": rule,
            "category": prediction.category,
            "confidence": prediction.confidence,
            "matches": found,
            "suggestions": all,
            "needed": needed,
        });
        println!("{}", report);
        return;
    }

    println!();
    match &diagnosis {
        Some(found) if found.confident => {
            println!("Diagnosis: {}", found.explanation);
            println!();
            println!("Fix:");
            let manual = explain::Manual::load(Path::new(&format!("{}/data/manual.jsonl.gz", root)), &found.commands);
            for command in &found.commands {
                print_checked(&safety, command);
                if let Some(manual) = &manual {
                    for line in manual.explain(command) {
                        println!("      {}", line);
                    }
                }
            }
            release_note(&system, &found.commands);
            println!();
            println!("Review each command before running it.");
        }
        Some(found) => {
            println!("No confident fix.");
            println!("Possible cause: {}", found.explanation);
            if !found.commands.is_empty() {
                println!();
                println!("To check first (not a fix):");
                for command in &found.commands {
                    print_checked(&safety, command);
                }
            }
        }
        None => println!("No confident fix."),
    }
    if !show_all {
        let mut listed = 0;
        for found in &matches {
            if listed == 0 {
                println!();
                println!("Similar posts:");
            }
            if listed >= 3 {
                break;
            }
            println!("  {} ({}% similar)", found.url, (found.similarity * 100.0).round());
            listed += 1;
        }
        if diagnosis.is_none() && matches.is_empty() {
            println!("Provide the exact error message.");
        }
        return;
    }

    println!();
    println!("Unverified suggestions from similar posts:");
    if matches.is_empty() {
        println!("No similar posts found.");
    } else if !strong {
        println!("No consensus among {} similar posts.", matches.len());
    } else {
        println!("Suggested fixes ({} similar posts):", matches.len());
        let mut shown = 0;
        for suggestion in &suggestions {
            if shown >= SHOWN_SUGGESTIONS {
                break;
            }
            let verdict = safety.check(&suggestion.command);
            println!();
            println!("  $ {}   [{}]", suggestion.command, describe(&verdict));

            let mut note = format!("Posts: {}", suggestion.posts.len());
            if suggestion.has_placeholder {
                note.push_str("; replace <...>");
            } else if suggestion.adapted {
                note.push_str("; adapted");
            }
            println!("      {}; source: {}", note, suggestion.posts[0]);
            shown += 1;
        }
    }
    if hidden > 0 {
        println!();
        println!("  Dangerous commands hidden: {}", hidden);
    }

    if !strong {
        println!();
        if prediction.confidence < 0.5 && matches.is_empty() {
            println!("Unrecognised error. Provide the exact error message.");
        } else {
            println!("General fixes ({}):", prediction.category);
            print_general_fixes(&rules, &safety, &prediction.category);
        }
        if let Some(url) = &safest_post {
            println!();
            println!("Closest post: {}", url);
        }
    }
}