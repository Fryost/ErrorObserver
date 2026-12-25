use classifier::Classifier;
use consensus::Candidate;
use fixes::Rules;
use retriever::Retriever;
use safety::{Level, SafetyChecker, Verdict};
use translator::RetrievalTranslator;
use knowledge::Knowledge;

const CANDIDATES: usize = 30;
const MINIMUM_SIMILARITY: f64 = 0.35;
const SHOWN_SUGGESTIONS: usize = 5;
const MINIMUM_POSTS: usize = 2;
const MINIMUM_SHARE: f64 = 0.1;
const BASH_SUGGESTIONS: usize = 3;
const BASH_MINIMUM_SIMILARITY: f64 = 0.2;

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
            println!("Error: English-to-Bash data unavailable ({}). Run prepare_nl2bash.py.", error);
            std::process::exit(1);
        }
    }
}

fn python_program(root: &str) -> String {
    for candidate in [".venv/Scripts/python.exe", ".venv/bin/python"] {
        let path = format!("{}/{}", root, candidate);
        if std::path::Path::new(&path).exists() {
            return path;
        }
    }
    "python".to_string()
}

fn model_commands(root: &str, request: &str) -> Result<Vec<String>, String> {
    if !std::path::Path::new(&format!("{}/models/bash_model", root)).exists() {
        return Err("no trained model; run train_bash_model.py train".to_string());
    }
    let output = std::process::Command::new(python_program(root))
        .arg(format!("{}/train_bash_model.py", root))
        .arg("predict")
        .arg("--json")
        .arg(request)
        .current_dir(root)
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => return Err(format!("cannot start Python: {}", error)),
    };
    if !output.status.success() {
        return Err("model run failed".to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines().rev() {
        if line.trim_start().starts_with('[') {
            return match serde_json::from_str::<Vec<String>>(line) {
                Ok(commands) => Ok(commands),
                Err(error) => Err(format!("unreadable model output: {}", error)),
            };
        }
    }
    Err("no model output".to_string())
}

fn print_checked(safety: &SafetyChecker, command: &str) {
    let verdict = safety.check(command);
    if verdict.level == Level::Block {
        println!("  Hidden ({})", describe(&verdict));
    } else {
        println!("  $ {}   [{}]", command, describe(&verdict));
    }
}

fn run_bash(root: &str, request: &str) {
    let translator = load_translator(root);
    let safety = SafetyChecker::new();

    match model_commands(root, request) {
        Ok(commands) => {
            println!("Model commands (CodeT5):");
            println!();
            for command in &commands {
                print_checked(&safety, command);
            }
        }
        Err(error) => println!("Model unavailable ({}).", error),
    }

    let results = translator.suggest(request, BASH_SUGGESTIONS, BASH_MINIMUM_SIMILARITY);
    println!();
    if results.is_empty() {
        println!("No matching request found.");
        return;
    }
    println!("Commands from similar requests:");
    for result in &results {
        println!();
        print_checked(&safety, &result.command);
        let mut note = format!("Match: \"{}\" ({}%)", result.matched_request, (result.similarity * 100.0).round());
        if result.has_placeholder {
            note.push_str("; replace <...>");
        } else if result.adapted {
            note.push_str("; adapted");
        }
        println!("      {}", note);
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
    if args.len() >= 2 && args[1] == "--bash-evaluate" {
        run_bash_evaluation(&root);
        return;
    }
    if args.len() >= 3 && args[1] == "--bash" {
        run_bash(&root, &args[2..].join(" "));
        return;
    }
    let mut args = args;
    let mut excluded_post: Option<String> = None;
    let mut as_json = false;
    let mut show_all = false;
    loop {
        if args.len() >= 4 && args[1] == "--exclude-post" {
            excluded_post = Some(args[2].clone());
            args.drain(1..3);
        } else if args.len() >= 3 && args[1] == "--all" {
            show_all = true;
            args.remove(1);
        } else if args.len() >= 3 && args[1] == "--json" {
            as_json = true;
            args.remove(1);
        } else {
            break;
        }
    }
    if args.len() < 2 || args[1].starts_with("--") {
        println!("Usage: errorobserver \"<error message>\"");
        println!("       errorobserver --bash \"<request>\"");
        println!("       errorobserver --bash-evaluate");
        println!("       errorobserver --all \"<error message>\"");
        println!("       errorobserver --exclude-post <url> \"<error message>\"");
        std::process::exit(2);
    }
    let input = args[1..].join(" ");

    let classifier = match Classifier::load(&format!("{}/models/classifier.json", root)) {
        Ok(classifier) => classifier,
        Err(error) => {
            println!("Error: model unavailable ({}). Run train_classifier.py.", error);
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
    let diagnosis = knowledge.as_ref().and_then(|k| k.diagnose(&input));
    let rules = Rules::load_builtin();
    let safety = SafetyChecker::new();

    let prediction = classifier.predict(&input);
    let percent = (prediction.confidence * 100.0).round();
    println!("Category: {} ({}% confidence)", prediction.category, percent);
    if prediction.confidence < 0.5 {
        println!("Warning: low confidence; the error may be outside the known categories.");
    }

    let unknown = classifier.unknown_words(&input);
    if !unknown.is_empty() {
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
            for command in &found.commands {
                print_checked(&safety, command);
            }
        }
        Some(found) => {
            println!("No confident fix.");
            println!("Note: {}", found.explanation);
            println!();
            println!("Checks:");
            for command in &found.commands {
                print_checked(&safety, command);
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