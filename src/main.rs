#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

const PRIMARY: Color32 = Color32::from_rgb(0, 255, 136);      // #00ff88
const BG_DARK: Color32 = Color32::from_rgb(15, 15, 15);       // #0f0f0f
const BG_MEDIUM: Color32 = Color32::from_rgb(26, 26, 26);     // #1a1a1a
const BG_LIGHT: Color32 = Color32::from_rgb(42, 42, 42);      // #2a2a2a
const CARD_COLOR: Color32 = Color32::from_rgb(30, 30, 30);    // #1e1e1e
const TEXT_PRIMARY: Color32 = Color32::from_rgb(255, 255, 255);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(176, 176, 176);

const SETTINGS_FILE: &str = "99squad_settings.json";
const LAUNCHER_VERSION: &str = "0.6 BETA";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Settings {
    download_path: String,
    auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_path: r"D:\99SQUAD_APPS".to_string(),
            auto_update: true,
        }
    }
}

#[derive(Debug, Clone)]
struct AppInfo {
    name: &'static str,
    version: &'static str,
    description: &'static str,
    category: &'static str,
    rating: f32,
    downloads: &'static str,
    size: &'static str,
    developer: &'static str,
    price: &'static str,
    features: &'static [&'static str],
    requirements: &'static [&'static str],
    file_name: &'static str,
    gdrive_url: &'static str,
    gdrive_id: &'static str,
    installed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Home,
    Installed,
    Settings,
}

#[derive(Default)]
struct DownloadState {
    in_progress: bool,
    app_name: String,
    progress: f32,
    status: String,
    completed_dialog: Option<(String, String)>,
}

enum UiAction {
    Install(usize),
    Run(usize),
    Uninstall(usize),
    OpenDetails(usize),
}

struct VoiceAppsStore {
    settings: Settings,
    apps: Vec<AppInfo>,
    current_view: View,
    search_query: String,
    details_app_idx: Option<usize>,
    status_text: String,
    dialog: Option<(String, String)>,
    download_state: Arc<Mutex<DownloadState>>,
}

impl VoiceAppsStore {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        configure_visuals(&cc.egui_ctx);

