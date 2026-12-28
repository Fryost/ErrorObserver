#![cfg_attr(windows, windows_subsystem = "windows")]
// A small window for both models: a problem goes to the error solver, an English request goes to
// the Bash translator. Both run the errorobserver program next to this one, so the answers are the
// same as in the terminal.
use eframe::egui;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const FONT_PATHS: [&str; 5] = [
    "C:\\Windows\\Fonts\\arial.ttf",
    "/usr/share/fonts/truetype/msttcorefonts/Arial.ttf",
    "/usr/share/fonts/truetype/msttcorefonts/arial.ttf",
    "/Library/Fonts/Arial.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
];

// Colors from the sketch: gray background, white boxes and white labels.
const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(195, 195, 195);
const BOX: egui::Color32 = egui::Color32::WHITE;
const LABEL: egui::Color32 = egui::Color32::WHITE;
const TEXT: egui::Color32 = egui::Color32::BLACK;

struct Task {
    running: bool,
    output: String,
}

struct App {
    problem: String,
    english: String,
    solution: Arc<Mutex<Task>>,
    bash: Arc<Mutex<Task>>,
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ErrorObserver",
        options,
        Box::new(|context| {
            use_arial(&context.egui_ctx);
            use_colors(&context.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    )
}

fn use_arial(context: &egui::Context) {
    for path in FONT_PATHS {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("arial".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.insert(family, vec!["arial".to_owned()]);
            }
            context.set_fonts(fonts);
            return;
        }
    }
    eprintln!("Warning: Arial not found; using the default font.");
}

fn use_colors(context: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = BACKGROUND;
    visuals.extreme_bg_color = BOX;
    visuals.override_text_color = Some(TEXT);
    for widget in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
        widget.bg_fill = BOX;
        widget.weak_bg_fill = BOX;
    }
    // Square corners everywhere.
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::ZERO;
    }
    visuals.window_corner_radius = egui::CornerRadius::ZERO;
    visuals.menu_corner_radius = egui::CornerRadius::ZERO;
    context.set_visuals(visuals);
}

fn label(text: &str) -> egui::RichText {
    egui::RichText::new(text).heading().color(LABEL)
}

fn program() -> PathBuf {
    let name = if cfg!(windows) { "errorobserver.exe" } else { "errorobserver" };
    if let Ok(path) = std::env::current_exe() {
        if let Some(folder) = path.parent() {
            let beside = folder.join(name);
            if beside.exists() {
                return beside;
            }
        }
    }
    PathBuf::from(name)
}

fn run(arguments: Vec<String>, input: Option<String>) -> String {
    let mut command = Command::new(program());
    command.args(&arguments).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return format!("Could not start errorobserver: {}", error),
    };
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes());
    }
    match child.wait_with_output() {
        Ok(result) => {
            let mut text = String::from_utf8_lossy(&result.stdout).to_string();
            let errors = String::from_utf8_lossy(&result.stderr);
            if !errors.trim().is_empty() {
                text.push_str("\n");
                text.push_str(errors.trim());
            }
            text.trim().to_string()
        }
        Err(error) => format!("errorobserver failed: {}", error),
    }
}

fn start(task: &Arc<Mutex<Task>>, context: &egui::Context, arguments: Vec<String>, input: Option<String>) {
    {
        let mut state = task.lock().unwrap();
        state.running = true;
        state.output = "Running...".to_owned();
    }
    let task = Arc::clone(task);
    let context = context.clone();
    std::thread::spawn(move || {
        let output = run(arguments, input);
        let mut state = task.lock().unwrap();
        state.running = false;
        state.output = output;
        context.request_repaint();
    });
}

fn show_output(ui: &mut egui::Ui, task: &Arc<Mutex<Task>>, rows: usize) {
    let text = task.lock().unwrap().output.clone();
    egui::Frame::group(ui.style()).fill(BOX).corner_radius(egui::CornerRadius::ZERO).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(Arc::as_ptr(task) as usize).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut text.as_str()).desired_rows(rows).desired_width(f32::INFINITY).frame(egui::Frame::NONE));
        });
    });
}

impl App {
    fn new() -> App {
        let empty = || Arc::new(Mutex::new(Task { running: false, output: String::new() }));
        App { problem: String::new(), english: String::new(), solution: empty(), bash: empty() }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        let context = &context;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.columns(2, |columns| {
                let left = &mut columns[0];
                left.label(label("Problem"));
                left.add(egui::TextEdit::multiline(&mut self.problem).desired_rows(6).desired_width(f32::INFINITY).hint_text("Paste the error here"));
                let busy = self.solution.lock().unwrap().running;
                if left.add_enabled(!busy && !self.problem.trim().is_empty(), egui::Button::new("Solve")).clicked() {
                    start(&self.solution, context, Vec::new(), Some(self.problem.clone()));
                }
                left.add_space(12.0);
                left.label(label("Solution"));
                show_output(left, &self.solution, 14);

                let right = &mut columns[1];
                right.label(label("English"));
                right.add(egui::TextEdit::multiline(&mut self.english).desired_rows(6).desired_width(f32::INFINITY).hint_text("Describe what you want to do"));
                let busy = self.bash.lock().unwrap().running;
                if right.add_enabled(!busy && !self.english.trim().is_empty(), egui::Button::new("Translate")).clicked() {
                    let request = self.english.split_whitespace().collect::<Vec<&str>>().join(" ");
                    start(&self.bash, context, vec!["--bash".to_owned(), request], None);
                }
                right.add_space(12.0);
                right.label(label("Bash"));
                show_output(right, &self.bash, 14);
            });
        });
    }
}
