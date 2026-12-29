use std::collections::HashMap;
use std::io::Read;

pub struct FileIndex {
    libraries: HashMap<String, String>,
    pkgconfig: HashMap<String, String>,
    cmake: HashMap<String, String>,
    headers: HashMap<String, Vec<(String, String)>>,
}

impl FileIndex {
    pub fn empty() -> FileIndex {
        FileIndex { libraries: HashMap::new(), pkgconfig: HashMap::new(), cmake: HashMap::new(), headers: HashMap::new() }
    }

    pub fn load(file: &str) -> FileIndex {
        let mut index = FileIndex::empty();
        let Ok(handle) = std::fs::File::open(file) else { return index };
        let mut text = String::new();
        if flate2::read::GzDecoder::new(handle).read_to_string(&mut text).is_err() {
            return index;
        }
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(kind), Some(key), Some(package)) = (parts.next(), parts.next(), parts.next()) else { continue };
            match kind {
                "lib" => {
                    index.libraries.insert(key.to_string(), package.to_string());
                }
                "pc" => {
                    index.pkgconfig.insert(key.to_string(), package.to_string());
                }
                "cmake" => {
                    index.cmake.insert(key.to_lowercase(), package.to_string());
                }
                "h" => {
                    let name = key.rsplit('/').next().unwrap_or(key).to_string();
                    index.headers.entry(name).or_default().push((key.to_string(), package.to_string()));
                }
                _ => {}
            }
        }
        index
    }

    pub fn library(&self, name: &str) -> Option<String> {
        self.libraries.get(name).cloned()
    }

    pub fn pkgconfig(&self, name: &str) -> Option<String> {
        self.pkgconfig.get(name).or_else(|| self.pkgconfig.get(&name.to_lowercase())).cloned()
    }

    pub fn cmake(&self, name: &str) -> Option<String> {
        self.cmake.get(&name.to_lowercase()).cloned()
    }

    pub fn header(&self, path: &str) -> Option<String> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let entries = self.headers.get(name)?;
        let suffix = format!("/{}", path);
        let mut matching: Vec<&(String, String)> = entries.iter().filter(|(key, _)| key == path || key.ends_with(&suffix)).collect();
        if matching.is_empty() {
            return None;
        }
        matching.sort_by_key(|(key, package)| (key.matches('/').count(), package.len(), package.clone()));
        let packages: Vec<&String> = matching.iter().map(|(_, package)| package).collect();
        let first = packages[0].clone();
        if first.starts_with("libpython3") {
            return Some("python3-dev".to_string());
        }
        Some(first)
    }
}