        let settings = load_settings();
        let mut store = Self {
            settings,
            apps: build_apps_data(),
            current_view: View::Home,
            search_query: String::new(),
            details_app_idx: None,
            status_text: "Готов к работе".to_string(),
            dialog: None,
            download_state: Arc::new(Mutex::new(DownloadState::default())),
        };
        store.refresh_installation_status();
        store
    }

    fn save_settings(&self) {
        if let Ok(json) = serde_json::to_string_pretty(&self.settings) {
            let _ = fs::write(SETTINGS_FILE, json);
        }
    }

    fn app_file_path(&self, file_name: &str) -> PathBuf {
        PathBuf::from(&self.settings.download_path).join(file_name)
    }

    fn refresh_installation_status(&mut self) {
        for app in &mut self.apps {
            let path = PathBuf::from(&self.settings.download_path).join(app.file_name);
            app.installed = path.exists();
        }
    }

    fn start_install(&mut self, idx: usize, ctx: &egui::Context) {
        {
            let state = self.download_state.lock().unwrap();
            if state.in_progress {
                self.dialog = Some((
                    "Загрузка уже идет".to_string(),
                    format!("Дождитесь завершения установки «{}».", state.app_name),
                ));
                return;
            }
        }

        let app = &self.apps[idx];
        let app_name = app.name.to_string();
        let gdrive_id = app.gdrive_id.to_string();
        let download_dir = PathBuf::from(&self.settings.download_path);
        let final_path = download_dir.join(app.file_name);

        if let Err(err) = fs::create_dir_all(&download_dir) {
            self.status_text = "Ошибка создания папки".to_string();
            self.dialog = Some((
                "Ошибка установки".to_string(),
                format!(
                    "Не удалось создать папку «{}»:\n{}",
                    download_dir.display(),
                    err
                ),
            ));
            return;
        }

        {
            let mut state = self.download_state.lock().unwrap();
            state.in_progress = true;
            state.app_name = app_name.clone();
            state.progress = 0.0;
            state.status = format!("Загрузка {}...", app_name);
            state.completed_dialog = None;
        }

        self.status_text = format!("Установка {}...", app_name);

        let shared_state = Arc::clone(&self.download_state);
        let repaint_ctx = ctx.clone();

        thread::spawn(move || {
            let result = download_from_gdrive(
                &gdrive_id,
                &final_path,
                &app_name,
                &shared_state,
                &repaint_ctx,
            );

            let mut state = shared_state.lock().unwrap();
            state.in_progress = false;
            match result {
                Ok(()) => {
                    state.progress = 1.0;
                    state.status = format!("{} успешно установлен!", app_name);
                    state.completed_dialog = Some((
                        "Установка завершена".to_string(),
                        format!("{} успешно установлен!", app_name),
                    ));
                }
                Err(err) => {
                    state.progress = 0.0;
                    state.status = "Ошибка установки".to_string();
                    state.completed_dialog = Some((
                        "Ошибка установки".to_string(),
                        format!("Не удалось установить {}:\n{}", app_name, err),
                    ));
                }
            }
            repaint_ctx.request_repaint();
        });
    }

    fn run_app(&mut self, idx: usize) {
        let app = &self.apps[idx];
        let file_path = self.app_file_path(app.file_name);

        if !file_path.exists() {
            self.refresh_installation_status();
            self.status_text = "Файл приложения не найден".to_string();
            self.dialog = Some((
                "Ошибка запуска".to_string(),
                format!("Файл {} не найден.", file_path.display()),
            ));
            return;
        }

        match Command::new(&file_path).spawn() {
            Ok(_) => {
                self.status_text = format!("{} запущен", app.name);
            }
            Err(err) => {
                self.status_text = "Ошибка запуска".to_string();
                self.dialog = Some((
                    "Ошибка запуска".to_string(),
                    format!("Не удалось запустить {}:\n{}", app.name, err),
                ));
            }
        }
    }

    fn uninstall_app(&mut self, idx: usize) {
        let app_name = self.apps[idx].name.to_string();
        let file_path = self.app_file_path(self.apps[idx].file_name);

        if !file_path.exists() {
            self.refresh_installation_status();
            self.dialog = Some((
                "Ошибка удаления".to_string(),
                "Файл приложения не найден.".to_string(),
            ));
            return;
        }

        match fs::remove_file(&file_path) {
            Ok(_) => {
                self.apps[idx].installed = false;
                self.status_text = format!("{} удален", app_name);
                self.dialog = Some((
                    "Удаление завершено".to_string(),
                    format!("{} успешно удален!", app_name),
                ));
            }
            Err(err) => {
                self.status_text = "Ошибка удаления".to_string();
                self.dialog = Some((
                    "Ошибка удаления".to_string(),
                    format!("Не удалось удалить {}:\n{}", app_name, err),
                ));
            }
        }
    }

    fn handle_action(&mut self, action: UiAction, ctx: &egui::Context) {
        match action {
            UiAction::Install(idx) => self.start_install(idx, ctx),
            UiAction::Run(idx) => self.run_app(idx),
            UiAction::Uninstall(idx) => self.uninstall_app(idx),
            UiAction::OpenDetails(idx) => self.details_app_idx = Some(idx),
        }
    }

    fn render_header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .exact_height(68.0)
            .frame(
                egui::Frame::none()
                    .fill(BG_MEDIUM)
                    .inner_margin(egui::Margin::symmetric(24.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new("🎙 99SQUAD STUDIO")
                            .size(20.0)
                            .strong()
                            .color(PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("v{}", LAUNCHER_VERSION))
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, "📺 YouTube", Vec2::new(110.0, 32.0)).clicked() {
                            let _ = open::that("https://www.youtube.com/@Ha1ne99");
                        }
                        ui.add_space(8.0);
                        if primary_button(ui, "📢 Telegram", Vec2::new(115.0, 32.0)).clicked() {
                            let _ = open::that("https://t.me/deveddevedsquad");
                        }
                    });
                });
            });
    }

    fn render_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("navigation")
            .exact_width(220.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(BG_MEDIUM)
                    .inner_margin(egui::Margin::symmetric(16.0, 20.0)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Навигация")
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(16.0);

                let nav_items = [
                    ("🏠  Главная", View::Home),
                    ("📥  Установленные", View::Installed),
                    ("⚙  Настройки", View::Settings),
                ];

                for (label, target) in nav_items {
                    let is_active = self.current_view == target;
                    let bg = if is_active { BG_LIGHT } else { BG_MEDIUM };
                    let text_color = if is_active { PRIMARY } else { TEXT_PRIMARY };

                    let btn = egui::Button::new(RichText::new(label).size(14.0).color(text_color))
                        .fill(bg)
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(ui.available_width(), 38.0));

                    if ui.add(btn).clicked() {
                        self.current_view = target;
                        if target == View::Installed || target == View::Home {
                            self.refresh_installation_status();
                        }
                    }
                    ui.add_space(6.0);
                }
            });
    }

    fn render_status_bar(&mut self, ctx: &egui::Context) {
        let (in_progress, progress, dl_status) = {
            let state = self.download_state.lock().unwrap();
            (state.in_progress, state.progress, state.status.clone())
        };

        let left_text = if in_progress {
            dl_status
        } else {
            self.status_text.clone()
        };

        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(36.0)
            .frame(
                egui::Frame::none()
                    .fill(BG_MEDIUM)
                    .inner_margin(egui::Margin::symmetric(20.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(left_text).size(12.0).color(TEXT_SECONDARY));

                    if in_progress {
                        ui.add_space(16.0);
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .desired_width(220.0)
                                .show_percentage()
                                .fill(PRIMARY),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "99SQUAD STUDIO Launcher {}",
                                LAUNCHER_VERSION
                            ))
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                        );
                    });
                });
            });
    }

    fn render_home(&mut self, ui: &mut egui::Ui) -> Option<UiAction> {
        let mut action = None;

        ui.label(
            RichText::new("99SQUAD STUDIO")
                .size(28.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("Продвинутые голосовые приложения с современными технологиями")
                .size(15.0)
                .color(TEXT_SECONDARY),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "🚀 Лаунчер версии {}  |  🎯 4 премиальных приложения  |  📥 200K+ загрузок",
                LAUNCHER_VERSION
            ))
            .size(13.0)
            .strong()
            .color(PRIMARY),
        );

        ui.add_space(18.0);

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("🔍 Поиск приложений:")
                    .size(14.0)
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(8.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.search_query)
                    .hint_text("Название, описание или категория...")
                    .desired_width(360.0),
            );
        });

        ui.add_space(18.0);

        let query = self.search_query.trim().to_lowercase();
        let filtered_indices: Vec<usize> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| {
                query.is_empty()
                    || app.name.to_lowercase().contains(&query)
                    || app.description.to_lowercase().contains(&query)
                    || app.category.to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();

        if filtered_indices.is_empty() {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(
                        "😔 Приложения не найдены\n\nПопробуйте изменить поисковый запрос",
                    )
                    .size(16.0)
                    .color(TEXT_SECONDARY),
                );
            });
            return None;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            for pair in filtered_indices.chunks(2) {
                ui.columns(2, |cols| {
                    if let Some(&idx0) = pair.first() {
                        if let Some(a) = render_app_card(&mut cols[0], idx0, &self.apps[idx0]) {
                            action = Some(a);
                        }
                    }
                    if let Some(&idx1) = pair.get(1) {
                        if let Some(a) = render_app_card(&mut cols[1], idx1, &self.apps[idx1]) {
                            action = Some(a);
                        }
                    }
                });
                ui.add_space(14.0);
            }
        });

        action
    }

    fn render_installed(&mut self, ui: &mut egui::Ui) -> Option<UiAction> {
        let mut action = None;

        ui.label(
            RichText::new("📥 Установленные приложения")
                .size(24.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(18.0);

        let installed_indices: Vec<usize> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| app.installed)
            .map(|(i, _)| i)
            .collect();

        if installed_indices.is_empty() {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(
                        "📭 Установленные приложения отсутствуют\n\nПерейдите на вкладку «Главная», чтобы установить приложения",
                    )
                    .size(16.0)
                    .color(TEXT_SECONDARY),
                );
            });
            return None;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            for idx in installed_indices {
                let app = &self.apps[idx];
                egui::Frame::none()
                    .fill(CARD_COLOR)
                    .rounding(Rounding::same(10.0))
                    .inner_margin(egui::Margin::same(18.0))
                    .stroke(Stroke::new(1.0, BG_LIGHT))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(app.name)
                                    .size(17.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!("v{}", app.version))
                                            .size(12.0)
                                            .color(TEXT_SECONDARY),
                                    );
                                },
                            );
                        });

                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "📦 {}  •  👤 {}  •  🏷 {}",
                                app.size, app.developer, app.category
                            ))
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                        );

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if primary_button(ui, "▶ Запустить", Vec2::new(120.0, 32.0)).clicked()
                            {
                                action = Some(UiAction::Run(idx));
                            }
                            ui.add_space(8.0);
                            if secondary_button(ui, "🗑 Удалить", Vec2::new(110.0, 32.0)).clicked()
                            {
                                action = Some(UiAction::Uninstall(idx));
                            }
                            ui.add_space(8.0);
                            if secondary_button(ui, "📖 Подробнее", Vec2::new(120.0, 32.0))
                                .clicked()
                            {
                                action = Some(UiAction::OpenDetails(idx));
                            }
                        });
                    });
                ui.add_space(12.0);
            }
        });

        action
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("⚙ Настройки")
                .size(24.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!("Версия лаунчера: {}", LAUNCHER_VERSION))
                .size(13.0)
                .color(TEXT_SECONDARY),
        );

        ui.add_space(22.0);

        ui.label(
            RichText::new("Папка для установки приложений:")
                .size(14.0)
                .color(TEXT_PRIMARY),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.download_path)
                    .desired_width(480.0),
            );
            ui.add_space(8.0);
            if primary_button(ui, "Обзор", Vec2::new(90.0, 30.0)).clicked() {
                let mut dialog = rfd::FileDialog::new();
                if Path::new(&self.settings.download_path).exists() {
                    dialog = dialog.set_directory(&self.settings.download_path);
                }
                if let Some(folder) = dialog.pick_folder() {
                    self.settings.download_path = folder.to_string_lossy().to_string();
                    self.refresh_installation_status();
                }
            }
        });

        ui.add_space(16.0);

        if ui
            .checkbox(
                &mut self.settings.auto_update,
                RichText::new("Автоматически проверять обновления")
                    .size(14.0)
                    .color(TEXT_PRIMARY),
            )
            .changed()
        {
            self.save_settings();
        }

        ui.add_space(20.0);

        if primary_button(ui, "💾 Сохранить настройки", Vec2::new(200.0, 38.0)).clicked() {
            self.save_settings();
            self.refresh_installation_status();
            self.status_text = "Настройки сохранены".to_string();
            self.dialog = Some((
                "Настройки".to_string(),
                "Настройки успешно сохранены!".to_string(),
            ));
        }
    }

    fn render_details_window(&mut self, ctx: &egui::Context) -> Option<UiAction> {
        let Some(idx) = self.details_app_idx else {
            return None;
        };

        let mut action = None;
        let mut open_window = true;
        let app = &self.apps[idx];

        egui::Window::new(format!("{} — Детали", app.name))
            .open(&mut open_window)
            .collapsible(false)
            .resizable(true)
            .default_size([760.0, 620.0])
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(BG_DARK)
                    .stroke(Stroke::new(1.0, BG_LIGHT))
                    .inner_margin(egui::Margin::same(22.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(app.name)
                                .size(22.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "⭐ {:.1}  •  📥 {}",
                                    app.rating, app.downloads
                                ))
                                .size(14.0)
                                .color(TEXT_SECONDARY),
                            );
                        });
                    });

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!(
                            "Версия: {}  •  Размер: {}  •  Разработчик: {}\nКатегория: {}  •  Цена: {}",
                            app.version, app.size, app.developer, app.category, app.price
                        ))
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                    );

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("📋 Описание:")
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    egui::Frame::none()
                        .fill(BG_LIGHT)
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(RichText::new(app.description).size(13.0).color(TEXT_PRIMARY));
                        });

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("✨ Особенности:")
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    for feat in app.features {
                        ui.label(
                            RichText::new(format!("• {}", feat))
                                .size(13.0)
                                .color(TEXT_SECONDARY),
                        );
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("⚙ Системные требования:")
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    for req in app.requirements {
                        ui.label(
                            RichText::new(format!("• {}", req))
                                .size(13.0)
                                .color(TEXT_SECONDARY),
                        );
                    }

                    ui.add_space(20.0);
                    ui.horizontal(|ui| {
                        if app.installed {
                            if primary_button(
                                ui,
                                "▶ Запустить приложение",
                                Vec2::new(190.0, 36.0),
                            )
                            .clicked()
                            {
                                action = Some(UiAction::Run(idx));
                            }
                            ui.add_space(8.0);
                            if secondary_button(
                                ui,
                                "🗑 Удалить приложение",
                                Vec2::new(180.0, 36.0),
                            )
                            .clicked()
                            {
                                action = Some(UiAction::Uninstall(idx));
                            }
                        } else if primary_button(
                            ui,
                            "📥 Установить приложение",
                            Vec2::new(200.0, 36.0),
                        )
                        .clicked()
                        {
                            action = Some(UiAction::Install(idx));
                        }

                        ui.add_space(8.0);
                        if secondary_button(ui, "🌐 Google Диск", Vec2::new(130.0, 36.0)).clicked()
                        {
                            let _ = open::that(app.gdrive_url);
                        }
                    });
                });
            });

        if !open_window || action.is_some() {
            self.details_app_idx = None;
        }

        action
    }

    fn render_dialog(&mut self, ctx: &egui::Context) {
        let Some((title, message)) = self.dialog.clone() else {
            return;
        };

        let mut keep_open = true;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size([420.0, 140.0])
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(BG_MEDIUM)
                    .stroke(Stroke::new(1.0, PRIMARY))
                    .inner_margin(egui::Margin::same(18.0)),
            )
            .show(ctx, |ui| {
                ui.label(RichText::new(message).size(14.0).color(TEXT_PRIMARY));
                ui.add_space(18.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "ОК", Vec2::new(90.0, 32.0)).clicked() {
                        keep_open = false;
                    }
                });
            });

        if !keep_open {
            self.dialog = None;
        }
    }

    fn sync_download_events(&mut self) {
        let completed = {
            let mut state = self.download_state.lock().unwrap();
            if let Some(dialog) = state.completed_dialog.take() {
                Some((state.status.clone(), dialog))
            } else {
                None
            }
        };

        if let Some((status, dialog)) = completed {
            self.status_text = status;
            self.dialog = Some(dialog);
            self.refresh_installation_status();
        }
    }
}

