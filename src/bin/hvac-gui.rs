//! egui/eframe front-end for `hvac_parts::app::AppState` (port of the Tk GUI).
//! Options: `--data-dir <dir>`, `--demo <part>` (search at startup), `--exit-after <secs>`.
use eframe::egui;
use hvac_parts::app::{AppState, Outcome, SearchType};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

struct GuiApp {
    st: AppState,
    rx: Option<Receiver<anyhow::Result<Outcome>>>,
    started: Instant,
    exit_after: Option<Duration>,
    pending_demo: Option<String>,
}

impl GuiApp {
    fn start_search(&mut self, ctx: &egui::Context) {
        let Some(v) = self.st.begin_search() else {
            return;
        };
        let (tx, rx) = channel();
        self.rx = Some(rx);
        // Worker gets its own copy of the settings; AppState itself stays on the UI thread.
        let mut worker = AppState::new(
            self.st
                .raw_dir
                .parent()
                .unwrap_or(std::path::Path::new("data")),
        );
        worker.search_type = self.st.search_type;
        worker.enrich = self.st.enrich;
        worker.classifier = self.st.classifier;
        worker.fts_db = self.st.fts_db.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(worker.run_search(&v));
            ctx.request_repaint();
        });
    }
}

impl eframe::App for GuiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(rx) = &self.rx
            && let Ok(r) = rx.try_recv()
        {
            self.st.finish_search(r);
            self.rx = None;
        }
        if let Some(p) = self.pending_demo.take() {
            self.st.entry = p;
            self.start_search(&ctx);
        }
        if let Some(d) = self.exit_after
            && self.started.elapsed() > d
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.st.searching {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("HVAC Parts Search System");
            ui.label(self.st.index_banner());
            ui.separator();
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label("Search Type:");
                    ui.radio_value(&mut self.st.search_type, SearchType::Part, "Part Number");
                    ui.radio_value(&mut self.st.search_type, SearchType::Model, "Model Number");
                    ui.radio_value(&mut self.st.search_type, SearchType::Fts, "FTS Index");
                });
                ui.horizontal(|ui| {
                    ui.label("Enter Number:");
                    let r =
                        ui.add(egui::TextEdit::singleline(&mut self.st.entry).desired_width(320.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.start_search(&ctx);
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.st.searching, egui::Button::new("Search"))
                        .clicked()
                    {
                        self.start_search(&ctx);
                    }
                    if ui.button("Clear").clicked() {
                        self.st.clear_results();
                    }
                    if ui.button("Save Results").clicked() {
                        self.st.save_results();
                    }
                });
                if self.st.searching {
                    ui.add(egui::ProgressBar::new(0.0).animate(true));
                }
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.st.enrich, "Enrich data (Phase 2)");
                    ui.checkbox(&mut self.st.show_raw, "Show raw JSON");
                });
            });
            ui.group(|ui| {
                ui.label("Results");
                if self.st.search_type == SearchType::Fts && !self.st.last_fts_hits.is_empty() {
                    let hits = self.st.last_fts_hits.clone();
                    for h in hits {
                        let doc = h["document"].as_str().unwrap_or("").to_string();
                        if ui
                            .small_button(format!("Open {doc} p.{}", h["page_ref"]))
                            .clicked()
                        {
                            let _ = self.st.open_pdf_at_page(&doc, h["page_ref"].as_i64());
                        }
                    }
                }
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height() - 40.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.st.results_text.as_str())
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY),
                        );
                    });
            });
            ui.label(&self.st.status);
        });

        if let Some((title, text)) = self.st.dialog.clone() {
            egui::Window::new(title)
                .collapsible(false)
                .show(&ctx, |ui| {
                    ui.label(text);
                    if ui.button("OK").clicked() {
                        self.st.dialog = None;
                    }
                });
        }
    }
}

fn main() -> eframe::Result {
    let mut data_dir = "data".to_string();
    let (mut demo, mut exit_after) = (None, None);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--data-dir" => data_dir = it.next().unwrap_or(data_dir),
            "--demo" => demo = it.next(),
            "--exit-after" => {
                exit_after = it
                    .next()
                    .and_then(|s| s.parse::<f64>().ok())
                    .map(Duration::from_secs_f64)
            }
            _ => {}
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([800.0, 600.0])
            .with_title("HVAC Parts Search"),
        ..Default::default()
    };
    eframe::run_native(
        "HVAC Parts Search",
        options,
        Box::new(move |_cc| {
            let mut st = AppState::new(&data_dir);
            st.classifier = hvac_parts::classifier::Backend::Keyword;
            Ok(Box::new(GuiApp {
                st,
                rx: None,
                started: Instant::now(),
                exit_after,
                pending_demo: demo,
            }))
        }),
    )
}
