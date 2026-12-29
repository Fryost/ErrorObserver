use flate2::read::GzDecoder;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;

const MAX_OPTIONS: usize = 4;
const MAX_LENGTH: usize = 110;
const WRAPPERS: [&str; 4] = ["sudo", "env", "nohup", "time"];

pub struct Manual {
    pages: HashMap<String, Vec<String>>,
}

fn words_of(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.push(c),
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c.is_whitespace() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            None => current.push(c),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn program_and_options(command: &str) -> Vec<(String, Vec<String>)> {
    let mut found = Vec::new();
    for part in command.split(|c| c == '|' || c == ';').flat_map(|p| p.split("&&")) {
        let words = words_of(part);
        let mut position = 0;
        while position < words.len() && (WRAPPERS.contains(&words[position].as_str()) || words[position].contains('=')) {
            position += 1;
        }
        if position >= words.len() || words[position].starts_with('<') {
            continue;
        }
        let program = words[position].rsplit('/').next().unwrap_or("").to_string();
        let options: Vec<String> = words[position + 1..]
            .iter()
            .filter(|w| w.starts_with('-') && w.len() > 1 && !w[1..].chars().all(|c| c.is_ascii_digit()))
            .cloned()
            .collect();
        if !options.is_empty() {
            found.push((program, options));
        }
    }
    found
}

fn first_sentence(text: &str) -> String {
    let end = text.find(". ").map(|i| i + 1).unwrap_or(text.len());
    let mut sentence = text[..end].to_string();
    if sentence.chars().count() > MAX_LENGTH {
        sentence = sentence.chars().take(MAX_LENGTH).collect::<String>();
        if let Some(space) = sentence.rfind(' ') {
            sentence.truncate(space);
        }
        sentence.push_str(" ...");
    }
    sentence
}

impl Manual {
    pub fn load(file: &Path, commands: &[String]) -> Option<Manual> {
        let wanted: HashSet<String> = commands.iter().flat_map(|c| program_and_options(c)).map(|(program, _)| program).collect();
        let mut pages = HashMap::new();
        if wanted.is_empty() {
            return Some(Manual { pages });
        }
        let reader = BufReader::new(GzDecoder::new(std::fs::File::open(file).ok()?));
        for line in reader.lines() {
            let line = line.ok()?;
            let name_end = line.find("\", \"section\"").unwrap_or(0);
            let name = line.get(10..name_end).unwrap_or("");
            if !wanted.contains(name) {
                continue;
            }
            let entry: serde_json::Value = serde_json::from_str(&line).ok()?;
            let paragraphs = entry["paragraphs"].as_array()?.iter().filter_map(|p| p.as_str().map(|s| s.to_string())).collect();
            pages.insert(name.to_string(), paragraphs);
            if pages.len() == wanted.len() {
                break;
            }
        }
        Some(Manual { pages })
    }

    fn describe(&self, program: &str, option: &str) -> Option<String> {
        let paragraphs = self.pages.get(program)?;
        let name = option.split('=').next().unwrap_or(option);
        for paragraph in paragraphs {
            let head: String = paragraph.chars().take(80).collect();
            let listed = head.split(|c: char| c == ' ' || c == ',' || c == '[' || c == '=').take(6).any(|w| w == name);
            if listed {
                let text = paragraph.split_whitespace().skip_while(|w| w.starts_with('-') || w.ends_with(',') || w.chars().all(|c| c.is_ascii_uppercase() || c == '_')).collect::<Vec<&str>>().join(" ");
                if !text.is_empty() {
                    return Some(first_sentence(&text));
                }
            }
        }
        None
    }

    pub fn explain(&self, command: &str) -> Vec<String> {
        let mut lines = Vec::new();
        for (program, options) in program_and_options(command) {
            for option in options {
                let parts: Vec<String> = if !option.starts_with("--") && option.len() > 2 && option[1..].chars().all(|c| c.is_ascii_alphabetic()) && self.describe(&program, &option).is_none() {
                    option[1..].chars().map(|c| format!("-{}", c)).collect()
                } else {
                    vec![option.clone()]
                };
                for part in parts {
                    if let Some(text) = self.describe(&program, &part) {
                        lines.push(format!("{} {}: {}", program, part, text));
                    }
                    if lines.len() >= MAX_OPTIONS {
                        return lines;
                    }
                }
            }
        }
        lines
    }
}