impl eframe::App for VoiceAppsStore {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_download_events();

        self.render_header(ctx);
        self.render_sidebar(ctx);
        self.render_status_bar(ctx);

        let mut pending_action = None;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_DARK)
                    .inner_margin(egui::Margin::same(24.0)),
            )
            .show(ctx, |ui| match self.current_view {
                View::Home => pending_action = self.render_home(ui),
                View::Installed => pending_action = self.render_installed(ui),
                View::Settings => self.render_settings(ui),
            });

        if let Some(modal_action) = self.render_details_window(ctx) {
            pending_action = Some(modal_action);
        }

        if let Some(action) = pending_action {
            self.handle_action(action, ctx);
        }

        self.render_dialog(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_settings();
    }
}

fn render_app_card(ui: &mut egui::Ui, idx: usize, app: &AppInfo) -> Option<UiAction> {
    let mut action = None;

    egui::Frame::none()
        .fill(CARD_COLOR)
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::same(18.0))
        .stroke(Stroke::new(1.0, BG_LIGHT))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(app.name)
                        .size(18.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("⭐ {:.1}", app.rating))
                            .size(13.0)
                            .color(TEXT_PRIMARY),
                    );
                });
            });

            ui.add_space(10.0);

            let short_desc = app.description.split("\n\n").next().unwrap_or(app.description);
            egui::Frame::none()
                .fill(BG_LIGHT)
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::same(10.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(66.0);
                    ui.label(RichText::new(short_desc).size(12.5).color(TEXT_PRIMARY));
                });

            ui.add_space(10.0);

            ui.label(
                RichText::new(format!(
                    "📦 {}  •  🏷 v{}  •  👤 {}",
                    app.size, app.version, app.developer
                ))
                .size(12.0)
                .color(TEXT_SECONDARY),
            );

            ui.add_space(12.0);

            ui.horizontal(|ui| {
                if app.installed {
                    if primary_button(ui, "▶ Запустить", Vec2::new(112.0, 32.0)).clicked() {
                        action = Some(UiAction::Run(idx));
                    }
                    ui.add_space(6.0);
                    if secondary_button(ui, "🗑 Удалить", Vec2::new(98.0, 32.0)).clicked() {
                        action = Some(UiAction::Uninstall(idx));
                    }
                } else if primary_button(ui, "📥 Установить", Vec2::new(124.0, 32.0)).clicked() {
                    action = Some(UiAction::Install(idx));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "📖 Подробнее", Vec2::new(112.0, 32.0)).clicked() {
                        action = Some(UiAction::OpenDetails(idx));
                    }
                });
            });
        });

    action
}

