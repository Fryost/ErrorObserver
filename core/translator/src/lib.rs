use regex::Regex;
use std::collections::HashMap;

pub trait Translator {
    fn translate(&self, request: &str) -> Option<String>;
}

pub struct Translation {
    pub command: String,
    pub original: String,
    pub matched_request: String,
    pub similarity: f64,
    pub adapted: bool,
    pub has_placeholder: bool,
}

pub struct Evaluation {
    pub total: usize,
    pub exact_first: usize,
    pub exact_top_three: usize,
    pub same_programs_first: usize,
}

struct Pair {
    request: String,
    command: String,
    vector: HashMap<usize, f64>,
}

pub struct RetrievalTranslator {
    vocabulary: HashMap<String, usize>,
    idf: Vec<f64>,
    pairs: Vec<Pair>,
    test: Vec<(String, String)>,
    word_pattern: Regex,
}

const NGRAM_MAX: usize = 2;

fn words_of(pattern: &Regex, text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut words = Vec::new();
    for found in pattern.find_iter(&lower) {
        words.push(found.as_str().to_string());
    }
    words
}

fn phrases_of(words: &Vec<String>) -> Vec<String> {
    let mut phrases = Vec::new();
    for size in 1..=NGRAM_MAX {
        if words.len() < size {
            break;
        }
        for start in 0..=(words.len() - size) {
            phrases.push(words[start..start + size].join(" "));
        }
    }
    phrases
}

fn cosine(a: &HashMap<usize, f64>, b: &HashMap<usize, f64>) -> f64 {
    let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let mut total = 0.0;
    for (index, value) in small {
        if let Some(other) = large.get(index) {
            total += value * other;
        }
    }
    total
}

fn numbers_of(text: &str) -> Vec<String> {
    let mut numbers = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            current.push(c);
        } else if !current.is_empty() {
            numbers.push(current.clone());
            current.clear();
        }
    }
    if !current.is_empty() {
        numbers.push(current);
    }
    numbers
}

fn replace_number(text: &str, old: &str, new: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let old_characters: Vec<char> = old.chars().collect();
    let mut result = String::new();
    let mut i = 0;
    while i < characters.len() {
        let end = i + old_characters.len();
        let fits = end <= characters.len() && characters[i..end] == old_characters[..];
        let start_ok = i == 0 || !characters[i - 1].is_ascii_alphanumeric();
        let end_ok = end >= characters.len() || !characters[end].is_ascii_alphanumeric();
        if fits && start_ok && end_ok {
            result.push_str(new);
            i = end;
        } else {
            result.push(characters[i]);
            i += 1;
        }
    }
    result
}

fn swap_numbers(command: &str, matched_request: &str, request: &str) -> String {
    let theirs = numbers_of(matched_request);
    let yours = numbers_of(request);
    if theirs.len() != yours.len() {
        return command.to_string();
    }
    let mut result = command.to_string();
    for k in 0..theirs.len() {
        if theirs[k] != yours[k] {
            result = replace_number(&result, &theirs[k], &format!("\u{0}{}", yours[k]));
        }
    }
    result.replace('\u{0}', "")
}

fn path_in_request(request: &str) -> Option<String> {
    for word in request.split_whitespace() {
        let word = word.trim_matches(|c| c == '"' || c == '\'' || c == ',' || c == '?');
        let word = word.trim_end_matches('.');
        if word.len() > 1 && (word.starts_with('/') || word.starts_with("~/")) {
            return Some(word.to_string());
        }
    }
    let lower = request.to_lowercase();
    if lower.contains("home folder") || lower.contains("home directory") || lower.contains("home dir") {
        return Some("~".to_string());
    }
    None
}