fn primary_button(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).strong().color(Color32::BLACK))
            .fill(PRIMARY)
            .rounding(Rounding::same(6.0))
            .min_size(min_size),
    )
}

fn secondary_button(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).color(TEXT_PRIMARY))
            .fill(BG_LIGHT)
            .rounding(Rounding::same(6.0))
            .min_size(min_size),
    )
}

fn download_from_gdrive(
    gdrive_id: &str,
    final_path: &Path,
    app_name: &str,
    shared_state: &Arc<Mutex<DownloadState>>,
    ctx: &egui::Context,
) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .cookie_store(true)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .build()
        .map_err(|e| e.to_string())?;

    let url = format!(
        "https://drive.usercontent.google.com/download?id={}&export=download&confirm=t",
        gdrive_id
    );

    let mut response = client.get(&url).send().map_err(|e| e.to_string())?;

    if !response.status().is_success() {
        return Err(format!("Сервер вернул код {}", response.status()));
    }

    let is_html = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.contains("text/html"))
        .unwrap_or(false);

    if is_html {
        return Err(
            "Google Диск вернул HTML-страницу вместо файла (превышена квота или закрыт доступ). Откройте ссылку вручную через «Подробнее»."
                .to_string(),
        );
    }

    let total_size = response.content_length().unwrap_or(0);
    let temp_path = final_path.with_extension("part");
    let mut file = File::create(&temp_path).map_err(|e| e.to_string())?;

    let mut downloaded: u64 = 0;
    let mut buffer = [0u8; 65536];

    loop {
        let bytes_read = response.read(&mut buffer).map_err(|e| e.to_string())?;
        if bytes_read == 0 {
            break;
        }
        file.write_all(&buffer[..bytes_read])
            .map_err(|e| e.to_string())?;
        downloaded += bytes_read as u64;

        let mut state = shared_state.lock().unwrap();
        if total_size > 0 {
            state.progress = (downloaded as f32 / total_size as f32).clamp(0.0, 1.0);
            state.status = format!(
                "Загрузка {}: {:.1} / {:.1} МБ",
                app_name,
                downloaded as f64 / 1_048_576.0,
                total_size as f64 / 1_048_576.0
            );
        } else {
            state.status = format!(
                "Загрузка {}: {:.1} МБ",
                app_name,
                downloaded as f64 / 1_048_576.0
            );
        }
        drop(state);
        ctx.request_repaint();
    }

    drop(file);
    let _ = fs::remove_file(final_path);
    fs::rename(&temp_path, final_path).map_err(|e| e.to_string())?;

    Ok(())
}

fn load_settings() -> Settings {
    if let Ok(content) = fs::read_to_string(SETTINGS_FILE) {
        if let Ok(parsed) = serde_json::from_str::<Settings>(&content) {
            return parsed;
        }
    }
    Settings::default()
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
    }

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\seguiemj.ttf") {
        fonts
            .font_data
            .insert("segoe_emoji".to_owned(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("segoe_emoji".to_owned());
    }

    ctx.set_fonts(fonts);
}

fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_DARK;
    visuals.window_fill = BG_MEDIUM;
    visuals.extreme_bg_color = BG_LIGHT;
    visuals.widgets.inactive.bg_fill = BG_LIGHT;
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(56, 56, 56);
    visuals.widgets.active.bg_fill = Color32::from_rgb(66, 66, 66);
    visuals.selection.bg_fill = PRIMARY;
    visuals.selection.stroke = Stroke::new(1.0, Color32::BLACK);
    ctx.set_visuals(visuals);
}

fn build_apps_data() -> Vec<AppInfo> {
    vec![
        AppInfo {
            name: "🖱 Авто Кликер",
            version: "1.2.0",
            description: "Автоматический кликер для профессионального использования. Мощный инструмент для автоматизации любых задач, требующих повторяющихся кликов. Идеальное решение для геймеров, тестировщиков программного обеспечения и всех, кто хочет оптимизировать свою работу за компьютером.\n\nОсновные возможности:\n• Интеллектуальное распознавание элементов интерфейса\n• Запись и воспроизведение сложных сценариев кликов\n• Работа в фоновом режиме без вмешательства в пользовательский опыт\n• Поддержка всех популярных игр и приложений",
            category: "Автоматизация",
            rating: 4.8,
            downloads: "28K+",
            size: "68 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Умное позиционирование — автоматическое определение координат",
                "Гибкие интервалы — от миллисекунд до нескольких часов",
                "Горячие клавиши — мгновенный запуск/остановка",
                "Несколько режимов — одиночные, множественные, циклические клики",
                "Сохранение профилей — быстрая загрузка настроек",
                "Совместимость — работает с любыми приложениями и играми",
                "Простой интерфейс — интуитивно понятное управление",
                "Оптимизация — минимальное потребление ресурсов",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "2GB RAM",
                "DirectX 11",
                "50MB свободного места",
            ],
            file_name: "auto_clicker.exe",
            gdrive_url: "https://drive.google.com/file/d/12sdKr3gYontrw9uPpp1EBlhXi2OiuiMw/view?usp=sharing",
            gdrive_id: "12sdKr3gYontrw9uPpp1EBlhXi2OiuiMw",
            installed: false,
        },
        AppInfo {
            name: "🎤 Голосовой Ввод",
            version: "2.1.0",
            description: "Инновационная система голосового ввода с передовыми технологиями. Революционное приложение для преобразования речи в текст с использованием современных нейросетевых технологий. Распознает русскую речь с высокой точностью и автоматически форматирует текст согласно правилам грамматики.\n\nКлючевые преимущества:\n• Точность распознавания 98.7% для русского языка\n• Автоматическая пунктуация и капитализация\n• Поддержка специализированной лексики\n• Работа в режиме реального времени",
            category: "Голосовой ввод",
            rating: 4.9,
            downloads: "45K+",
            size: "156 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Современная обработка — передовые технологии распознавания",
                "Высокая точность — 98.7% для русской речи",
                "Автопунктуация — умная расстановка знаков препинания",
                "Шумоподавление — четкое распознавание в любых условиях",
                "Форматирование — автоматическое оформление текста",
                "Голосовые команды — управление приложением голосом",
                "Словари — поддержка технических и специализированных терминов",
                "Мультиязычность — базовое распознавание английской речи",
                "Быстрый отклик — минимальная задержка при обработке",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "Микрофон",
                "4GB RAM",
                "1GB свободного места",
                "Интернет-соединение",
            ],
            file_name: "voice_typing.exe",
            gdrive_url: "https://drive.google.com/file/d/1WV33LsPVQ6LhqVLRVvuHmb2OiKns2_Sm/view?usp=sharing",
            gdrive_id: "1WV33LsPVQ6LhqVLRVvuHmb2OiKns2_Sm",
            installed: false,
        },
        AppInfo {
            name: "⚡ Помощник Сергей",
            version: "3.5.0",
            description: "Умный голосовой помощник с расширенными возможностями. Мощный голосовой ассистент, который превратит ваш компьютер в интеллектуальную рабочую станцию. Управляйте играми, приложениями и системными функциями с помощью простых голосовых команд на естественном языке.\n\nОсобенности системы:\n• Интеграция с 150+ популярными играми и приложениями\n• Контекстное понимание команд и запросов\n• Автоматизация рутинных системных задач\n• Расширенная поддержка мультимедиа",
            category: "Голосовые помощники",
            rating: 4.9,
            downloads: "67K+",
            size: "245 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Игровая интеграция — управление 150+ играми",
                "Системные команды — полный контроль над ПК",
                "Умный поиск — быстрый доступ к информации",
                "Медиауправление — контроль музыки и видео",
                "Планировщик — автоматизация задач по расписанию",
                "Веб-навигация — голосовой поиск в интернете",
                "Уведомления — голосовые оповещения о событиях",
                "Контекстное понимание — запоминание предыдущих команд",
                "Кастомизация — настройка под ваши потребности",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "Микрофон",
                "8GB RAM",
                "2GB свободного места",
                "Стабильный интернет",
            ],
            file_name: "sergey_assistant.exe",
            gdrive_url: "https://drive.google.com/file/d/1TRPQD4QbWOMMRHNTmQ0XsH0fjzhXV4_q/view?usp=sharing",
            gdrive_id: "1TRPQD4QbWOMMRHNTmQ0XsH0fjzhXV4_q",
            installed: false,
        },
        AppInfo {
            name: "🎤 Помощник Декстер",
            version: "4.2.0",
            description: "Мощнейший голосовой помощник для профессионального использования. Флагманский продукт 99SQUAD STUDIO — продвинутая система голосового управления с глубокой интеграцией современных технологий. Предназначен для пользователей, которые требуют максимальной производительности и автоматизации от своего компьютера.\n\nПремиум-функционал:\n• Управление 500+ приложениями и играми\n• Интеграция с IoT устройствами умного дома\n• Продвинутое понимание контекста\n• Профессиональные инструменты автоматизации",
            category: "Голосовые помощники",
            rating: 5.0,
            downloads: "89K+",
            size: "512 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Продвинутые технологии — глубокое машинное обучение",
                "Умный дом — интеграция с IoT устройствами",
                "Расширенная игровая поддержка — 500+ приложений",
                "Профессиональные сценарии — автоматизация рабочих процессов",
                "Мультиязычность — поддержка 5 языков",
                "Аналитика — детальная статистика использования",
                "Безопасность — локальная обработка конфиденциальных данных",
                "Максимальная производительность — оптимизация для мощных ПК",
                "Расширенное управление — сложные голосовые команды",
                "Самообучение — адаптация под стиль пользователя",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "Микрофон",
                "16GB RAM",
                "SSD рекомендовано",
                "5GB свободного места",
                "Высокоскоростной интернет",
            ],
            file_name: "dexter_assistant.exe",
            gdrive_url: "https://drive.google.com/file/d/16-0LyTf16pogLb3AP7c_c9TIYa7Mmh4y/view?usp=sharing",
            gdrive_id: "16-0LyTf16pogLb3AP7c_c9TIYa7Mmh4y",
            installed: false,
        },
    ]
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("99SQUAD STUDIO")
            .with_inner_size([1360.0, 800.0])
            .with_min_inner_size([1000.0, 650.0]),
        ..Default::default()
    };

    eframe::run_native(
        "99SQUAD STUDIO",
        options,
        Box::new(|cc| Ok(Box::new(VoiceAppsStore::new(cc)))),
    )
}