fn swap_path(command: &str, matched_request: &str, request: &str) -> String {
    let path = match path_in_request(request) {
        Some(path) => path,
        None => return command.to_string(),
    };
    if command.contains(&path) {
        return command.to_string();
    }
    let lower = matched_request.to_lowercase();
    let mut targets = Vec::new();
    if lower.contains("current directory") || lower.contains("current folder") || lower.contains("current dir") || lower.contains("this directory") {
        targets.push(".");
    }
    if lower.contains("home") {
        targets.push("~");
        targets.push("$HOME");
    }
    let mut parts: Vec<String> = command.split(' ').map(|part| part.to_string()).collect();
    for part in parts.iter_mut() {
        if targets.contains(&part.as_str()) {
            *part = path;
            return parts.join(" ");
        }
    }
    command.to_string()
}

fn normalize_command(command: &str) -> String {
    command.split_whitespace().collect::<Vec<&str>>().join(" ")
}

fn programs_of(command: &str) -> Vec<String> {
    let mut programs = Vec::new();
    for part in command.split(|c| c == '|' || c == ';' || c == '&') {
        if let Some(first) = part.split_whitespace().next() {
            programs.push(first.to_string());
        }
    }
    programs
}

impl RetrievalTranslator {
    pub fn load(path: &str) -> Result<RetrievalTranslator, String> {
        let mut reader = match csv::Reader::from_path(path) {
            Ok(reader) => reader,
            Err(error) => return Err(format!("{}: {}", path, error)),
        };
        let headers = match reader.headers() {
            Ok(headers) => headers.clone(),
            Err(error) => return Err(format!("{}: {}", path, error)),
        };
        let mut columns = HashMap::new();
        for name in ["request", "command", "split"] {
            match headers.iter().position(|header| header == name) {
                Some(index) => {
                    columns.insert(name, index);
                }
                None => return Err(format!("{}: no column called {}", path, name)),
            }
        }

        let mut train = Vec::new();
        let mut test = Vec::new();
        for record in reader.records().flatten() {
            let request = record[columns["request"]].to_string();
            let command = record[columns["command"]].to_string();
            if &record[columns["split"]] == "test" {
                test.push((request, command));
            } else {
                train.push((request, command));
            }
        }
        Ok(RetrievalTranslator::build(train, test))
    }

    fn build(train: Vec<(String, String)>, test: Vec<(String, String)>) -> RetrievalTranslator {
        let word_pattern = Regex::new(r"\b\w\w+\b").unwrap();

        let mut document_counts: HashMap<String, usize> = HashMap::new();
        for (request, _) in &train {
            let mut seen = Vec::new();
            for phrase in phrases_of(&words_of(&word_pattern, request)) {
                if !seen.contains(&phrase) {
                    seen.push(phrase);
                }
            }
            for phrase in seen {
                *document_counts.entry(phrase).or_insert(0) += 1;
            }
        }

        let mut vocabulary = HashMap::new();
        let mut idf = Vec::new();
        let documents = train.len() as f64;
        let mut names: Vec<&String> = document_counts.keys().collect();
        names.sort();
        for name in names {
            vocabulary.insert(name.clone(), idf.len());
            let count = document_counts[name] as f64;
            idf.push(f64::ln((1.0 + documents) / (1.0 + count)) + 1.0);
        }

        let mut translator = RetrievalTranslator { vocabulary, idf, pairs: Vec::new(), test, word_pattern };
        for (request, command) in train {
            let vector = translator.vectorize(&request);
            translator.pairs.push(Pair { request, command, vector });
        }
        translator
    }

    fn vectorize(&self, text: &str) -> HashMap<usize, f64> {
        let mut vector: HashMap<usize, f64> = HashMap::new();
        for phrase in phrases_of(&words_of(&self.word_pattern, text)) {
            if let Some(index) = self.vocabulary.get(&phrase) {
                *vector.entry(*index).or_insert(0.0) += 1.0;
            }
        }
        let mut sum_of_squares = 0.0;
        for (index, value) in vector.iter_mut() {
            *value = *value * self.idf[*index];
            sum_of_squares += *value * *value;
        }
        let length = f64::sqrt(sum_of_squares);
        if length > 0.0 {
            for value in vector.values_mut() {
                *value = *value / length;
            }
        }
        vector
    }

    pub fn suggest(&self, request: &str, count: usize, minimum: f64) -> Vec<Translation> {
        let query = self.vectorize(request);
        let mut scored = Vec::new();
        for i in 0..self.pairs.len() {
            let similarity = cosine(&query, &self.pairs[i].vector);
            if similarity >= minimum {
                scored.push((similarity, i));
            }
        }
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());

        let mut results: Vec<Translation> = Vec::new();
        for (similarity, i) in scored {
            if results.len() >= count {
                break;
            }
            let pair = &self.pairs[i];
            let differences = adapter::compare(&pair.request, request);
            let adapted = adapter::adapt(&pair.command, &differences);
            let command = swap_numbers(&adapted.command, &pair.request, request);
            let command = swap_path(&command, &pair.request, request);
            let normalized = normalize_command(&command);
            if results.iter().any(|result| normalize_command(&result.command) == normalized) {
                continue;
            }
            results.push(Translation {
                adapted: command != pair.command,
                original: pair.command.clone(),
                command,
                matched_request: pair.request.clone(),
                similarity,
                has_placeholder: adapted.has_placeholder,
            });
        }
        results
    }

    pub fn evaluate(&self) -> Evaluation {
        let mut evaluation = Evaluation { total: 0, exact_first: 0, exact_top_three: 0, same_programs_first: 0 };
        for (request, command) in &self.test {
            evaluation.total += 1;
            let expected = normalize_command(command);
            let results = self.suggest(request, 3, 0.0);
            for k in 0..results.len() {
                if normalize_command(&results[k].command) == expected {
                    if k == 0 {
                        evaluation.exact_first += 1;
                    }
                    evaluation.exact_top_three += 1;
                    break;
                }
            }
            if let Some(first) = results.first() {
                if programs_of(&first.command) == programs_of(command) {
                    evaluation.same_programs_first += 1;
                }
            }
        }
        evaluation
    }
}

impl Translator for RetrievalTranslator {
    fn translate(&self, request: &str) -> Option<String> {
        let results = self.suggest(request, 1, 0.2);
        results.into_iter().next().map(|result| result.command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> RetrievalTranslator {
        let train = vec![
            ("Find all *.txt files under /home".to_string(), "find /home -name \"*.txt\"".to_string()),
            ("Show disk usage of each mounted file system".to_string(), "df -h".to_string()),
            ("Count the lines in notes.md".to_string(), "wc -l notes.md".to_string()),
        ];
        RetrievalTranslator::build(train, Vec::new())
    }

    #[test]
    fn finds_closest_request() {
        let results = small().suggest("show the disk usage", 1, 0.1);
        assert_eq!(results[0].command, "df -h");
    }

    #[test]
    fn adapts_names_from_request() {
        let results = small().suggest("Find all *.py files under /tmp", 1, 0.1);
        assert_eq!(results[0].command, "find /tmp -name \"*.py\"");
        assert!(results[0].adapted);
    }

    #[test]
    fn swaps_numbers() {
        assert_eq!(swap_numbers("find . -mtime +2 -delete", "older than 2 days", "older than 7 days"), "find . -mtime +7 -delete");
        assert_eq!(swap_numbers("head -n 10", "first 10 lines", "first 5 or 6 lines"), "head -n 10");
    }

    #[test]
    fn swaps_current_directory_for_path() {
        assert_eq!(swap_path("find . -name \"*.py\"", "Find all *.py files under current directory", "find py files under /home/rachel"), "find /home/rachel -name \"*.py\"");
        assert_eq!(swap_path("find . -size +100M", "Find big files under current directory", "find big files in my home folder"), "find ~ -size +100M");
        assert_eq!(swap_path("ls -la", "List all files", "list files in /tmp"), "ls -la");
    }

    #[test]
    fn nothing_when_unrelated() {
        let results = small().suggest("play some music", 1, 0.2);
        assert!(results.is_empty());
    }
}
